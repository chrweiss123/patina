// SPDX-License-Identifier: GPL-3.0-or-later
//! Fluent catalogues per module and per plugin with a fallback chain.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//!
//! A catalogue holds one Fluent bundle per module and language. The texts of a module never see
//! the messages of another. Lookup chain: the chosen language (the exact tag, then its bare
//! language) → the fallback language → the message id itself, so a text is never empty and a
//! missing translation is visible but harmless. An id may name an attribute: `save.tooltip`.
//!
//! The catalogue is fed with `.ftl` files that may come from a plugin, so everything is bounded:
//! a file has at most [`MAX_FTL_BYTES`] bytes and [`MAX_ENTRIES`] entries, and one entry at most
//! [`MAX_OPENERS`] placeables and calls (this keeps the recursion of the parser shallow whatever
//! the text looks like); a result is cut at [`MAX_OUTPUT`] bytes. Nothing panics: a bad file is
//! refused with a list of [`FtlError`]s and the catalogue stays as it was.
//!
//! Bidi isolation marks around placeables are off: the result may go to a terminal.
#![forbid(unsafe_code)]

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use patina_ids::ModuleId;
use std::collections::BTreeMap;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;
use unic_langid::LanguageIdentifier;

/// Largest accepted `.ftl` file in bytes.
pub const MAX_FTL_BYTES: usize = 128 * 1024;
/// Most entries (messages, terms, comments) in one file.
pub const MAX_ENTRIES: usize = 4096;
/// Most `{` and `(` in one entry (the lines from one `id =` to the next).
pub const MAX_OPENERS: usize = 64;
/// A formatted text is cut at this many bytes (on a character boundary).
pub const MAX_OUTPUT: usize = 64 * 1024;
/// At most this many errors are reported for one file.
const MAX_ERRORS: usize = 16;

/// A language tag such as `en`, `de` or `de-AT`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Locale(pub String);

impl Locale {
    pub fn new(tag: &str) -> Locale {
        Locale(tag.to_owned())
    }

    /// The canonical form (`de-at` → `de-AT`); `None` if the tag is not a language tag.
    fn langid(&self) -> Option<LanguageIdentifier> {
        if self.0.len() > 35 {
            return None;
        }
        self.0.parse().ok()
    }
}

/// Why a `.ftl` file was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FtlError {
    pub message: String,
    /// 1-based line, if the error has a place in the file.
    pub line: Option<usize>,
}

impl fmt::Display for FtlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "line {l}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for FtlError {}

fn refuse(message: impl Into<String>, line: Option<usize>) -> Vec<FtlError> {
    vec![FtlError {
        message: message.into(),
        line,
    }]
}

enum Arg {
    Text(String),
    Number(f64),
}

/// The values of a message: `name -> text | number`.
#[derive(Default)]
pub struct Args(Vec<(String, Arg)>);

impl Args {
    pub fn new() -> Args {
        Args::default()
    }
    pub fn text(mut self, name: &str, value: impl Into<String>) -> Args {
        self.0.push((name.to_owned(), Arg::Text(value.into())));
        self
    }
    pub fn number(mut self, name: &str, value: f64) -> Args {
        self.0.push((name.to_owned(), Arg::Number(value)));
        self
    }
    fn fluent(&self) -> FluentArgs<'_> {
        let mut out = FluentArgs::with_capacity(self.0.len());
        for (k, v) in &self.0 {
            match v {
                Arg::Text(t) => out.set(k.as_str(), t.as_str()),
                Arg::Number(n) => out.set(k.as_str(), *n),
            }
        }
        out
    }
}

/// One file: its bundle and the ids of its messages.
struct Entry {
    bundle: FluentBundle<FluentResource>,
    ids: Vec<String>,
}

