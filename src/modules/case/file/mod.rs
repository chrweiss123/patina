// SPDX-License-Identifier: GPL-3.0-or-later
//! Case files (incident mode): a case with an ID and a title collects panes, command blocks,
//! notes and bookmarks on a timeline in UTC, in a file that is only ever appended to and whose
//! entries form a SHA-256 hash chain, so a change after the fact shows.
//!
//! * this module: the entries, their canonical form, the chain, reading a file (bounded: the
//!   file is a trust boundary) and checking it ("Case file unchanged?").
//! * [`store`]: the folder and the files (0700 / 0600, append-only).
//! * [`export`]: Markdown and JSON with the chain, redacted like the evidence log.
//!
//! # File format "patina-case-1"
//!
//! One JSON object per line (JSON lines, UTF-8), every line ended by `\n`. Each object has
//! exactly the keys `v`, `case`, `seq`, `at`, `kind`, `when`, `pane`, `host`, `user`, `title`,
//! `text`, `exit`, `prev`, `hash`; `seq` is a number, all others are strings (empty when not
//! used). The first entry is the `open` entry (`title`: the case title); `case` is the case ID
//! in every entry.
//!
//! # Canonical form and chain
//!
//! The hash of an entry is the lower-case hex SHA-256 of its canonical form: for each field in
//! the order `v, case, seq, at, kind, when, pane, host, user, title, text, exit, prev` the bytes
//! `<name>:<length>:<value>\n`, where `<length>` is the number of bytes of the UTF-8 `<value>`
//! in decimal (no leading zeros) and `seq` is written in decimal. The length prefix makes the
//! form unambiguous without any escaping. `prev` is the hash of the entry before (64 times `0`
//! for the first), so each hash covers everything before it. The JSON spelling (spaces, key
//! order, escapes) does not count, only the values.

pub mod export;
pub mod store;

use serde::Deserialize;

use crate::modules::case::evidence::format::{self, Millis};

/// The value of `v` in every entry (also the domain of the canonical form).
pub const VERSION: &str = "patina-case-1";

/// `prev` of the first entry.
pub const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The most entries of a case (the next one is refused).
pub const MAX_ENTRIES: usize = 10_000;

/// The longest line read (bytes, `\n` not counted).
pub const MAX_LINE: usize = 1 << 20;

/// The most bytes of a case file read.
pub const MAX_FILE: u64 = 64 << 20;

/// The longest `text` (bytes): a longer block output is cut on its way into the case.
pub const MAX_TEXT: usize = 256 << 10;

/// The longest `title` (bytes; a command is the title of a block entry).
pub const MAX_TITLE: usize = 4096;

/// The longest other value (bytes).
pub const MAX_VALUE: usize = 256;

/// The longest case ID and title as typed (characters).
pub const MAX_ID_CHARS: usize = 64;
pub const MAX_TITLE_CHARS: usize = 200;

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// The first entry: the case was created.
    Open,
    /// A pane was assigned to the case.
    Pane,
    /// A command block (command, output, exit code).
    Block,
    /// A note typed by the user.
    Note,
    /// A bookmark of a pane (its marked line).
    Marker,
}

impl Kind {
    pub const ALL: [Kind; 5] = [
        Kind::Open,
        Kind::Pane,
        Kind::Block,
        Kind::Note,
        Kind::Marker,
    ];

    /// The word in the file.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Open => "open",
            Kind::Pane => "pane",
            Kind::Block => "block",
            Kind::Note => "note",
            Kind::Marker => "marker",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// English label (the translation key).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Open => "Case opened",
            Kind::Pane => "Pane",
            Kind::Block => "Command block",
            Kind::Note => "Note",
            Kind::Marker => "Bookmark",
        }
    }
}

/// What is added to a case; [`next_entry`] makes the entry of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub kind: Option<Kind>,
    /// When it happened, if not when it was added (a block's start, a bookmark's time).
    pub when: Option<Millis>,
    pub pane: String,
    pub host: String,
    pub user: String,
    pub title: String,
    pub text: String,
    pub exit: Option<i32>,
}

/// One entry of a case file, as read and checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub case: String,
    pub seq: u64,
    /// When it was added (UTC).
    pub at: Millis,
    pub kind: Kind,
    pub when: Option<Millis>,
    pub pane: String,
    pub host: String,
    pub user: String,
    pub title: String,
    pub text: String,
    pub exit: Option<i32>,
    pub prev: String,
    pub hash: String,
}

