// SPDX-License-Identifier: GPL-3.0-or-later
//! The values of the unlocked vault as something to mask: presentation mode, the evidence log,
//! the redaction of exports and copies and the AI assistant replace every exact occurrence of
//! a value while the vault is unlocked.
//!
//! * One matcher ([`ValueMatcher`]) for all values: one pass over a text, a bit filter on the
//!   first four bytes at each place, then the values that start with them (longest first).
//!   Overlapping and adjacent finds are merged, so no byte of any value is left.
//! * The values live in the matcher's own locked, non-dumpable memory (as in the vault, see
//!   `memory.rs`), the filter too; only the offsets and lengths are ordinary memory. No
//!   automaton is built: it would copy the values into memory that is never wiped.
//! * Case does not matter: the values and the text are folded (lower case, character by
//!   character, only where the folded character is as long in UTF-8 as the original, so every
//!   offset stays valid), because what Patina finds in a text is often normalised (the IOC
//!   card lower-cases domains) and a secret that differs from it only in case is the same
//!   secret to a reader. Folding is one linear pass; the folded copy of a text is wiped.
//! * Values shorter than [`MIN_MASK_CHARS`] characters, values that are only blanks and values
//!   that are no UTF-8 text are not looked for (they would mask ordinary text everywhere, or
//!   can never stand in a text). A value with a line break is found only where a text is
//!   searched as a whole (copies, exports, AI requests), not on the screen, which is searched
//!   line by line.
//! * [`publish`] makes the matcher the current one when the vault opens or changes and drops
//!   it when the vault locks (the memory is wiped then). A search that is running keeps its
//!   handle until it ends. [`generation`] changes with every publish, so a cache of finds (the
//!   presentation mode masking) starts over.
//!
//! The current matcher is one for the whole program (the evidence log's writer thread reads it
//! too); the tests keep one per thread, so tests running side by side never see each other's.

use std::ops::Range;
use std::sync::Arc;

use super::memory::LockedBytes;
use super::{Entry, SecretValue, Vault};

/// `c` in lower case if that is one character of the same length in UTF-8 (so folding a text
/// never moves an offset), else `c` itself.
fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) if one.len_utf8() == c.len_utf8() => one,
        _ => c,
    }
}

/// `text` folded by [`fold_char`]: as many bytes, every character at the same place. The copy
/// may hold a secret, so it is wiped when dropped.
fn fold(text: &str) -> zeroize::Zeroizing<Vec<u8>> {
    let mut out = zeroize::Zeroizing::new(Vec::with_capacity(text.len()));
    if text.is_ascii() {
        out.extend(text.bytes().map(|b| b.to_ascii_lowercase()));
    } else {
        let mut buffer = [0u8; 4];
        for c in text.chars() {
            out.extend_from_slice(fold_char(c).encode_utf8(&mut buffer).as_bytes());
        }
    }
    out
}

/// Values shorter than this (characters) are not masked: too many false finds.
pub const MIN_MASK_CHARS: usize = 4;
/// What replaces a value in what is stored, exported or sent (as the redaction's secrets).
pub const PLACEHOLDER: &str = "[SECRET]";

/// Bytes of the first part of a value the filter and the index use (at most
/// [`MIN_MASK_CHARS`]: every value looked for has at least as many bytes).
const PREFIX: usize = 4;
/// Bits of the filter (a power of two).
const FILTER_BITS: usize = 1 << 16;

/// All values of a vault, ready to be found in a text.
pub struct ValueMatcher {
    /// The values one after the other.
    bytes: LockedBytes,
    /// Where each value is in `bytes` (start, length), sorted by its first [`PREFIX`] bytes,
    /// the longest first among equal ones.
    index: Vec<(usize, usize)>,
    /// One bit per hash of the first [`PREFIX`] bytes of a value.
    filter: LockedBytes,
}

impl std::fmt::Debug for ValueMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ValueMatcher({} values)", self.index.len())
    }
}

/// Whether `value` is looked for at all (see the module notes).
pub fn maskable(value: &SecretValue) -> bool {
    value
        .as_str()
        .is_some_and(|text| text.chars().count() >= MIN_MASK_CHARS && !text.trim().is_empty())
}