impl Entry {
    /// `id` or `id.attribute`: the message and the attribute, if both exist and have a text.
    fn format(&self, id: &str, args: &FluentArgs<'_>) -> Option<String> {
        let (name, attr) = match id.split_once('.') {
            Some((n, a)) => (n, Some(a)),
            None => (id, None),
        };
        let message = self.bundle.get_message(name)?;
        let pattern = match attr {
            Some(a) => message.get_attribute(a)?.value(),
            None => message.value()?,
        };
        let mut errors = Vec::new();
        let mut out = catch_unwind(AssertUnwindSafe(|| {
            self.bundle
                .format_pattern(pattern, Some(args), &mut errors)
                .into_owned()
        }))
        .ok()?;
        if out.len() > MAX_OUTPUT {
            let mut end = MAX_OUTPUT;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
        }
        Some(out)
    }

    fn has(&self, id: &str) -> bool {
        let (name, attr) = match id.split_once('.') {
            Some((n, a)) => (n, Some(a)),
            None => (id, None),
        };
        self.bundle.get_message(name).is_some_and(|m| match attr {
            Some(a) => m.get_attribute(a).is_some(),
            None => m.value().is_some(),
        })
    }
}

/// A file in the catalogue: parsed, or (built-in files) kept as text until it is first asked for.
enum Slot {
    Ready(Entry),
    Lazy {
        ftl: &'static str,
        langid: LanguageIdentifier,
        /// `None`: the file is refused (a built-in one never is, a test sees to that).
        entry: OnceLock<Option<Entry>>,
    },
}

impl Slot {
    fn entry(&self) -> Option<&Entry> {
        match self {
            Slot::Ready(entry) => Some(entry),
            Slot::Lazy { ftl, langid, entry } => {
                entry.get_or_init(|| build(langid, ftl).ok()).as_ref()
            }
        }
    }
}

/// The catalogues of all modules and plugins, by language.
pub struct Catalog {
    fallback: Locale,
    entries: BTreeMap<(ModuleId, String), Slot>,
}

impl Catalog {
    /// `fallback` is the language every module must be complete in (`en`).
    pub fn new(fallback: Locale) -> Self {
        Catalog {
            fallback,
            entries: BTreeMap::new(),
        }
    }

    /// Adds (or replaces) the file of `module` in `locale`. On any error nothing changes.
    pub fn add(
        &mut self,
        module: &ModuleId,
        locale: &Locale,
        ftl: &str,
    ) -> Result<(), Vec<FtlError>> {
        let Some(langid) = locale.langid() else {
            return Err(refuse("not a language tag", None));
        };
        let entry = build(&langid, ftl)?;
        self.entries
            .insert((module.clone(), langid.to_string()), Slot::Ready(entry));
        Ok(())
    }

    /// Adds the file of a built-in module, parsed when it is first asked for: most files are
    /// never asked for (the language the user does not read, modules that are off). Only the tag
    /// is checked here. A file that cannot be parsed then gives no text (the id shows), so a
    /// built-in file needs a test that every id of it is found.
    pub fn add_static(
        &mut self,
        module: &ModuleId,
        locale: &Locale,
        ftl: &'static str,
    ) -> Result<(), Vec<FtlError>> {
        let Some(langid) = locale.langid() else {
            return Err(refuse("not a language tag", None));
        };
        let key = (module.clone(), langid.to_string());
        let slot = Slot::Lazy {
            ftl,
            langid,
            entry: OnceLock::new(),
        };
        self.entries.insert(key, slot);
        Ok(())
    }

    /// Drops every language of `module` (the module was switched off or the plugin removed).
    pub fn remove_module(&mut self, module: &ModuleId) {
        self.entries.retain(|(m, _), _| m != module);
    }

    /// The text of `id` for `module` in `locale`; falls back as described above, the last step
    /// is `id` itself.
    pub fn tr(&self, locale: &Locale, module: &ModuleId, id: &str, args: &Args) -> String {
        let fargs = args.fluent();
        for tag in self.chain(locale) {
            if let Some(text) = self
                .entry(module, &tag)
                .and_then(|e| e.format(id, &fargs))
                .filter(|t| !t.is_empty())
            {
                return text;
            }
        }
        id.to_owned()
    }

