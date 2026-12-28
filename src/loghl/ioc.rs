// SPDX-License-Identifier: GPL-3.0-or-later
//! IOC lists (indicators of compromise: addresses, domains, hashes, URLs) from the user's own
//! files, and finding their entries in a row of text.
//!
//! # Files
//! * Text (any name not ending in `.csv`): one entry per line, the first word of the line;
//!   what follows it is a note. Lines starting with `#` are comments.
//! * CSV (`.csv`): the first column, or the column whose header is `ioc`, `indicator` or
//!   `value` (any case; the header line is then no entry). Fields may be quoted (`"a,b"`).
//!   Lines starting with `#` are comments.
//!
//! An entry is compared without case. Defanged forms are made whole again (`evil[.]com`,
//! `hxxp://`). Entries shorter than [`MIN_ENTRY_CHARS`], longer than [`MAX_LINE_CHARS`] or
//! with white space, control or hidden characters inside are left out (counted as skipped).
//!
//! # Bounds
//! A file is read only when it is a regular file of at most [`MAX_FILE_BYTES`]; at most
//! [`MAX_FILES`] files and [`MAX_ENTRIES`] entries in all. The files are read when the
//! settings are applied, never while drawing.
//!
//! # Matching
//! No automaton: a row is cut into tokens (at white space, quotes, brackets and `,;|=`, then
//! once more at `/`, `@` and `:`), punctuation at a token's end is dropped, and each token, and
//! each match of the detectors (`detect.rs`), is looked up in a hash set. So an entry is found
//! as a whole token only, never inside a longer word (`evil.com` is not in `notevil.com`).

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use crate::cleantext::is_hidden;
use crate::i18n::{count_text, fill, tr};

use super::detect::Found;

/// Most entries kept, of all files together.
pub const MAX_ENTRIES: usize = 100_000;
/// Largest file read, in bytes.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Most files read.
pub const MAX_FILES: usize = 16;
/// Longest line (and so entry), in characters; a longer line is skipped.
pub const MAX_LINE_CHARS: usize = 512;
/// Shortest entry, in characters (shorter ones would colour ordinary words).
pub const MIN_ENTRY_CHARS: usize = 3;

/// The header names that pick a CSV column.
const COLUMN_NAMES: [&str; 3] = ["ioc", "indicator", "value"];

/// What one file gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// Normalised entries (see [`normalize`]), in file order; repeats are kept.
    pub entries: Vec<String>,
    /// Lines that were no comment and gave no entry.
    pub skipped: usize,
    /// More entries than there was room for; the rest is left out.
    pub cut: bool,
}

/// The entry an IOC list line gives: trimmed, without quotes around it, defanged forms made
/// whole (`[.]` to `.`, `hxxp` to `http`), lower case. `None` if it cannot match a token.
pub fn normalize(raw: &str) -> Option<String> {
    let text = raw.trim().trim_matches('"').trim();
    if text.chars().count() > MAX_LINE_CHARS {
        return None;
    }
    let mut entry = text.to_lowercase().replace("[.]", ".");
    if entry.starts_with("hxxp") {
        entry.replace_range(..4, "http");
    }
    // Checked after the changes: `[.]` alone is one character.
    let clean = !entry.chars().any(|c| c.is_whitespace() || is_hidden(c));
    (clean && entry.chars().count() >= MIN_ENTRY_CHARS).then_some(entry)
}

/// The fields of one CSV line: separated by commas, a field in double quotes may hold commas
/// and `""` for a quote.
fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let field = fields.last_mut().expect("never empty");
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            c => field.push(c),
        }
    }
    fields
}

/// The entries of an IOC list `text` (CSV if `csv`), at most `room` of them.
pub fn parse(text: &str, csv: bool, room: usize) -> Parsed {
    let mut parsed = Parsed::default();
    // The CSV column; `None` until the first line decided it.
    let mut column = (!csv).then_some(0);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.chars().count() > MAX_LINE_CHARS {
            parsed.skipped += 1;
            continue;
        }
        let raw = if csv {
            let fields = csv_fields(line);
            if column.is_none() {
                let named = fields.iter().position(|field| {
                    COLUMN_NAMES.contains(&field.trim().to_ascii_lowercase().as_str())
                });
                column = Some(named.unwrap_or(0));
                if named.is_some() {
                    continue;
                }
            }
            fields.get(column.unwrap_or(0)).cloned().unwrap_or_default()
        } else {
            line.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        match normalize(&raw) {
            Some(_) if parsed.entries.len() >= room => {
                parsed.cut = true;
                break;
            }
            Some(entry) => parsed.entries.push(entry),
            None => parsed.skipped += 1,
        }
    }
    parsed
}

/// The entries of all IOC lists, ready for matching.
#[derive(Clone, Debug, Default)]
pub struct IocSet {
    entries: HashSet<String>,
    /// Characters of the longest entry (longer tokens are not looked up).
    longest: usize,
}