fn hash(window: [u8; PREFIX]) -> usize {
    (u32::from_le_bytes(window).wrapping_mul(0x9E37_79B1) >> 16) as usize % FILTER_BITS
}

impl ValueMatcher {
    /// The matcher of `values`; `None` when none of them is looked for.
    pub fn new<'a>(values: impl IntoIterator<Item = &'a SecretValue>) -> Option<ValueMatcher> {
        let values: Vec<&SecretValue> = values.into_iter().filter(|v| maskable(v)).collect();
        if values.is_empty() {
            return None;
        }
        let total = values.iter().map(|value| value.len()).sum();
        let mut bytes = LockedBytes::zeroed(total);
        let mut filter = LockedBytes::zeroed(FILTER_BITS / 8);
        let mut index = Vec::with_capacity(values.len());
        let mut at = 0;
        for value in values {
            // `maskable` values are UTF-8 text.
            let folded = fold(value.as_str().unwrap_or_default());
            bytes.as_mut_slice()[at..at + folded.len()].copy_from_slice(&folded);
            index.push((at, folded.len()));
            at += folded.len();
        }
        {
            let all = bytes.as_slice();
            let prefix = |&(start, _): &(usize, usize)| -> [u8; PREFIX] {
                let mut window = [0; PREFIX];
                window.copy_from_slice(&all[start..start + PREFIX]);
                window
            };
            index.sort_by(|a, b| prefix(a).cmp(&prefix(b)).then(b.1.cmp(&a.1)));
            let bits = filter.as_mut_slice();
            for entry in &index {
                let bit = hash(prefix(entry));
                bits[bit / 8] |= 1 << (bit % 8);
            }
        }
        Some(ValueMatcher {
            bytes,
            index,
            filter,
        })
    }

    fn prefix(&self, (start, _): (usize, usize)) -> &[u8] {
        &self.bytes.as_slice()[start..start + PREFIX]
    }

    fn value(&self, (start, len): (usize, usize)) -> &[u8] {
        &self.bytes.as_slice()[start..start + len]
    }

    /// Where values stand in `text` (byte ranges on character boundaries, sorted, disjoint;
    /// overlapping and adjacent finds merged).
    pub fn finds(&self, text: &str) -> Vec<Range<usize>> {
        let folded = fold(text);
        let bytes: &[u8] = &folded;
        let mut out: Vec<Range<usize>> = Vec::new();
        if bytes.len() < PREFIX {
            return out;
        }
        let bits = self.filter.as_slice();
        for at in 0..=bytes.len() - PREFIX {
            let mut window = [0; PREFIX];
            window.copy_from_slice(&bytes[at..at + PREFIX]);
            let bit = hash(window);
            if bits[bit / 8] & (1 << (bit % 8)) == 0 {
                continue;
            }
            let first = self
                .index
                .partition_point(|entry| self.prefix(*entry) < &window[..]);
            let found = self.index[first..]
                .iter()
                .take_while(|entry| self.prefix(**entry) == window)
                .find(|entry| bytes[at..].starts_with(self.value(**entry)));
            let Some(&(_, len)) = found else {
                continue;
            };
            // A UTF-8 value found in UTF-8 text starts and ends on character boundaries.
            match out.last_mut() {
                Some(last) if last.end >= at => last.end = last.end.max(at + len),
                _ => out.push(at..at + len),
            }
        }
        out
    }

    /// `text` with every find replaced by [`PLACEHOLDER`]; `None` when nothing was found.
    #[cfg(test)]
    pub fn redact(&self, text: &str) -> Option<String> {
        let finds = self.finds(text);
        if finds.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for range in &finds {
            out.push_str(&text[at..range.start]);
            out.push_str(PLACEHOLDER);
            at = range.end;
        }
        out.push_str(&text[at..]);
        Some(out)
    }
}