    /// True if `module` has a text for `id` in any language.
    pub fn has(&self, module: &ModuleId, id: &str) -> bool {
        self.entries
            .iter()
            .any(|((m, _), slot)| m == module && slot.entry().is_some_and(|e| e.has(id)))
    }

    /// Ids of the fallback language that `locale` lacks, sorted. Everything, if the module has
    /// no file in `locale`; nothing, if `locale` is the fallback language.
    pub fn missing(&self, module: &ModuleId, locale: &Locale) -> Vec<String> {
        let (Some(base), Some(want)) = (self.fallback.langid(), locale.langid()) else {
            return Vec::new();
        };
        if base == want {
            return Vec::new();
        }
        let Some(base) = self.entry(module, &base.to_string()) else {
            return Vec::new();
        };
        let have = self.entry(module, &want.to_string());
        base.ids
            .iter()
            .filter(|id| !have.is_some_and(|e| e.has(id)))
            .cloned()
            .collect()
    }

    fn entry(&self, module: &ModuleId, tag: &str) -> Option<&Entry> {
        self.entries
            .get(&(module.clone(), tag.to_owned()))
            .and_then(Slot::entry)
    }

    /// The tags to try, best first, without repeats.
    fn chain(&self, locale: &Locale) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in [locale, &self.fallback] {
            if let Some(mut id) = l.langid() {
                out.push(id.to_string());
                id.region = None;
                id.script = None;
                id.clear_variants();
                out.push(id.to_string());
            }
        }
        let mut seen = Vec::new();
        out.retain(|t| {
            let new = !seen.contains(t);
            seen.push(t.clone());
            new
        });
        out
    }
}

/// The checked and parsed file `ftl` in the language `langid`.
fn build(langid: &LanguageIdentifier, ftl: &str) -> Result<Entry, Vec<FtlError>> {
    if ftl.len() > MAX_FTL_BYTES {
        return Err(refuse(
            format!("file larger than {MAX_FTL_BYTES} bytes"),
            None,
        ));
    }
    scan(ftl)?;
    check_escapes(ftl)?;
    // Backstop: a panic of the parser (see `check_escapes`) must only refuse the file.
    let parsed = catch_unwind(AssertUnwindSafe(|| FluentResource::try_new(ftl.to_owned())))
        .map_err(|_| refuse("the Fluent parser failed on this file", None))?;
    let resource = match parsed {
        Ok(r) => r,
        Err((_, errors)) => {
            return Err(errors
                .iter()
                .take(MAX_ERRORS)
                .map(|e| FtlError {
                    message: e.to_string(),
                    line: Some(line_of(ftl, e.pos.start)),
                })
                .collect())
        }
    };
    if resource.entries().count() > MAX_ENTRIES {
        return Err(refuse(format!("more than {MAX_ENTRIES} entries"), None));
    }
    let mut bundle = FluentBundle::new_concurrent(vec![langid.clone()]);
    bundle.set_use_isolating(false);
    // NUMBER(); a failure here only means the function is missing.
    let _ = bundle.add_builtins();
    if let Err(errors) = bundle.add_resource(resource) {
        return Err(errors
            .iter()
            .take(MAX_ERRORS)
            .map(|e| FtlError {
                message: e.to_string(),
                line: None,
            })
            .collect());
    }
    let mut ids: Vec<String> = message_ids(ftl)
        .into_iter()
        .filter(|id| bundle.get_message(id).is_some_and(|m| m.value().is_some()))
        .map(str::to_owned)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let entry = Entry { bundle, ids };
    // fluent-bundle 0.16 panics (`unreachable!`) when some cyclic or over-long messages
    // with selects are formatted (found by the fuzz target). Format every message once
    // without arguments: a file that does so is refused, see also `Entry::format`.
    let no_args = FluentArgs::new();
    if let Some(id) = entry
        .ids
        .iter()
        .find(|id| entry.format(id, &no_args).is_none())
    {
        return Err(refuse(format!("message `{id}` cannot be formatted"), None));
    }
    Ok(entry)
}