impl Entry {
    /// The canonical form (see the module documentation).
    pub fn canonical(&self) -> Vec<u8> {
        let seq = self.seq.to_string();
        let at = format::stamp(self.at);
        let when = self.when.map(format::stamp).unwrap_or_default();
        let exit = self.exit.map(|code| code.to_string()).unwrap_or_default();
        let fields: [(&str, &str); 13] = [
            ("v", VERSION),
            ("case", &self.case),
            ("seq", &seq),
            ("at", &at),
            ("kind", self.kind.id()),
            ("when", &when),
            ("pane", &self.pane),
            ("host", &self.host),
            ("user", &self.user),
            ("title", &self.title),
            ("text", &self.text),
            ("exit", &exit),
            ("prev", &self.prev),
        ];
        let mut out = Vec::new();
        for (name, value) in fields {
            out.extend_from_slice(format!("{name}:{}:", value.len()).as_bytes());
            out.extend_from_slice(value.as_bytes());
            out.push(b'\n');
        }
        out
    }

    /// The hash its canonical form has.
    pub fn computed_hash(&self) -> String {
        crate::plugin::repo::sha256_hex(&self.canonical())
    }

    /// The entry as one line of the file (without the `\n`).
    pub fn to_line(&self) -> String {
        serde_json::json!({
            "v": VERSION,
            "case": self.case,
            "seq": self.seq,
            "at": format::stamp(self.at),
            "kind": self.kind.id(),
            "when": self.when.map(format::stamp).unwrap_or_default(),
            "pane": self.pane,
            "host": self.host,
            "user": self.user,
            "title": self.title,
            "text": self.text,
            "exit": self.exit.map(|code| code.to_string()).unwrap_or_default(),
            "prev": self.prev,
            "hash": self.hash,
        })
        .to_string()
    }
}

/// A one-line value as it may stand in an entry: plain, at most `max` bytes (cut at a
/// character boundary).
fn one_line(text: &str, max: usize) -> String {
    crate::cleantext::cut_bytes(&crate::cleantext::one_line(text), max).to_owned()
}

/// A pane, host or user name as an entry keeps it (cleaned, cut to [`MAX_VALUE`] bytes): what
/// a name must be compared with to find it in the case.
pub fn stored_value(text: &str) -> String {
    one_line(text, MAX_VALUE)
}

/// A text as it may stand in an entry: no control characters but line break and tab, nothing
/// that reorders text, at most [`MAX_TEXT`] bytes. `true` when it was cut.
pub fn clean_text(text: &str) -> (String, bool) {
    let clean: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| allowed_in_text(*c))
        .collect();
    let cut = crate::cleantext::cut_bytes(&clean, MAX_TEXT);
    (cut.to_owned(), cut.len() < clean.len())
}

fn allowed_in_text(c: char) -> bool {
    c == '\n' || c == '\t' || !crate::cleantext::is_hidden(c)
}

/// A case ID as typed, cleaned; `None` when nothing is left.
pub fn clean_id(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_ID_CHARS)
}

/// A case title as typed, cleaned; `None` when nothing is left.
pub fn clean_title(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_TITLE_CHARS)
}

/// The entry that follows `last` (`None`: the first one of case `case`), made of `draft` at
/// `now`; its values are cleaned and capped, its hash computed.
pub fn next_entry(case: &str, last: Option<&Entry>, draft: &Draft, now: Millis) -> Entry {
    let mut entry = Entry {
        case: one_line(case, MAX_VALUE),
        seq: last.map_or(1, |last| last.seq + 1),
        // Never before the entry before (a clock set back would look like reordering).
        at: last.map_or(now, |last| now.max(last.at)),
        kind: if last.is_none() {
            Kind::Open
        } else {
            match draft.kind {
                Some(Kind::Open) | None => Kind::Note,
                Some(kind) => kind,
            }
        },
        when: draft.when.filter(|when| format::stamp(*when).len() == 24),
        pane: one_line(&draft.pane, MAX_VALUE),
        host: one_line(&draft.host, MAX_VALUE),
        user: one_line(&draft.user, MAX_VALUE),
        title: one_line(&draft.title, MAX_TITLE),
        text: clean_text(&draft.text).0,
        exit: draft.exit,
        prev: last.map_or_else(|| ZERO_HASH.to_owned(), |last| last.hash.clone()),
        hash: String::new(),
    };
    entry.hash = entry.computed_hash();
    entry
}