impl IocSet {
    pub fn new(entries: impl IntoIterator<Item = String>) -> Self {
        let entries: HashSet<String> = entries.into_iter().collect();
        let longest = entries.iter().map(|e| e.chars().count()).max().unwrap_or(0);
        Self { entries, longest }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether `chars` is an entry (without case).
    fn holds(&self, chars: &[char]) -> bool {
        (MIN_ENTRY_CHARS..=self.longest).contains(&chars.len())
            && self
                .entries
                .contains(&chars.iter().collect::<String>().to_lowercase())
    }

    /// The ranges of `chars` that are entries: the `detected` matches that are, and the
    /// tokens (see the module documentation). Ordered, without overlaps (the longer wins).
    pub fn find(&self, chars: &[char], detected: &[Found]) -> Vec<Range<usize>> {
        if self.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<Range<usize>> = detected
            .iter()
            .map(|found| found.range.clone())
            .filter(|range| self.holds(&chars[range.clone()]))
            .collect();
        let coarse = |c: char| {
            c.is_whitespace()
                || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']')
                || matches!(c, '{' | '}' | ',' | ';' | '|' | '=' | '\0')
        };
        for token in tokens(chars, 0..chars.len(), coarse) {
            let fine: Vec<Range<usize>> =
                tokens(chars, token.clone(), |c| matches!(c, '/' | '@' | ':')).collect();
            for range in std::iter::once(token).chain(fine) {
                let range = trimmed(chars, range);
                if self.holds(&chars[range.clone()]) {
                    hits.push(range);
                }
            }
        }
        hits.sort_by_key(|range| (range.start, std::cmp::Reverse(range.end)));
        let mut kept: Vec<Range<usize>> = Vec::new();
        for range in hits {
            if kept.last().is_none_or(|last| last.end <= range.start) {
                kept.push(range);
            }
        }
        kept
    }
}

/// The non-empty pieces of `chars[within]` between characters for which `split` holds.
fn tokens<'a>(
    chars: &'a [char],
    within: Range<usize>,
    split: impl Fn(char) -> bool + 'a,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let mut at = within.start;
    std::iter::from_fn(move || {
        while at < within.end && split(chars[at]) {
            at += 1;
        }
        let start = at;
        while at < within.end && !split(chars[at]) {
            at += 1;
        }
        (start < at).then_some(start..at)
    })
}

/// `range` without sentence punctuation at its end (`evil.com.`, `1.2.3.4:`).
fn trimmed(chars: &[char], mut range: Range<usize>) -> Range<usize> {
    while range.end > range.start && matches!(chars[range.end - 1], '.' | ':' | '!' | '?') {
        range.end -= 1;
    }
    range
}

/// All IOC lists of `paths` (`~/` is the home folder `home`), with a notice for each file
/// that could not be read or was not read whole.
pub fn load(paths: &[String], home: Option<&Path>) -> (IocSet, Vec<String>) {
    let mut entries = Vec::new();
    let mut notices = Vec::new();
    for raw in paths.iter().take(MAX_FILES) {
        let Some(path) = crate::profiles::expand_home(raw.trim(), home) else {
            notices.push(fill(
                tr("IOC list “{path}”: not an absolute path."),
                &[("path", raw)],
            ));
            continue;
        };
        let shown = path.display().to_string();
        let text = match read_bounded(&path) {
            Ok(text) => text,
            Err(problem) => {
                notices.push(fill(
                    tr("IOC list “{path}” was not read: {problem}"),
                    &[("path", &shown), ("problem", &problem)],
                ));
                continue;
            }
        };
        let csv = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"));
        let parsed = parse(&text, csv, MAX_ENTRIES - entries.len());
        if parsed.skipped > 0 {
            notices.push(fill(
                &count_text(
                    parsed.skipped,
                    "IOC list “{path}”: 1 line skipped (too long or no usable entry).",
                    "IOC list “{path}”: {count} lines skipped (too long or no usable entry).",
                ),
                &[("path", &shown)],
            ));
        }
        entries.extend(parsed.entries);
        if parsed.cut {
            notices.push(fill(
                tr("IOC lists hold more than {count} entries; the rest is ignored."),
                &[("count", &MAX_ENTRIES.to_string())],
            ));
            break;
        }
    }
    if paths.len() > MAX_FILES {
        notices.push(fill(
            tr("More than {count} IOC lists; the rest is ignored."),
            &[("count", &MAX_FILES.to_string())],
        ));
    }
    (IocSet::new(entries), notices)
}