fn line_of(text: &str, byte: usize) -> usize {
    let end = byte.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// What a line at column 0 starts. Inside a placeable such a line is never valid, so it ends
/// the nesting of the entry before it (the parser fails there and unwinds).
#[derive(PartialEq)]
enum Start<'a> {
    Comment,
    Term,
    Message(&'a str),
}

fn start_of(line: &str) -> Option<Start<'_>> {
    if line.starts_with('#') {
        return Some(Start::Comment);
    }
    let (term, rest) = match line.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, line),
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(rest.len());
    let (id, tail) = rest.split_at(end);
    if !id.starts_with(|c: char| c.is_ascii_alphabetic())
        || !tail.trim_start_matches(' ').starts_with('=')
    {
        return None;
    }
    Some(if term {
        Start::Term
    } else {
        Start::Message(id)
    })
}

/// The recursion of the Fluent parser is one level per `{` or `(` that is still open, and it is
/// not limited by the parser. An entry cannot nest deeper than it has openers, so counting them
/// per entry (strings and comments included: this only over-counts) bounds the stack use.
fn scan(ftl: &str) -> Result<(), Vec<FtlError>> {
    let mut openers = 0usize;
    for (n, line) in ftl.split('\n').enumerate() {
        match start_of(line) {
            Some(Start::Comment) => {
                openers = 0;
                continue;
            }
            Some(_) => openers = 0,
            None => {}
        }
        openers += line.bytes().filter(|b| matches!(b, b'{' | b'(')).count();
        if openers > MAX_OPENERS {
            return Err(refuse(
                format!("more than {MAX_OPENERS} placeables or calls in one entry"),
                Some(n + 1),
            ));
        }
    }
    Ok(())
}

/// fluent-syntax 0.12 builds the error of a malformed `\u` or `\U` escape by slicing one byte
/// past the first bad byte and panics if that is the start of a multi-byte character (found by
/// the fuzz target). Such a file is invalid anyway: refuse it before the parser sees it.
fn check_escapes(ftl: &str) -> Result<(), Vec<FtlError>> {
    let b = ftl.as_bytes();
    for (i, w) in b.windows(2).enumerate() {
        let len = match w {
            [b'\\', b'u'] => 4,
            [b'\\', b'U'] => 6,
            _ => continue,
        };
        let first_bad = b[i + 2..].iter().take(len).find(|c| !c.is_ascii_hexdigit());
        if first_bad.is_some_and(|c| *c >= 0x80) {
            return Err(refuse("invalid unicode escape", Some(line_of(ftl, i))));
        }
    }
    Ok(())
}