/// Why the chain breaks at an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The file has no entry.
    Empty,
    /// Not an entry of this format (no JSON object with the right keys, a value too long or
    /// not allowed, a line too long).
    Unreadable,
    /// The last line has no line break: a write was cut off (or the file was cut).
    Incomplete,
    /// Its number is not the one after the entry before (an entry removed, added or moved).
    Sequence,
    /// It names another case, or the first entry is no `open` entry, or a later one is.
    Case,
    /// Its `prev` is not the hash of the entry before.
    Prev,
    /// Its hash is not the hash of its content (the entry was changed).
    Hash,
    /// More entries than a case may have, or a larger file than is read.
    TooLarge,
}

impl Problem {
    /// English text (the translation key).
    pub fn reason(self) -> &'static str {
        match self {
            Problem::Empty => "the file has no entries",
            Problem::Unreadable => "the entry cannot be read",
            Problem::Incomplete => "the last line is incomplete (an interrupted write)",
            Problem::Sequence => "an entry is missing, added or out of order",
            Problem::Case => "the entry belongs to another case",
            Problem::Prev => "the link to the entry before does not match",
            Problem::Hash => "the entry was changed",
            Problem::TooLarge => "the case file is too large",
        }
    }
}

/// Where and why the chain breaks: `entry` counts the lines from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken {
    pub entry: usize,
    pub problem: Problem,
}

/// A case file as read: the entries up to the first broken one, and that one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Case {
    pub entries: Vec<Entry>,
    pub broken: Option<Broken>,
}

impl Case {
    /// The case ID (of the first entry).
    pub fn id(&self) -> &str {
        self.entries.first().map_or("", |entry| entry.case.as_str())
    }

    /// The case title (of the `open` entry).
    pub fn title(&self) -> &str {
        self.entries
            .first()
            .map_or("", |entry| entry.title.as_str())
    }

    /// The hash of the last entry: what the whole chain comes down to.
    pub fn head(&self) -> &str {
        self.entries
            .last()
            .map_or(ZERO_HASH, |entry| entry.hash.as_str())
    }

    /// "Case file unchanged?": the chain holds from the first entry to the last line.
    pub fn intact(&self) -> bool {
        self.broken.is_none() && !self.entries.is_empty()
    }
}

/// The fewest hex digits of a noted head hash that are compared (the card shows 16).
pub const MIN_NOTED_HEX: usize = 16;

/// A head hash noted earlier (from the card, a report or a ticket): at least
/// [`MIN_NOTED_HEX`] hex digits of it, lower case, and the entry count if one was noted too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Noted {
    pub hash: String,
    pub count: Option<usize>,
}

/// Reads what the user pasted: one run of 16 to 64 hex digits (the hash or its start) and
/// at most one number (the entry count), in any order, separated by blanks or punctuation.
/// `None` when there is no such hash, or more than one hash or number.
pub fn parse_noted(text: &str) -> Option<Noted> {
    let mut hash = None;
    let mut count = None;
    for word in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        if word.len() >= MIN_NOTED_HEX
            && word.len() <= 64
            && word.chars().all(|c| c.is_ascii_hexdigit())
        {
            if hash.replace(word.to_ascii_lowercase()).is_some() {
                return None;
            }
        } else if word.chars().all(|c| c.is_ascii_digit())
            && count.replace(word.parse().ok()?).is_some()
        {
            return None;
        }
    }
    Some(Noted { hash: hash?, count })
}

/// How a noted head hash compares to the case file as read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadMatch {
    /// It is the head of the file, and the chain holds to the end.
    Same,
    /// It is the hash of entry `at` (counted from 1): the noted entries are unchanged and the
    /// file has more since.
    Grown { at: usize },
    /// It is no entry of the file. `noted`: the count that was noted with it; when the file has
    /// that many entries, the first difference is at or before that entry.
    Differs { noted: Option<usize> },
}