impl ValueMatcher {
    /// How many bytes at the start of `text` are the end of a value (the value began in text
    /// that was cut off before), and how many at its end are the start of one (it goes on in
    /// text that follows); both proper parts of a value, as long as they can be.
    fn edges(&self, text: &str) -> (usize, usize) {
        let folded = fold(text);
        let t: &[u8] = &folded;
        let (mut front, mut back) = (0, 0);
        for &entry in &self.index {
            let v = self.value(entry);
            let plen = v.len();
            back = back.max(overlap(plen, |i| v[i], t.len(), |i| t[i]));
            front = front.max(overlap(
                plen,
                |i| v[plen - 1 - i],
                t.len(),
                |i| t[t.len() - 1 - i],
            ));
        }
        (front, back)
    }
}

/// The longest `k` below `plen` such that the last `k` bytes of the text are the first `k`
/// bytes of the pattern (one pass with the failure function; `plen` is at least 2).
fn overlap(plen: usize, p: impl Fn(usize) -> u8, tlen: usize, t: impl Fn(usize) -> u8) -> usize {
    let mut fail = vec![0usize; plen];
    let mut k = 0;
    for i in 1..plen {
        while k > 0 && p(i) != p(k) {
            k = fail[k - 1];
        }
        if p(i) == p(k) {
            k += 1;
        }
        fail[i] = k;
    }
    k = 0;
    // Only the last `plen - 1` bytes can be part of a proper start.
    for i in tlen.saturating_sub(plen - 1)..tlen {
        while k > 0 && (k == plen || t(i) != p(k)) {
            k = fail[k - 1];
        }
        if t(i) == p(k) {
            k += 1;
        }
    }
    if k == plen {
        fail[plen - 1]
    } else {
        k
    }
}

/// Most values read from password managers that are looked for at once; the oldest go first.
const MAX_LEARNED: usize = 256;

/// The current matchers and the number of their publish.
#[derive(Default)]
struct Current {
    generation: u64,
    /// The vault's own values.
    matcher: Option<Arc<ValueMatcher>>,
    /// Counts the locks of the vault: what was read under an earlier one is not learned.
    session: u64,
    /// The vault is unlocked (published and not locked since).
    open: bool,
    /// Values Patina read from password managers (keyring, KeePass, Bitwarden) since the vault
    /// unlocked, kept in locked memory like the vault's own.
    learned: Vec<SecretValue>,
    learned_matcher: Option<Arc<ValueMatcher>>,
}

/// The one state of the program; the tests keep one per thread (a handle taken on a test's
/// thread reaches that test's state from the threads it starts).
type Shared = Arc<std::sync::RwLock<Current>>;

#[cfg(not(test))]
fn shared() -> Shared {
    static CURRENT: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    CURRENT.get_or_init(Shared::default).clone()
}

#[cfg(test)]
fn shared() -> Shared {
    thread_local! {
        static CURRENT: Shared = Shared::default();
    }
    CURRENT.with(Shared::clone)
}

fn with_current<T>(f: impl FnOnce(&mut Current) -> T) -> T {
    let shared = shared();
    let mut current = shared
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut current)
}

/// Reads the current state (searches run side by side).
fn read_current<T>(f: impl FnOnce(&Current) -> T) -> T {
    let shared = shared();
    let current = shared
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&current)
}

/// Makes the values of `vault` the ones to mask (`None`: the vault locked, nothing is masked
/// any more and the old matchers' memory is wiped once no search holds them, also the values
/// read from password managers).
pub fn publish(vault: Option<&Vault>) {
    publish_entries(vault.map(|vault| vault.entries().map(|(_, entry)| entry)));
}

/// [`publish`] for the entries of any vault.
pub fn publish_entries<'a>(entries: Option<impl Iterator<Item = &'a Entry>>) {
    let open = entries.is_some();
    let matcher = entries
        .and_then(|entries| ValueMatcher::new(entries.map(Entry::value)))
        .map(Arc::new);
    let old = with_current(|current| {
        current.generation = current.generation.wrapping_add(1);
        current.open = open;
        let mut old = vec![std::mem::replace(&mut current.matcher, matcher)];
        if !open {
            current.session = current.session.wrapping_add(1);
            current.learned.clear();
            old.push(current.learned_matcher.take());
        }
        old
    });
    // Dropped outside the lock (wiping takes a moment for a large vault).
    drop(old);
}