fn message_ids(ftl: &str) -> Vec<&str> {
    ftl.split('\n')
        .filter_map(|l| match start_of(l) {
            Some(Start::Message(id)) => Some(id),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str) -> ModuleId {
        ModuleId(s.into())
    }
    fn en() -> Locale {
        Locale::new("en")
    }
    fn de() -> Locale {
        Locale::new("de")
    }

    const EN: &str = "\
# a comment
hello = Hello, { $name }!
files = { $n ->
    [one] One file
   *[other] { $n } files
}
only-en = Only English
save = Save
    .tooltip = Save the file
-brand = Patina
about = About { -brand }
";
    const DE: &str = "\
hello = Hallo, { $name }!
files = { $n ->
    [one] Eine Datei
   *[other] { $n } Dateien
}
save = Speichern
about = Über { -brand }
-brand = Patina
";

    fn catalog() -> Catalog {
        let mut c = Catalog::new(en());
        c.add(&m("files"), &en(), EN).unwrap();
        c.add(&m("files"), &de(), DE).unwrap();
        c
    }

    fn tr(c: &Catalog, l: &Locale, id: &str, args: &Args) -> String {
        c.tr(l, &m("files"), id, args)
    }

    #[test]
    fn a_static_file_gives_the_same_texts_as_an_added_one() {
        let mut lazy = Catalog::new(en());
        lazy.add_static(&m("files"), &en(), EN).unwrap();
        lazy.add_static(&m("files"), &de(), DE).unwrap();
        let eager = catalog();
        let args = Args::new().text("name", "Anna").number("n", 2.0);
        for id in [
            "hello",
            "files",
            "only-en",
            "save",
            "save.tooltip",
            "about",
            "nothing",
        ] {
            for l in [en(), de()] {
                assert_eq!(
                    tr(&lazy, &l, id, &args),
                    tr(&eager, &l, id, &args),
                    "{id} {l:?}"
                );
            }
        }
        assert!(lazy.has(&m("files"), "only-en"));
        assert_eq!(
            lazy.missing(&m("files"), &de()),
            eager.missing(&m("files"), &de())
        );
    }

    #[test]
    fn a_static_file_is_parsed_only_when_it_is_asked_for() {
        let mut c = Catalog::new(en());
        c.add_static(&m("files"), &en(), EN).unwrap();
        c.add_static(&m("files"), &de(), DE).unwrap();
        let parsed = |c: &Catalog| {
            c.entries
                .values()
                .filter(|slot| match slot {
                    Slot::Ready(_) => true,
                    Slot::Lazy { entry, .. } => entry.get().is_some(),
                })
                .count()
        };
        assert_eq!(parsed(&c), 0);
        // English asked for: German stays text.
        assert_eq!(tr(&c, &en(), "save", &Args::new()), "Save");
        assert_eq!(parsed(&c), 1);
        assert_eq!(tr(&c, &de(), "save", &Args::new()), "Speichern");
        assert_eq!(parsed(&c), 2);
    }

    #[test]
    fn a_bad_static_file_gives_the_id_and_a_bad_tag_is_refused_at_once() {
        let mut c = Catalog::new(en());
        c.add_static(
            &m("files"),
            &en(),
            "broken = { $x
",
        )
        .unwrap();
        assert_eq!(tr(&c, &en(), "broken", &Args::new()), "broken");
        assert!(!c.has(&m("files"), "broken"));
        assert!(c
            .add_static(&m("files"), &Locale::new("not a tag!"), EN)
            .is_err());
    }

    #[test]
    fn translates_with_arguments_and_plurals() {
        let c = catalog();
        let none = Args::new();
        let a = Args::new().text("name", "Welt");
        assert_eq!(tr(&c, &de(), "hello", &a), "Hallo, Welt!");
        assert_eq!(tr(&c, &en(), "hello", &a), "Hello, Welt!");
        assert_eq!(
            tr(&c, &en(), "files", &Args::new().number("n", 1.0)),
            "One file"
        );
        assert_eq!(
            tr(&c, &en(), "files", &Args::new().number("n", 3.0)),
            "3 files"
        );
        assert_eq!(
            tr(&c, &de(), "files", &Args::new().number("n", 1.0)),
            "Eine Datei"
        );
        assert_eq!(
            tr(&c, &de(), "files", &Args::new().number("n", 2.0)),
            "2 Dateien"
        );
        assert_eq!(tr(&c, &de(), "about", &none), "Über Patina");
    }

    #[test]
    fn no_bidi_marks_around_arguments() {
        let c = catalog();
        let t = tr(&c, &en(), "hello", &Args::new().text("name", "x"));
        assert_eq!(t, "Hello, x!");
        assert!(!t.chars().any(|ch| ('\u{2066}'..='\u{2069}').contains(&ch)));
    }

    #[test]
    fn falls_back_to_en_and_then_to_the_id() {
        let c = catalog();
        let none = Args::new();
        assert_eq!(tr(&c, &de(), "only-en", &none), "Only English");
        assert_eq!(tr(&c, &de(), "nope", &none), "nope");
        assert_eq!(tr(&c, &en(), "", &none), "");
        // unknown module, unknown or broken language: the id, never a panic
        assert_eq!(c.tr(&de(), &m("other"), "hello", &none), "hello");
        assert_eq!(tr(&c, &Locale::new("not a tag!"), "save", &none), "Save");
        assert_eq!(tr(&c, &Locale::new(""), "save", &none), "Save");
        assert_eq!(tr(&c, &Locale::new("fr"), "save", &none), "Save");
        // a regional tag finds its language
        assert_eq!(tr(&c, &Locale::new("de-AT"), "save", &none), "Speichern");
        assert_eq!(tr(&c, &Locale::new("de-at"), "save", &none), "Speichern");
    }

    #[test]
    fn a_missing_argument_never_empties_the_text() {
        let c = catalog();
        let t = tr(&c, &en(), "hello", &Args::new());
        assert!(t.starts_with("Hello, "), "{t}");
    }

    #[test]
    fn attributes_by_dotted_id() {
        let c = catalog();
        let none = Args::new();
        assert_eq!(tr(&c, &en(), "save.tooltip", &none), "Save the file");
        assert_eq!(tr(&c, &de(), "save.tooltip", &none), "Save the file");
        assert_eq!(tr(&c, &en(), "save.nope", &none), "save.nope");
        assert!(c.has(&m("files"), "save.tooltip"));
        assert!(!c.has(&m("files"), "save.nope"));
    }

    #[test]
    fn has_and_missing() {
        let c = catalog();
        assert!(c.has(&m("files"), "only-en"));
        assert!(c.has(&m("files"), "hello"));
        assert!(!c.has(&m("files"), "nope"));
        assert!(!c.has(&m("files"), "-brand"));
        assert!(!c.has(&m("other"), "hello"));
        assert_eq!(c.missing(&m("files"), &de()), vec!["only-en"]);
        assert!(c.missing(&m("files"), &en()).is_empty());
        assert!(c.missing(&m("other"), &de()).is_empty());
        // a language the module has no file for lacks everything
        assert_eq!(
            c.missing(&m("files"), &Locale::new("fr")),
            vec!["about", "files", "hello", "only-en", "save"]
        );
    }

    #[test]
    fn modules_are_separate_and_can_be_removed() {
        let mut c = catalog();
        c.add(&m("ai"), &en(), "hello = Ask the AI\n").unwrap();
        // a message with attributes only has no text of its own: not listed as missing
        c.add(&m("attr"), &en(), "a =\n    .tip = Tip\nb = B\n")
            .unwrap();
        assert_eq!(c.missing(&m("attr"), &de()), vec!["b"]);
        assert_eq!(c.tr(&en(), &m("attr"), "a.tip", &Args::new()), "Tip");
        assert_eq!(c.tr(&en(), &m("ai"), "hello", &Args::new()), "Ask the AI");
        assert_eq!(c.tr(&en(), &m("ai"), "save", &Args::new()), "save");
        c.remove_module(&m("ai"));
        assert!(!c.has(&m("ai"), "hello"));
        assert_eq!(c.tr(&en(), &m("ai"), "hello", &Args::new()), "hello");
        assert!(c.has(&m("files"), "hello"));
        c.remove_module(&m("never-added"));
    }

    #[test]
    fn add_replaces_a_file_and_a_bad_file_changes_nothing() {
        let mut c = catalog();
        c.add(&m("files"), &en(), "save = Store\n").unwrap();
        assert_eq!(tr(&c, &en(), "save", &Args::new()), "Store");
        assert!(!c.has(&m("files"), "only-en"));
        let before = tr(&c, &en(), "save", &Args::new());
        let err = c.add(&m("files"), &en(), "save = {\n").unwrap_err();
        assert!(!err.is_empty());
        assert_eq!(tr(&c, &en(), "save", &Args::new()), before);
    }

    #[test]
    fn errors_name_the_line() {
        let mut c = Catalog::new(en());
        let err = c
            .add(&m("x"), &en(), "ok = fine\n\nbroken = { $a\nlater = fine\n")
            .unwrap_err();
        assert!(
            err.iter().any(|e| e.line == Some(3) || e.line == Some(4)),
            "{err:?}"
        );
        assert!(err[0].to_string().starts_with("line "));
        let err = c.add(&m("x"), &en(), "a = 1\na = 2\n").unwrap_err();
        assert!(!err.is_empty());
        let err = c.add(&m("x"), &Locale::new("x y"), "a = 1\n").unwrap_err();
        assert_eq!(err[0].message, "not a language tag");
        assert!(c
            .add(&m("x"), &Locale::new(&"a".repeat(100)), "a = 1\n")
            .is_err());
    }

    #[test]
    fn size_limits() {
        let mut c = Catalog::new(en());
        let big = format!("a = {}\n", "x".repeat(MAX_FTL_BYTES));
        assert!(c.add(&m("x"), &en(), &big).is_err());
        let many: String = (0..=MAX_ENTRIES).map(|i| format!("m{i} = x\n")).collect();
        assert!(many.len() < MAX_FTL_BYTES);
        assert!(c.add(&m("x"), &en(), &many).is_err());
        let ok: String = (0..MAX_ENTRIES).map(|i| format!("m{i} = x\n")).collect();
        c.add(&m("x"), &en(), &ok).unwrap();
        // the output is cut
        let long = Args::new().text("v", "y".repeat(MAX_OUTPUT * 2));
        c.add(&m("y"), &en(), "t = { $v }\n").unwrap();
        assert_eq!(c.tr(&en(), &m("y"), "t", &long).len(), MAX_OUTPUT);
        // on a character boundary
        let long = Args::new().text("v", "ä".repeat(MAX_OUTPUT));
        let t = c.tr(&en(), &m("y"), "t", &long);
        assert!(t.len() <= MAX_OUTPUT && t.chars().all(|ch| ch == 'ä'));
    }

    #[test]
    fn hostile_files_are_refused_or_harmless() {
        let mut c = Catalog::new(en());
        // nesting: refused before the parser runs
        for src in [
            format!("a = {}\n", "{".repeat(100_000)),
            format!(
                "a = {}x{}\n",
                "{ ".repeat(MAX_OPENERS + 1),
                "}".repeat(MAX_OPENERS + 1)
            ),
            format!("a = {}\n", "F(".repeat(MAX_OPENERS + 1)),
            format!("a = {{\n{}", "{\n".repeat(MAX_OPENERS + 1)),
        ] {
            let err = c.add(&m("x"), &en(), &src).unwrap_err();
            assert!(err[0].message.contains("placeables"), "{}", err[0]);
        }
        // the limit is per entry, not per file
        let many: String = (0..200)
            .map(|i| format!("m{i} = {{ \"a\" }}{{ \"b\" }}\n"))
            .collect();
        c.add(&m("x"), &en(), &many).unwrap();
        // a "unbalanced quote" cannot hide braces from the count
        let sneaky = format!("a = {{ $x ->\n [k] \"\n{}", "{ ".repeat(MAX_OPENERS + 1));
        assert!(c.add(&m("x"), &en(), &sneaky).is_err());
    }

    /// `depth` selects nested in each other's default variant.
    fn nested_selects(depth: usize) -> String {
        let mut s = String::from("a = { $n ->\n");
        for i in 1..depth {
            s += &format!("{}*[other] {{ $n ->\n", " ".repeat(i + 1));
        }
        s += &format!("{}*[other] x\n", " ".repeat(depth + 1));
        for i in (0..depth).rev() {
            s += &format!("{}}}\n", " ".repeat(i + 1));
        }
        s
    }

    /// The deepest an accepted entry can nest must not overflow the 2 MiB stack of a test thread (debug build), in the parser,
    /// the resolver and the drop of the tree.
    #[test]
    fn deepest_accepted_nesting_fits_the_stack_of_a_test_thread() {
        let cases = [
            format!(
                "a = {}x{}\n",
                "{ ".repeat(MAX_OPENERS),
                "}".repeat(MAX_OPENERS)
            ),
            format!(
                "a = {{ {}$n{} }}\n",
                "NUMBER(".repeat(MAX_OPENERS - 1),
                ")".repeat(MAX_OPENERS - 1)
            ),
            nested_selects(MAX_OPENERS),
        ];
        for src in cases {
            let t = std::thread::Builder::new()
                .stack_size(2 * 1024 * 1024)
                .spawn(move || {
                    let mut c = Catalog::new(en());
                    c.add(&m("x"), &en(), &src).unwrap();
                    assert!(!c
                        .tr(&en(), &m("x"), "a", &Args::new().number("n", 1.0))
                        .is_empty());
                    drop(c);
                })
                .unwrap();
            t.join().expect("stack overflow or panic");
        }
    }

    #[test]
    fn a_malformed_unicode_escape_is_an_error_not_a_panic() {
        // found by the fuzz target: fluent-syntax panics on a non-ASCII byte after `\u1`
        let mut c = Catalog::new(en());
        for src in [
            "a = { \"\\u1\u{420}4\" }\n",
            "a = { \"\\U12345\u{e4}\" }\n",
            "a = \\u\u{e4}\n",
        ] {
            let err = c.add(&m("x"), &en(), src).unwrap_err();
            assert_eq!(err[0].message, "invalid unicode escape", "{src}");
            assert_eq!(err[0].line, Some(1));
            assert!(!c.has(&m("x"), "a"));
        }
        // valid escapes and an ASCII mistake still go through the parser
        c.add(&m("x"), &en(), "a = { \"\\u00e4\\U01F600\" }\n")
            .unwrap();
        assert!(c.add(&m("x"), &en(), "b = { \"\\u00g4\" }\n").is_err());
    }

    #[test]
    fn cycles_and_expansion_are_bounded() {
        let mut c = Catalog::new(en());
        c.add(&m("x"), &en(), "a = { b }\nb = { a }\nself = { self }\n")
            .unwrap();
        for id in ["a", "b", "self"] {
            let t = c.tr(&en(), &m("x"), id, &Args::new());
            assert!(!t.is_empty() && t.len() < 1000, "{id}: {t}");
        }
        // 10 levels with 10 references each: 10^10 without a limit
        let mut ftl = String::from("l0 = xxxxxxxxxx\n");
        for i in 1..=10 {
            ftl += &format!("l{i} = {}\n", format!("{{ l{} }}", i - 1).repeat(10));
        }
        c.add(&m("y"), &en(), &ftl).unwrap();
        let t = c.tr(&en(), &m("y"), "l10", &Args::new());
        assert!(t.len() <= MAX_OUTPUT);
    }

    #[test]
    fn odd_values_do_not_panic() {
        let mut c = Catalog::new(en());
        c.add(
            &m("x"),
            &en(),
            "n = { $n }\nf = { NUMBER($n) }\nd = { DATETIME($n) }\n",
        )
        .unwrap();
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0, 1e300, 0.1] {
            for id in ["n", "f", "d"] {
                assert!(!c
                    .tr(&en(), &m("x"), id, &Args::new().number("n", v))
                    .is_empty());
            }
        }
        for s in ["", "\u{0}", "{ $n }", "\u{202e}", "ä\nö"] {
            let t = c.tr(&en(), &m("x"), "n", &Args::new().text("n", s));
            assert_eq!(t, if s.is_empty() { "n" } else { s });
        }
        assert_eq!(
            c.tr(&en(), &m("x"), "n", &Args::new().number("n", 3.0)),
            "3"
        );
        assert_eq!(
            c.tr(&en(), &m("x"), "f", &Args::new().number("n", 3.0)),
            "3"
        );
        // a language without plural rules still selects
        let tlh = Locale::new("tlh");
        c.add(
            &m("z"),
            &tlh,
            "p = { $n ->\n    [one] a\n   *[other] b\n}\n",
        )
        .unwrap();
        assert!(!c
            .tr(&tlh, &m("z"), "p", &Args::new().number("n", 1.0))
            .is_empty());
    }

    #[test]
    fn locale_tags_compare_by_canonical_form() {
        let mut c = Catalog::new(en());
        c.add(&m("x"), &Locale::new("de-at"), "a = Servus\n")
            .unwrap();
        assert_eq!(
            c.tr(&Locale::new("de-AT"), &m("x"), "a", &Args::new()),
            "Servus"
        );
        assert_eq!(c.tr(&Locale::new("de"), &m("x"), "a", &Args::new()), "a");
    }
}