/// Compares a noted head with `case`. Each hash covers every entry before it, so finding it
/// in the chain proves the entries up to it are unchanged; the count is only needed to say
/// where a difference must be when the hash is not found.
pub fn compare_head(case: &Case, noted: &Noted) -> HeadMatch {
    let found = case
        .entries
        .iter()
        .position(|entry| entry.hash.starts_with(&noted.hash));
    match found {
        Some(at) if at + 1 == case.entries.len() && case.intact() => HeadMatch::Same,
        Some(at) => HeadMatch::Grown { at: at + 1 },
        None => HeadMatch::Differs { noted: noted.count },
    }
}

/// An entry line as it is in the file (every key required, no other key, no key twice).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    v: String,
    case: String,
    seq: u64,
    at: String,
    kind: String,
    when: String,
    pane: String,
    host: String,
    user: String,
    title: String,
    text: String,
    exit: String,
    prev: String,
    hash: String,
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A one-line value of the file: at most `max` bytes, no control or hidden characters.
fn plain_value(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(crate::cleantext::is_hidden)
}

/// One line read into an entry, every value checked; `None`: not a valid entry.
fn parse_line(line: &str) -> Option<Entry> {
    if line.len() > MAX_LINE {
        return None;
    }
    let raw: Line = serde_json::from_str(line).ok()?;
    let at = format::parse_stamp(&raw.at)?;
    let when = match raw.when.as_str() {
        "" => None,
        stamp => Some(format::parse_stamp(stamp)?),
    };
    let exit = match raw.exit.as_str() {
        "" => None,
        code => Some(code.parse::<i32>().ok().filter(|n| n.to_string() == code)?),
    };
    let valid = raw.v == VERSION
        && plain_value(&raw.case, MAX_VALUE)
        && !raw.case.is_empty()
        && plain_value(&raw.pane, MAX_VALUE)
        && plain_value(&raw.host, MAX_VALUE)
        && plain_value(&raw.user, MAX_VALUE)
        && plain_value(&raw.title, MAX_TITLE)
        && raw.text.len() <= MAX_TEXT
        && raw.text.chars().all(allowed_in_text)
        && is_hash(&raw.prev)
        && is_hash(&raw.hash);
    if !valid {
        return None;
    }
    Some(Entry {
        case: raw.case,
        seq: raw.seq,
        at,
        kind: Kind::from_id(&raw.kind)?,
        when,
        pane: raw.pane,
        host: raw.host,
        user: raw.user,
        title: raw.title,
        text: raw.text,
        exit,
        prev: raw.prev,
        hash: raw.hash,
    })
}