/// Changes with every [`publish`].
pub fn generation() -> u64 {
    read_current(|current| current.generation)
}

/// The current matcher of the vault's own values, if it is unlocked and has values to mask.
#[cfg(test)]
pub fn current() -> Option<Arc<ValueMatcher>> {
    read_current(|current| current.matcher.clone())
}

/// A way to [`Handle::learn`] from another thread (a read of a password manager runs on one):
/// it keeps the state of the thread that took it.
pub struct Handle {
    shared: Shared,
    session: u64,
}

/// A handle for what is read from now on. Take it before the read starts: values that come
/// after the vault locked meanwhile are not learned.
pub fn handle() -> Handle {
    Handle {
        session: read_current(|current| current.session),
        shared: shared(),
    }
}

impl Handle {
    /// From now on `values`, read from a password manager (the keyring, a KeePass file,
    /// Bitwarden), are masked like the vault's own: on the screen in presentation mode, in
    /// exports, copies, the evidence log and what goes to the assistant. Kept only while the
    /// vault stays unlocked (the sources lock with it); nothing happens when the vault is
    /// locked or locked since the handle was taken.
    pub fn learn<'a>(&self, values: impl IntoIterator<Item = &'a SecretValue>) {
        let mut current = self
            .shared
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !current.open || current.session != self.session {
            return;
        }
        let mut changed = false;
        for value in values.into_iter().filter(|value| maskable(value)) {
            if !current.learned.iter().any(|known| known.ct_eq(value)) {
                if current.learned.len() >= MAX_LEARNED {
                    current.learned.remove(0);
                }
                current.learned.push(value.clone());
                changed = true;
            }
        }
        if !changed {
            return;
        }
        let matcher = ValueMatcher::new(&current.learned).map(Arc::new);
        current.generation = current.generation.wrapping_add(1);
        let old = std::mem::replace(&mut current.learned_matcher, matcher);
        drop(current);
        drop(old);
    }
}

/// [`Handle::learn`] for a value read on this thread just now.
pub fn learn<'a>(values: impl IntoIterator<Item = &'a SecretValue>) {
    handle().learn(values);
}

/// Whether any value is looked for now (the vault is unlocked and holds some, or password
/// managers gave some).
#[cfg(test)]
pub fn active() -> bool {
    read_current(|current| current.matcher.is_some() || current.learned_matcher.is_some())
}

/// Both matchers: the vault's values and the ones read from password managers.
fn matchers() -> [Option<Arc<ValueMatcher>>; 2] {
    read_current(|current| [current.matcher.clone(), current.learned_matcher.clone()])
}

/// Where values of the unlocked vault and of the password managers read since stand in `text`
/// (see [`ValueMatcher::finds`]; overlapping and adjacent finds of both merged).
pub fn finds(text: &str) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = matchers()
        .iter()
        .flatten()
        .flat_map(|matcher| matcher.finds(text))
        .collect();
    all.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
    let mut out: Vec<Range<usize>> = Vec::with_capacity(all.len());
    for range in all {
        match out.last_mut() {
            Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
            _ => out.push(range),
        }
    }
    out
}