/// The text of a regular file of at most [`MAX_FILE_BYTES`] (invalid UTF-8 replaced), or why
/// not. A FIFO is refused without waiting for a writer (`config::read_capped_to`).
fn read_bounded(path: &Path) -> Result<String, String> {
    let bytes = crate::config::read_capped_to(path, MAX_FILE_BYTES)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(tr("larger than 4 MiB").to_owned());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(entries: &[&str]) -> IocSet {
        IocSet::new(entries.iter().filter_map(|e| normalize(e)))
    }

    fn hits(set: &IocSet, text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let detected = super::super::detect::find(&chars);
        set.find(&chars, &detected)
            .into_iter()
            .map(|range| chars[range].iter().collect())
            .collect()
    }

    #[test]
    fn text_lists_take_the_first_word_and_skip_comments() {
        let text = "# feed\nEvil.COM  c2 server\n\n  10.6.6.6\n# 1.1.1.1\nevil[.]net\nhxxps://bad.example/x\nab\n";
        let parsed = parse(text, false, 100);
        assert_eq!(
            parsed.entries,
            ["evil.com", "10.6.6.6", "evil.net", "https://bad.example/x"]
        );
        assert_eq!(parsed.skipped, 1, "too short");
        assert!(!parsed.cut);
    }

    #[test]
    fn csv_lists_take_the_named_or_the_first_column() {
        let named = "type,Indicator,note\ndomain,evil.com,\"a, b\"\nip,\"10.6.6.6\",x\n# c\n";
        assert_eq!(parse(named, true, 100).entries, ["evil.com", "10.6.6.6"]);
        let plain = "evil.com,domain\n\"bad name\",x\n10.6.6.6\n";
        let parsed = parse(plain, true, 100);
        assert_eq!(parsed.entries, ["evil.com", "10.6.6.6"]);
        assert_eq!(parsed.skipped, 1, "white space inside");
        assert_eq!(csv_fields("a,\"b \"\"c\"\"\",d"), ["a", "b \"c\"", "d"]);
    }

    #[test]
    fn the_bounds_hold() {
        let long = format!("{}\nok.example\n", "a".repeat(MAX_LINE_CHARS + 1));
        let parsed = parse(&long, false, 100);
        assert_eq!(parsed.entries, ["ok.example"]);
        assert_eq!(parsed.skipped, 1);
        let many: String = (0..50).map(|n| format!("host{n}.example\n")).collect();
        let parsed = parse(&many, false, 10);
        assert_eq!(parsed.entries.len(), 10);
        assert!(parsed.cut);
        for bad in [
            "a b",
            "x\u{1b}[31m",
            "evil\u{202e}com",
            "",
            "ab",
            "[.]",
            "\"a\" \"b\"",
        ] {
            assert_eq!(normalize(bad), None, "{bad:?}");
        }
        assert_eq!(
            normalize(&"a".repeat(MAX_LINE_CHARS)).map(|e| e.len()),
            Some(512)
        );
    }

    #[test]
    fn files_are_read_within_their_limits() {
        let dir = crate::test_dir::TempDir::new();
        let txt = dir.0.join("list.txt");
        std::fs::write(&txt, "evil.com\n10.6.6.6\n").unwrap();
        let csv = dir.0.join("feed.CSV");
        std::fs::write(&csv, "value\nbad.example\n").unwrap();
        let big = dir.0.join("big.txt");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(MAX_FILE_BYTES + 1).unwrap();
        let paths: Vec<String> = [&txt, &csv, &big, &dir.0]
            .iter()
            .map(|p| p.display().to_string())
            .chain(["relative.txt".to_owned()])
            .collect();
        let (set, notices) = load(&paths, None);
        assert_eq!(set.len(), 3);
        assert_eq!(notices.len(), 3, "{notices:?}");
        assert!(notices[0].contains("larger than 4 MiB"));
        assert!(notices[1].contains("not a regular file"));
        assert!(notices[2].contains("not an absolute path"));
        let home = dir.0.clone();
        let (set, notices) = load(&["~/list.txt".to_owned()], Some(&home));
        assert_eq!((set.len(), notices.len()), (2, 0));
    }

    #[test]
    fn a_fifo_is_refused_without_waiting_for_a_writer() {
        let dir = crate::test_dir::TempDir::new();
        let fifo = dir.0.join("feed.txt");
        crate::config::make_fifo(&fifo);
        let (done, waited) = std::sync::mpsc::channel();
        let paths = vec![fifo.display().to_string()];
        std::thread::spawn(move || {
            let _ = done.send(load(&paths, None));
        });
        let (set, notices) = waited
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the read does not wait for a writer");
        assert!(set.is_empty());
        assert!(notices[0].contains("not a regular file"), "{notices:?}");
    }

    #[test]
    fn entries_match_whole_tokens_without_case() {
        let set = set(&[
            "evil.com",
            "10.6.6.6",
            "d41d8cd98f00b204e9800998ecf8427e",
            "http://bad.example/x",
            "::1",
        ]);
        assert_eq!(
            hits(&set, "GET https://EVIL.com/a from 10.6.6.6:443 (evil.com)."),
            ["EVIL.com", "10.6.6.6", "evil.com"]
        );
        assert_eq!(
            hits(&set, "md5=D41D8CD98F00B204E9800998ECF8427E"),
            ["D41D8CD98F00B204E9800998ECF8427E"]
        );
        assert_eq!(
            hits(&set, "see http://bad.example/x now"),
            ["http://bad.example/x"]
        );
        assert_eq!(hits(&set, "root@evil.com: ::1"), ["evil.com", "::1"]);
        assert!(hits(&set, "notevil.com evil.company 110.6.6.6 10.6.6.66").is_empty());
        assert!(IocSet::default().find(&['a'; 4], &[]).is_empty());
    }
}