/// Reads and checks a case file's text: every line one entry, numbered from 1, the first an
/// `open` entry, all of one case, each linked to the one before and with its own hash. The
/// check stops at the first broken entry; the entries before it are kept.
///
/// What the chain cannot show by itself: whole entries cut off at the end (the last entry is
/// then simply an earlier one), or a file rewritten from some entry on with new hashes. The
/// number of entries and the head hash ([`Case::head`]), noted elsewhere (an export, a
/// report), show those too.
pub fn read(text: &str) -> Case {
    let mut case = Case::default();
    if text.is_empty() {
        case.broken = Some(Broken {
            entry: 1,
            problem: Problem::Empty,
        });
        return case;
    }
    let mut rest = text;
    while !rest.is_empty() {
        let number = case.entries.len() + 1;
        let fail = |problem| {
            Some(Broken {
                entry: number,
                problem,
            })
        };
        let Some((line, after)) = rest.split_once('\n') else {
            case.broken = fail(Problem::Incomplete);
            break;
        };
        rest = after;
        if number > MAX_ENTRIES {
            case.broken = fail(Problem::TooLarge);
            break;
        }
        let Some(entry) = parse_line(line) else {
            case.broken = fail(Problem::Unreadable);
            break;
        };
        let last = case.entries.last();
        let problem = if entry.seq != number as u64 {
            Some(Problem::Sequence)
        } else if (entry.kind == Kind::Open) != last.is_none()
            || last.is_some_and(|last| last.case != entry.case)
        {
            Some(Problem::Case)
        } else if entry.prev != last.map_or(ZERO_HASH, |last| last.hash.as_str()) {
            Some(Problem::Prev)
        } else if entry.hash != entry.computed_hash() {
            Some(Problem::Hash)
        } else {
            None
        };
        if let Some(problem) = problem {
            case.broken = fail(problem);
            break;
        }
        case.entries.push(entry);
    }
    case
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 2026-12-25T10:00:00Z.
    pub const T0: Millis = 1_798_192_800_000;

    pub fn draft(kind: Kind, title: &str, text: &str) -> Draft {
        Draft {
            kind: Some(kind),
            pane: "web1".into(),
            host: "web1.example.org".into(),
            user: "admin".into(),
            title: title.into(),
            text: text.into(),
            ..Draft::default()
        }
    }

    /// A case file of four entries.
    pub fn sample() -> String {
        let mut entries: Vec<Entry> = Vec::new();
        let drafts = [
            Draft {
                title: "Disk full on web1".into(),
                ..Draft::default()
            },
            draft(Kind::Pane, "", ""),
            Draft {
                exit: Some(1),
                when: Some(T0 + 500),
                ..draft(Kind::Block, "df -h", "/dev/sda1 100%\n\"quoted\" \\ back")
            },
            draft(Kind::Note, "", "Löschen von /var/log/old\tgeprüft"),
        ];
        for (index, draft) in drafts.iter().enumerate() {
            let entry = next_entry("INC-42", entries.last(), draft, T0 + index as u64 * 1000);
            entries.push(entry);
        }
        entries.iter().map(|entry| entry.to_line() + "\n").collect()
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    fn join(lines: &[String]) -> String {
        lines.iter().map(|line| format!("{line}\n")).collect()
    }

    /// The line with one value changed (by JSON, so it stays a valid line).
    fn with_value(line: &str, key: &str, value: serde_json::Value) -> String {
        let mut object: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line).expect("an object");
        object.insert(key.to_owned(), value);
        serde_json::Value::Object(object).to_string()
    }

    fn broken(text: &str) -> Option<Broken> {
        read(text).broken
    }

    #[test]
    fn a_written_case_reads_back_intact() {
        let text = sample();
        let case = read(&text);
        assert!(case.intact(), "{:?}", case.broken);
        assert_eq!(case.entries.len(), 4);
        assert_eq!(case.id(), "INC-42");
        assert_eq!(case.title(), "Disk full on web1");
        assert_eq!(case.entries[0].kind, Kind::Open);
        assert_eq!(case.entries[0].prev, ZERO_HASH);
        assert_eq!(case.entries[2].exit, Some(1));
        assert_eq!(case.entries[2].when, Some(T0 + 500));
        assert_eq!(case.entries[3].text, "Löschen von /var/log/old\tgeprüft");
        assert_eq!(case.head(), case.entries[3].hash);
        // Each entry is linked to the one before.
        for pair in case.entries.windows(2) {
            assert_eq!(pair[1].prev, pair[0].hash);
        }
        // Writing the entries again gives the same bytes.
        let again: String = case.entries.iter().map(|e| e.to_line() + "\n").collect();
        assert_eq!(again, text);
    }

    #[test]
    fn the_canonical_form_is_length_prefixed_and_fixed() {
        let entry = next_entry("A", None, &Draft::default(), T0);
        let canonical = String::from_utf8(entry.canonical()).expect("UTF-8");
        assert_eq!(
            canonical,
            "v:13:patina-case-1\ncase:1:A\nseq:1:1\nat:24:2026-12-25T10:00:00.000Z\nkind:4:open\n\
             when:0:\npane:0:\nhost:0:\nuser:0:\ntitle:0:\ntext:0:\nexit:0:\n\
             prev:64:0000000000000000000000000000000000000000000000000000000000000000\n"
        );
        // A known value, so another implementation can check itself against it.
        assert_eq!(
            entry.hash,
            crate::plugin::repo::sha256_hex(canonical.as_bytes())
        );
        // Lengths are bytes: a value cannot run into the next field.
        let a = next_entry("A", None, &draft(Kind::Note, "x\ntext:0:", ""), T0);
        let b = next_entry("A", None, &draft(Kind::Note, "x", "text:0:"), T0);
        assert_ne!(a.hash, b.hash);
    }

    /// The mandatory test: the chain shows every kind of change.
    #[test]
    fn the_hash_chain_detects_changes() {
        let original = lines(&sample());
        assert!(read(&join(&original)).intact());

        // A changed value (hash left as it was): that entry.
        let mut changed = original.clone();
        changed[2] = with_value(&changed[2], "text", "/dev/sda1 12%".into());
        assert_eq!(
            broken(&join(&changed)),
            Some(Broken {
                entry: 3,
                problem: Problem::Hash
            })
        );

        // A changed value with a new hash: the next entry no longer links to it.
        let mut rehashed = original.clone();
        let mut entry = read(&join(&original)).entries[1].clone();
        entry.host = "elsewhere".into();
        entry.hash = entry.computed_hash();
        rehashed[1] = entry.to_line();
        assert_eq!(
            broken(&join(&rehashed)),
            Some(Broken {
                entry: 3,
                problem: Problem::Prev
            })
        );

        // A removed entry.
        let mut removed = original.clone();
        removed.remove(1);
        assert_eq!(
            broken(&join(&removed)),
            Some(Broken {
                entry: 2,
                problem: Problem::Sequence
            })
        );
        // ... also with the numbers after it made to fit again.
        let mut renumbered = removed.clone();
        for (index, line) in renumbered.iter_mut().enumerate().skip(1) {
            *line = with_value(line, "seq", (index as u64 + 1).into());
        }
        assert_eq!(
            broken(&join(&renumbered)),
            Some(Broken {
                entry: 2,
                problem: Problem::Prev
            })
        );

        // Reordered entries.
        let mut reordered = original.clone();
        reordered.swap(2, 3);
        assert_eq!(
            broken(&join(&reordered)),
            Some(Broken {
                entry: 3,
                problem: Problem::Sequence
            })
        );

        // A changed `prev` (its own hash left): the link breaks.
        let mut prev = original.clone();
        prev[3] = with_value(&prev[3], "prev", ZERO_HASH.into());
        assert_eq!(
            broken(&join(&prev)),
            Some(Broken {
                entry: 4,
                problem: Problem::Prev
            })
        );
        // ... and with its hash made to fit: still the link.
        let mut entry = read(&join(&original)).entries[3].clone();
        entry.prev = "1".repeat(64);
        entry.hash = entry.computed_hash();
        let mut relinked = original.clone();
        relinked[3] = entry.to_line();
        assert_eq!(
            broken(&join(&relinked)),
            Some(Broken {
                entry: 4,
                problem: Problem::Prev
            })
        );

        // A changed hash.
        let mut hash = original.clone();
        hash[0] = with_value(&hash[0], "hash", "f".repeat(64).into());
        assert_eq!(broken(&join(&hash)).map(|b| b.entry), Some(1));

        // An entry of another case spliced in (its own chain is fine).
        let mut spliced = original.clone();
        spliced[1] = with_value(&spliced[1], "case", "INC-43".into());
        assert_eq!(
            broken(&join(&spliced)),
            Some(Broken {
                entry: 2,
                problem: Problem::Case
            })
        );

        // A cut last line (an interrupted write): reported, the entries before are kept.
        let mut text = join(&original);
        text.truncate(text.len() - 20);
        let case = read(&text);
        assert_eq!(
            case.broken,
            Some(Broken {
                entry: 4,
                problem: Problem::Incomplete
            })
        );
        assert_eq!(case.entries.len(), 3);
        // Even a whole last line without its line break counts as incomplete.
        let text = join(&original);
        assert_eq!(
            broken(&text[..text.len() - 1]).map(|b| b.problem),
            Some(Problem::Incomplete)
        );

        // Whole entries removed at the end leave a valid, shorter chain: only the count and
        // the head hash show it (documented limit).
        let shorter = read(&join(&original[..3]));
        assert!(shorter.intact());
        assert_ne!(shorter.head(), read(&join(&original)).head());
    }

    #[test]
    fn bad_lines_are_refused_at_the_trust_boundary() {
        let good = lines(&sample());
        let at_first = |line: String| broken(&join(&[line]));
        let unreadable = Some(Broken {
            entry: 1,
            problem: Problem::Unreadable,
        });
        assert_eq!(
            broken(""),
            Some(Broken {
                entry: 1,
                problem: Problem::Empty
            })
        );
        assert_eq!(at_first("not json".into()), unreadable);
        assert_eq!(at_first("[]".into()), unreadable);
        // Unknown, missing and doubled keys.
        assert_eq!(
            at_first(with_value(&good[0], "extra", "x".into())),
            unreadable
        );
        let missing = good[0].replace("\"exit\":\"\",", "");
        assert_eq!(at_first(missing), unreadable);
        let doubled = good[0].replacen('{', "{\"exit\":\"\",", 1);
        assert_eq!(at_first(doubled), unreadable);
        // Values that are not allowed.
        for (key, value) in [
            ("v", serde_json::json!("patina-case-2")),
            ("at", "2026-13-01T00:00:00.000Z".into()),
            ("when", "yesterday".into()),
            ("kind", "shell".into()),
            ("exit", "01".into()),
            ("case", "".into()),
            ("title", "a\u{1b}[31m".into()),
            ("pane", "a\u{202e}b".into()),
            ("text", "x".repeat(MAX_TEXT + 1).into()),
            ("prev", "A".repeat(64).into()),
            ("seq", "1".into()),
        ] {
            assert_eq!(
                at_first(with_value(&good[0], key, value)),
                unreadable,
                "{key}"
            );
        }
        // A line longer than the limit is not parsed at all.
        assert_eq!(at_first("x".repeat(MAX_LINE + 1)), unreadable);
        // Only the first entry opens the case.
        let second_open = with_value(&good[1], "kind", "open".into());
        assert_eq!(
            broken(&join(&[good[0].clone(), second_open])).map(|b| b.problem),
            Some(Problem::Case)
        );
    }

    #[test]
    fn drafts_are_cleaned_and_capped() {
        let first = next_entry("  INC\n1 ", None, &Draft::default(), T0);
        assert_eq!(first.case, "INC 1");
        let messy = Draft {
            kind: Some(Kind::Open),
            pane: "a\u{1b}b".into(),
            title: "x".repeat(MAX_TITLE + 10),
            text: format!("ok\r\nline\u{7}\u{202e}{}", "y".repeat(MAX_TEXT)),
            ..Draft::default()
        };
        let entry = next_entry("INC 1", Some(&first), &messy, T0 - 5000);
        // A later entry is never an `open` one, and never earlier than the one before.
        assert_eq!(entry.kind, Kind::Note);
        assert_eq!(entry.at, T0);
        assert_eq!(entry.pane, "ab");
        assert_eq!(entry.title.len(), MAX_TITLE);
        assert!(entry.text.starts_with("ok\nline"));
        assert_eq!(entry.text.len(), MAX_TEXT);
        let text = format!("{}\n{}\n", first.to_line(), entry.to_line());
        assert!(read(&text).intact());
        assert_eq!(clean_text("a\r\nb").0, "a\nb");
        assert_eq!(clean_id("   "), None);
        assert_eq!(clean_title(" Disk\nfull ").as_deref(), Some("Disk full"));
    }

    #[test]
    fn a_noted_head_is_read_and_compared() {
        let text = sample();
        let case = read(&text);
        let head = case.head().to_owned();
        let second = case.entries[1].hash.clone();
        let noted = |text: &str| parse_noted(text).expect(text);
        // As copied, upper case, with the count, or only the 16 digits the card shows.
        assert_eq!(
            noted(&format!("Head: {} (4 entries)", head.to_uppercase())),
            Noted {
                hash: head.clone(),
                count: Some(4)
            }
        );
        assert_eq!(noted(&head[..16]).count, None);
        for bad in [
            "",
            "4",
            "deadbeef",
            &format!("{head} {head}"),
            &format!("1 2 {head}"),
        ] {
            assert_eq!(parse_noted(bad), None, "{bad:?}");
        }
        let compare = |text: &str| compare_head(&case, &noted(text));
        assert_eq!(compare(&head), HeadMatch::Same);
        assert_eq!(compare(&format!("{} 4", &head[..16])), HeadMatch::Same);
        // An older head: the file has more entries since.
        assert_eq!(compare(&format!("{second} 2")), HeadMatch::Grown { at: 2 });
        // Not in the chain: with the count, where the difference must be.
        let other = "ab".repeat(32);
        assert_eq!(
            compare(&format!("{other} 3")),
            HeadMatch::Differs { noted: Some(3) }
        );
        assert_eq!(compare(&other), HeadMatch::Differs { noted: None });
        // The same entries with a changed one: the noted head is gone.
        let changed = text.replace("df -h", "df -H");
        let changed = read(&changed);
        assert!(!changed.intact());
        assert_eq!(
            compare_head(&changed, &noted(&head)),
            HeadMatch::Differs { noted: None }
        );
        // The noted head is the last good entry of a file that goes on broken.
        let cut = read(&format!("{text}{{\"v\":"));
        assert_eq!(
            compare_head(&cut, &noted(&head)),
            HeadMatch::Grown { at: 4 }
        );
    }
}