/// Replaces every value of the unlocked vault and of the password managers read since in
/// `text` by [`PLACEHOLDER`]; how many places.
pub fn redact_in_place(text: &mut String) -> usize {
    let finds = finds(text);
    if finds.is_empty() {
        return 0;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for range in &finds {
        out.push_str(&text[at..range.start]);
        out.push_str(PLACEHOLDER);
        at = range.end;
    }
    out.push_str(&text[at..]);
    // The old text held the values: wiped, not only freed.
    let old = std::mem::replace(text, out);
    drop(zeroize::Zeroizing::new(old));
    finds.len()
}

/// [`redact_in_place`] for a piece of a longer text: `after_cut` says the piece goes on from
/// text that was cut off, `before_cut` that it goes on in text that follows. A value cut by it
/// would not be found whole in either piece, so the end of the piece that is a start of a value
/// (and the start that is an end of one) is replaced too; how many places.
pub fn redact_piece_in_place(text: &mut String, after_cut: bool, before_cut: bool) -> usize {
    let mut finds = finds(text);
    if after_cut || before_cut {
        let (mut front, mut back) = (0, 0);
        for matcher in matchers().iter().flatten() {
            let (f, b) = matcher.edges(text);
            front = front.max(f);
            back = back.max(b);
        }
        if !after_cut {
            front = 0;
        }
        if !before_cut {
            back = 0;
        }
        while front < text.len() && !text.is_char_boundary(front) {
            front += 1;
        }
        let mut from = text.len() - back;
        while !text.is_char_boundary(from) {
            from -= 1;
        }
        if front > 0 {
            finds.push(0..front);
        }
        if back > 0 {
            finds.push(from..text.len());
        }
        finds.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
        let mut merged: Vec<Range<usize>> = Vec::with_capacity(finds.len());
        for range in finds {
            match merged.last_mut() {
                Some(last) if last.end >= range.start => last.end = last.end.max(range.end),
                _ => merged.push(range),
            }
        }
        finds = merged;
    }
    if finds.is_empty() {
        return 0;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for range in &finds {
        out.push_str(&text[at..range.start]);
        out.push_str(PLACEHOLDER);
        at = range.end;
    }
    out.push_str(&text[at..]);
    let old = std::mem::replace(text, out);
    drop(zeroize::Zeroizing::new(old));
    finds.len()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn values(texts: &[&str]) -> Vec<SecretValue> {
        texts
            .iter()
            .map(|text| SecretValue::new(text.as_bytes()))
            .collect()
    }

    /// Tests elsewhere: `texts` as the values of an unlocked vault (on this thread only);
    /// `publish(None)` ends it.
    pub fn publish_values(texts: &[&str]) {
        let matcher = ValueMatcher::new(&values(texts)).map(Arc::new);
        with_current(|current| {
            current.generation = current.generation.wrapping_add(1);
            current.open = true;
            current.matcher = matcher;
        });
    }

    fn matcher(texts: &[&str]) -> ValueMatcher {
        ValueMatcher::new(&values(texts)).expect("something to mask")
    }

    #[test]
    fn values_are_found_where_they_stand_and_nowhere_else() {
        let m = matcher(&["hunter2-x", "S3cr3t!", "tok_ABCDEF"]);
        assert_eq!(m.index.len(), 3);
        let text = "pw=hunter2-x and S3cr3t! but not hunter2 or S3cr3t";
        assert_eq!(m.finds(text), vec![3..12, 17..24]);
        assert_eq!(
            m.redact(text).unwrap(),
            "pw=[SECRET] and [SECRET] but not hunter2 or S3cr3t"
        );
        assert_eq!(m.redact("nothing here"), None);
        assert!(m.finds("").is_empty() && m.finds("tok").is_empty());
        // At the very start and the very end.
        assert_eq!(m.finds("tok_ABCDEF"), vec![0..10]);
        assert_eq!(m.finds("xtok_ABCDEF"), vec![1..11]);
    }

    #[test]
    fn short_blank_and_binary_values_are_not_looked_for() {
        assert!(ValueMatcher::new(&values(&["abc", "    ", "\t\n  "])).is_none());
        let binary = [SecretValue::new(&[0xff, 0xfe, 0x00, 0x41, 0x42])];
        assert!(ValueMatcher::new(&binary).is_none());
        let m = matcher(&["abc", "abcd"]);
        assert_eq!(m.index.len(), 1);
        assert_eq!(m.finds("abc abcd"), vec![4..8]);
        // Four characters, not four bytes: "äöü" is six bytes but three characters.
        assert!(ValueMatcher::new(&values(&["äöü"])).is_none());
        assert_eq!(matcher(&["äöüß"]).finds("xäöüßx"), vec![1..9]);
    }

    #[test]
    fn overlapping_values_leave_no_byte_and_the_longest_wins() {
        // "abcd1234" and "1234wxyz" overlap in "abcd1234wxyz": all of it goes.
        let m = matcher(&["abcd1234", "1234wxyz"]);
        assert_eq!(m.finds("--abcd1234wxyz--"), vec![2..14]);
        // One value inside another, same start: the longer.
        let m = matcher(&["pass", "password1"]);
        assert_eq!(m.finds("password1"), vec![0..9]);
        assert_eq!(m.finds("pass word"), vec![0..4]);
        // Adjacent finds merge.
        assert_eq!(m.finds("passpass"), vec![0..8]);
        // Repeated values and many finds.
        let m = matcher(&["aaaa", "aaaa"]);
        assert_eq!(m.finds("aaaaaaaaaa"), vec![0..10]);
    }

    #[test]
    fn finds_lie_on_character_boundaries() {
        let m = matcher(&["ünï-cødé", "日本語の秘密"]);
        let text = "→ ünï-cødé ← 日本語の秘密 …";
        for range in m.finds(text) {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        }
        assert_eq!(m.redact(text).unwrap(), "→ [SECRET] ← [SECRET] …");
    }

    #[test]
    fn many_values_and_long_texts_stay_correct() {
        let texts: Vec<String> = (0..500).map(|n| format!("Val-{n:04}-q")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        let m = matcher(&refs);
        let mut text = "noise ".repeat(2000);
        text.push_str("Val-0123-q");
        text.push_str(&" Val-01".repeat(100));
        text.push_str("Val-0499-q");
        let finds = m.finds(&text);
        assert_eq!(finds.len(), 2, "{finds:?}");
        assert_eq!(&text[finds[0].clone()], "Val-0123-q");
        assert_eq!(&text[finds[1].clone()], "Val-0499-q");
        let redacted = m.redact(&text).unwrap();
        assert!(!redacted.contains("Val-0123-q") && !redacted.contains("Val-0499-q"));
    }

    #[test]
    fn publish_follows_the_vault_and_a_lock_wipes_the_matcher() {
        publish(None);
        assert!(current().is_none());
        let before = super::super::memory::live_buffers();
        let matcher = Arc::new(matcher(&["kiwi-melon"]));
        with_current(|current| current.matcher = Some(matcher));
        let mut text = "echo kiwi-melon".to_owned();
        assert_eq!(redact_in_place(&mut text), 1);
        assert_eq!(text, "echo [SECRET]");
        let published = generation();
        publish(None);
        assert_ne!(generation(), published);
        assert!(current().is_none() && finds("kiwi-melon").is_empty());
        let mut text = "echo kiwi-melon".to_owned();
        assert_eq!(redact_in_place(&mut text), 0);
        // The matcher's locked buffers (values, filter) are gone.
        assert!(super::super::memory::live_buffers() <= before + 8);
    }

    #[test]
    fn redaction_presentation_mode_and_the_clipboard_check_see_vault_values() {
        use crate::modules::case::evidence::redact::{Options, Redactor};
        publish_values(&["Gr4pe-Fruit", "abc"]);
        // Redaction with nothing ticked still replaces the vault's values (not short ones).
        let mut redactor = Redactor::new(Options::default());
        assert_eq!(redactor.line("login Gr4pe-Fruit abc"), "login [SECRET] abc");
        // Presentation mode masks them in place, character by character.
        let masker = crate::present::Masker::new(&[], &[], Vec::new(), Vec::new());
        assert_eq!(masker.text("pw Gr4pe-Fruit."), "pw •••••••••••.");
        // The clipboard history keeps nothing that holds one.
        assert!(crate::modules::clipboard::history::has_secret(
            "x Gr4pe-Fruit"
        ));
        assert!(!crate::modules::clipboard::history::has_secret("x abc"));
        publish(None);
        let mut redactor = Redactor::new(Options::default());
        assert_eq!(redactor.line("login Gr4pe-Fruit"), "login Gr4pe-Fruit");
        assert!(!crate::modules::clipboard::history::has_secret(
            "x Gr4pe-Fruit"
        ));
    }

    #[test]
    fn the_app_state_publishes_on_unlock_and_change_and_clears_on_lock() {
        use super::super::{Approval, NewEntry, SecretName};
        use crate::modules::secrets::session::{testing, Secrets};
        let dir = crate::test_dir::TempDir::new();
        let path = dir.path().join("vault");
        let vault = testing::create(&path, testing::PASSWORD);
        let mut secrets = Secrets::new(Some(path.clone()));
        let before = super::super::memory::live_buffers();
        secrets.opened(vault);
        assert!(current().is_none(), "an empty vault masks nothing");
        let entry = |value: &str| NewEntry {
            value: SecretValue::new(value.as_bytes()),
            user: None,
            note: String::new(),
            approval: Approval::Confirm,
            used_in: Vec::new(),
        };
        let name = SecretName::new("db").unwrap();
        secrets
            .vault_mut()
            .unwrap()
            .put(name.clone(), entry("Mango-Lassi-9"))
            .unwrap();
        // Published after the message (the app calls `sync_mask`).
        assert!(finds("Mango-Lassi-9").is_empty());
        secrets.sync_mask();
        assert_eq!(finds("x Mango-Lassi-9"), vec![2..15]);
        secrets
            .vault_mut()
            .unwrap()
            .put(name, entry("Papaya-1"))
            .unwrap();
        secrets.sync_mask();
        assert!(finds("Mango-Lassi-9").is_empty());
        assert_eq!(finds("Papaya-1"), vec![0..8]);
        assert!(secrets.lock());
        assert!(current().is_none() && finds("Papaya-1").is_empty());
        assert!(super::super::memory::live_buffers() <= before + 8);
        // Unlocked again: the values come back.
        let vault = testing::open(&path, testing::PASSWORD);
        secrets.opened(vault);
        assert_eq!(finds("Papaya-1"), vec![0..8]);
        drop(secrets);
        assert!(current().is_none());
    }

    #[test]
    fn values_of_password_managers_are_learned_only_while_the_vault_is_open() {
        let value = |text: &str| SecretValue::new(text.as_bytes());
        // Locked (or never opened): nothing is learned.
        publish(None);
        learn(&[value("Keyring-Pass-1")]);
        assert!(finds("Keyring-Pass-1").is_empty() && !active());
        // Open: the vault's values and the learned ones are looked for together, in one text,
        // overlapping finds merged.
        publish_values(&["Vault-Value-1"]);
        let before = generation();
        learn(&[value("Keyring-Pass-1"), value("abc"), value("Bw-Master-2")]);
        assert_ne!(generation(), before, "the views and the caches start over");
        assert!(active());
        let text = "a Vault-Value-1 b Keyring-Pass-1 c Bw-Master-2 d abc";
        assert_eq!(finds(text), vec![2..15, 18..32, 35..46]);
        let mut redacted = text.to_owned();
        assert_eq!(redact_in_place(&mut redacted), 3);
        assert_eq!(redacted, "a [SECRET] b [SECRET] c [SECRET] d abc");
        // The same value twice is one value; no change, no new generation.
        let generation = generation();
        learn(&[value("Keyring-Pass-1")]);
        assert_eq!(super::generation(), generation);
        assert_eq!(read_current(|current| current.learned.len()), 2);
        // A change of the vault's values keeps what was learned.
        publish_values(&["Other-Value-9"]);
        assert_eq!(finds("Keyring-Pass-1"), vec![0..14]);
        // The lock wipes both.
        publish(None);
        assert!(finds("Keyring-Pass-1 Other-Value-9").is_empty() && !active());
        assert!(read_current(|current| current.learned.is_empty()));
    }

    #[test]
    fn a_value_read_before_a_lock_is_not_learned_after_it() {
        publish_values(&["Vault-Value-1"]);
        // A read starts (the handle is taken), the vault locks and opens again, the value comes.
        let read = handle();
        publish(None);
        publish_values(&["Vault-Value-1"]);
        read.learn(&[SecretValue::new(b"Late-Manager-Pass")]);
        assert!(finds("Late-Manager-Pass").is_empty());
        // One taken under the open vault works, also from another thread.
        let read = handle();
        std::thread::spawn(move || read.learn(&[SecretValue::new(b"Timely-Manager-Pass")]))
            .join()
            .unwrap();
        assert_eq!(finds("Timely-Manager-Pass"), vec![0..19]);
        publish(None);
    }

    #[test]
    fn at_most_so_many_learned_values_the_oldest_go_first() {
        publish_values(&["Vault-Value-1"]);
        let all: Vec<SecretValue> = (0..MAX_LEARNED + 5)
            .map(|n| SecretValue::new(format!("manager-pass-{n:04}").as_bytes()))
            .collect();
        learn(&all);
        assert_eq!(read_current(|current| current.learned.len()), MAX_LEARNED);
        assert!(finds("manager-pass-0000").is_empty());
        assert_eq!(finds("manager-pass-0005").len(), 1);
        assert_eq!(
            finds(&format!("manager-pass-{:04}", MAX_LEARNED + 4)).len(),
            1
        );
        publish(None);
    }

    #[test]
    fn case_does_not_matter_and_no_offset_moves() {
        let m = matcher(&["Gx7pw.Corp-Intranet.com", "Ärger-Pass-1", "KELVIN-K-sign"]);
        // What the IOC card makes of a domain, and the other way round.
        assert_eq!(m.finds("a gx7pw.corp-intranet.com b"), vec![2..25]);
        assert_eq!(m.finds("GX7PW.CORP-INTRANET.COM"), vec![0..23]);
        // Non-ASCII simple folds (same length in UTF-8), offsets in bytes of the original.
        assert_eq!(m.finds("x ärger-pass-1 y"), vec![2..15]);
        assert_eq!(m.finds("x ÄRGER-PASS-1 y"), vec![2..15]);
        // Text that holds characters that fold to another length is left as it is: the
        // Kelvin sign (3 bytes) is not an ASCII k for the matcher, and nothing moves around it.
        assert_eq!(
            m.finds("\u{212a}elvin-k-sign Gx7pw.corp-intranet.com"),
            vec![16..39]
        );
        // The same text with the other case redacts as a whole.
        let mut text = "login GX7PW.corp-INTRANET.com now".to_owned();
        publish_values(&["Gx7pw.Corp-Intranet.com"]);
        assert_eq!(redact_in_place(&mut text), 1);
        assert_eq!(text, "login [SECRET] now");
        publish(None);
        // Linear: a long text is one pass (and the copy of it is folded once per search).
        let long = "Pass".repeat(250_000);
        assert!(matcher(&["Passwor"]).finds(&long).is_empty());
        assert_eq!(matcher(&["passpass"]).finds(&long).len(), 1);
    }

    #[test]
    fn a_value_cut_in_two_pieces_is_hidden_in_both() {
        publish_values(&["Pl4ntain-77", "ab"]);
        let cut = |text: &str, after: bool, before: bool| {
            let mut text = text.to_owned();
            redact_piece_in_place(&mut text, after, before);
            text
        };
        // Cut anywhere inside the value: neither piece shows a part of it.
        let value = "Pl4ntain-77";
        for at in 1..value.len() {
            let first = cut(&format!("log {}", &value[..at]), false, true);
            let second = cut(&format!("{} done", &value[at..]), true, false);
            assert_eq!(first, "log [SECRET]", "{at}");
            assert_eq!(second, "[SECRET] done", "{at}");
        }
        // The case does not matter here either.
        assert_eq!(cut("x pL4NTA", false, true), "x [SECRET]");
        // A piece that is not cut keeps what looks like a part (no collateral).
        assert_eq!(cut("x Pl4nta", false, false), "x Pl4nta");
        assert_eq!(cut("x Pl4nta", true, false), "x Pl4nta");
        assert_eq!(cut("tain-77 y", false, true), "tain-77 y");
        // A whole value in a cut piece is still found once.
        assert_eq!(
            cut("Pl4ntain-77 and Pl4n", true, true),
            "[SECRET] and [SECRET]"
        );
        // Multi-byte text does not break the cut points.
        assert_eq!(cut("äö Pl4nta", false, true), "äö [SECRET]");
        assert_eq!(cut("tain-77 äö", true, false), "[SECRET] äö");
        publish(None);
    }
}
