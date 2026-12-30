// SPDX-License-Identifier: GPL-3.0-or-later
//! The rule log on disk: one line per thing a rule did or was kept from doing (time, rule, pane,
//! host, action, result), never any output, command, placeholder value or pattern.
//!
//! `$XDG_STATE_HOME/patina/rules.log` (and `.1`), 256 KiB each, mode 600, never through a
//! symbolic link (see `logging::Rotator`). The newest [`KEEP`] entries are also kept in memory for
//! the Rules page, and read back after a start, so "last triggered" survives a restart. Without
//! a state folder (tests, no home) the log lives in memory only.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use crate::cleantext::is_hidden;
use crate::i18n::tr;
use crate::logging::Rotator;
use crate::rules::runtime::{Fired, Outcome};
use crate::rules::{ActionKind, MAX_NAME_CHARS};

pub const FILE_NAME: &str = "rules.log";
const MAX_FILES: usize = 2;
const MAX_FILE_BYTES: u64 = 256 << 10;
/// Entries kept in memory.
pub const KEEP: usize = 500;
/// Longest pane label written, in characters.
const MAX_PANE_CHARS: usize = 60;

const OUTCOMES: [Outcome; 13] = [
    Outcome::Shown,
    Outcome::Inserted,
    Outcome::Asked,
    Outcome::Ran,
    Outcome::RanAutomatically,
    Outcome::Declined,
    Outcome::Sent,
    Outcome::Cooldown,
    Outcome::RateLimited,
    Outcome::Busy,
    Outcome::Gone,
    Outcome::Refused,
    Outcome::OverBudget,
];

/// The result as written in the file.
pub fn outcome_id(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Shown => "shown",
        Outcome::Inserted => "inserted",
        Outcome::Asked => "asked",
        Outcome::Ran => "ran",
        Outcome::RanAutomatically => "ran-automatically",
        Outcome::Declined => "declined",
        Outcome::Sent => "sent",
        Outcome::Cooldown => "cooldown",
        Outcome::RateLimited => "rate-limited",
        Outcome::Busy => "busy",
        Outcome::Gone => "gone",
        Outcome::Refused => "refused",
        Outcome::OverBudget => "over-budget",
    }
}

fn outcome_from_id(id: &str) -> Option<Outcome> {
    OUTCOMES
        .into_iter()
        .find(|outcome| outcome_id(*outcome) == id)
}

/// The result for people (translated).
pub fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Shown => tr("shown"),
        Outcome::Inserted => tr("put into the command line"),
        Outcome::Asked => tr("asked"),
        Outcome::Ran => tr("ran after approval"),
        Outcome::RanAutomatically => tr("ran without asking"),
        Outcome::Declined => tr("declined"),
        Outcome::Sent => tr("sent"),
        Outcome::Cooldown => tr("cooldown"),
        Outcome::RateLimited => tr("too often"),
        Outcome::Busy => tr("pane busy"),
        Outcome::Gone => tr("gone"),
        Outcome::Refused => tr("refused"),
        Outcome::OverBudget => tr("time was up"),
    }
}

/// Whether a line counts as the rule acting (for "last triggered"), as the statistics count.
pub fn counts(outcome: Outcome) -> bool {
    !matches!(
        outcome,
        Outcome::Cooldown
            | Outcome::RateLimited
            | Outcome::OverBudget
            | Outcome::Ran
            | Outcome::Declined
    )
}

/// A text field of a line: control, tab, bidi and invisible characters become `?`, at most `max`
/// characters; empty becomes `-`.
fn field(text: &str, max: usize) -> String {
    let out: String = text
        .chars()
        .map(|c| if is_hidden(c) || c == '\t' { '?' } else { c })
        .take(max)
        .collect();
    if out.is_empty() {
        "-".to_owned()
    } else {
        out
    }
}

/// One line of the file (with its line break):
/// `<iso time>\t<rule>\t<pane or ->\t<host or ->\t<action>\t<result>`. The host is written only if
/// it is a valid host name.
pub fn format_line(entry: &Fired) -> String {
    let host = entry
        .host
        .as_deref()
        .filter(|host| crate::hosts::launch::validate_host(host))
        .unwrap_or("-");
    let pane = entry
        .pane
        .as_deref()
        .map_or_else(|| "-".to_owned(), |pane| field(pane, MAX_PANE_CHARS));
    let mut line = crate::logging::iso_time(entry.at);
    for part in [
        field(&entry.rule, MAX_NAME_CHARS).as_str(),
        &pane,
        host,
        entry.action.id(),
        outcome_id(entry.outcome),
    ] {
        line += "\t";
        line += part;
    }
    line += "\n";
    line
}

/// Reads a line written by [`format_line`]; anything else is `None`.
pub fn parse_line(line: &str) -> Option<Fired> {
    let fields: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
    let [time, rule, pane, host, action, outcome] = fields.as_slice() else {
        return None;
    };
    let at = parse_iso(time)?;
    if rule.is_empty() || rule.chars().any(is_hidden) {
        return None;
    }
    let optional = |text: &str| (text != "-").then(|| text.to_owned());
    let host = optional(host);
    if host
        .as_deref()
        .is_some_and(|host| !crate::hosts::launch::validate_host(host))
    {
        return None;
    }
    if pane.chars().any(is_hidden) {
        return None;
    }
    Some(Fired {
        at,
        rule: (*rule).to_owned(),
        pane: optional(pane),
        host,
        action: ActionKind::from_id(action)?,
        outcome: outcome_from_id(outcome)?,
    })
}

/// `2026-12-25 08:37:42 · Disk full · web-1 · web-1 · Notice · shown` (UTC), for the page.
pub fn line_text(entry: &Fired) -> String {
    let (y, mo, d, h, mi, s) = crate::clock::civil(entry.at);
    let mut text = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}");
    let parts = [
        crate::cleantext::one_line_max(&entry.rule, MAX_NAME_CHARS),
        entry
            .pane
            .as_deref()
            .map_or_else(|| "-".to_owned(), |pane| field(pane, MAX_PANE_CHARS)),
        entry.host.clone().unwrap_or_else(|| "-".to_owned()),
        entry.action.label().to_owned(),
        outcome_label(entry.outcome).to_owned(),
    ];
    for part in parts {
        text += " · ";
        text += &part;
    }
    text
}

/// The log: the file (if there is a state folder) and the newest entries in memory.
#[derive(Default)]
pub struct RuleLog {
    file: Option<Rotator>,
    entries: VecDeque<Fired>,
}

impl std::fmt::Debug for RuleLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuleLog")
            .field("file", &self.file.is_some())
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl RuleLog {
    /// Opens the log in `state_dir` and reads back its newest entries; without a folder the log
    /// lives in memory only.
    pub fn open(state_dir: Option<&Path>) -> Self {
        let file = state_dir
            .and_then(|dir| Rotator::open_named(dir, FILE_NAME, MAX_FILES, MAX_FILE_BYTES).ok());
        let mut entries = VecDeque::new();
        if let Some(file) = &file {
            for line in file.read_recent(MAX_FILE_BYTES) {
                if let Some(entry) = parse_line(&line) {
                    if entries.len() == KEEP {
                        entries.pop_front();
                    }
                    entries.push_back(entry);
                }
            }
        }
        Self { file, entries }
    }

    pub fn push(&mut self, entry: &Fired) {
        if let Some(file) = &mut self.file {
            if let Err(err) = file.write_line(&format_line(entry)) {
                log::warn!("the rule log could not be written: {:?}", err.kind());
            }
        }
        if self.entries.len() == KEEP {
            self.entries.pop_front();
        }
        self.entries.push_back(entry.clone());
    }

    /// Oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Fired> {
        self.entries.iter()
    }

    /// Removes the entries and both files.
    pub fn clear(&mut self) {
        self.entries.clear();
        if let Some(file) = &mut self.file {
            if let Err(err) = file.clear() {
                log::warn!("the rule log could not be cleared: {:?}", err.kind());
            }
        }
    }

    /// When each rule last acted (Unix seconds), by name.
    pub fn last_fired(&self) -> HashMap<String, u64> {
        let mut last = HashMap::new();
        for entry in self.entries.iter().filter(|entry| counts(entry.outcome)) {
            last.insert(entry.rule.clone(), entry.at);
        }
        last
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` (as `logging::iso_time` writes it) back to Unix seconds.
fn parse_iso(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u64> {
        let part = text.get(range)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if year < 1970
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    crate::clock::unix_from_civil(year, month, day, hour, minute, second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn entry(rule: &str, outcome: Outcome) -> Fired {
        Fired {
            at: 1_766_651_862,
            rule: rule.to_owned(),
            pane: Some("web-1".to_owned()),
            host: Some("web-1.example.org".to_owned()),
            action: ActionKind::Suggest,
            outcome,
        }
    }

    #[test]
    fn lines_read_back_and_hold_no_content() {
        for outcome in OUTCOMES {
            for action in ActionKind::ALL {
                let e = Fired {
                    action: *action,
                    ..entry("Disk full", outcome)
                };
                let line = format_line(&e);
                assert_eq!(parse_line(&line), Some(e), "{line}");
                assert_eq!(line.matches('\t').count(), 5);
                assert!(!outcome_label(outcome).is_empty());
            }
        }
        assert_eq!(
            format_line(&entry("Disk full", Outcome::Inserted)),
            "2025-12-25T08:37:42Z\tDisk full\tweb-1\tweb-1.example.org\tsuggest\tinserted\n"
        );
        let none = Fired {
            pane: None,
            host: None,
            ..entry("x", Outcome::Shown)
        };
        assert_eq!(parse_line(&format_line(&none)), Some(none));
        for bad in [
            "",
            "2025-12-25T08:37:42Z\tx\t-\t-\tsuggest",
            "2025-12-25T08:37:42Z\tx\t-\t-\tsuggest\tinserted\textra",
            "2025-12-25T08:37:42Z\tx\t-\t-\tdance\tinserted",
            "2025-12-25T08:37:42Z\tx\t-\t-\tsuggest\tdone",
            "2025-12-25T08:37:42Z\tx\t-\tbad host\tsuggest\tinserted",
            "2025-12-25T08:37:42Z\t\t-\t-\tsuggest\tinserted",
            "yesterday\tx\t-\t-\tsuggest\tinserted",
        ] {
            assert_eq!(parse_line(bad), None, "{bad}");
        }
    }

    #[test]
    fn names_are_cleaned_and_odd_hosts_are_left_out() {
        let odd = Fired {
            rule: "a\tb\nc\u{202E}d".to_owned(),
            pane: Some("x\ty".to_owned()),
            host: Some("evil host; rm".to_owned()),
            ..entry("x", Outcome::Shown)
        };
        let line = format_line(&odd);
        assert_eq!(line.matches('\t').count(), 5);
        assert_eq!(line.matches('\n').count(), 1);
        let back = parse_line(&line).unwrap();
        assert_eq!(back.rule, "a?b?c?d");
        assert_eq!(back.pane.as_deref(), Some("x?y"));
        assert_eq!(back.host, None);
        let long = Fired {
            rule: "n".repeat(200),
            ..entry("x", Outcome::Shown)
        };
        assert_eq!(
            parse_line(&format_line(&long))
                .unwrap()
                .rule
                .chars()
                .count(),
            MAX_NAME_CHARS
        );
        assert!(line_text(&entry("Disk full", Outcome::Inserted))
            .starts_with("2025-12-25 08:37:42 · Disk full · web-1 · web-1.example.org · "));
    }

    #[test]
    fn the_log_survives_a_restart_rotates_and_can_be_cleared() {
        let dir = TempDir::new();
        let mut log = RuleLog::open(Some(dir.path()));
        log.push(&entry("one", Outcome::Shown));
        log.push(&entry("two", Outcome::Cooldown));
        drop(log);
        let mut log = RuleLog::open(Some(dir.path()));
        let rules: Vec<_> = log.entries().map(|e| e.rule.clone()).collect();
        assert_eq!(rules, ["one", "two"]);
        let mode = |name: &str| {
            std::fs::metadata(dir.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode(FILE_NAME), 0o600);
        // "two" only hit its cooldown: it did not act.
        let last = log.last_fired();
        assert_eq!(last.get("one"), Some(&1_766_651_862));
        assert_eq!(last.get("two"), None);
        // 256 KiB per file, two files at most.
        for _ in 0..4000 {
            log.push(&entry("filler", Outcome::Shown));
        }
        assert_eq!(mode("rules.log.1"), 0o600);
        assert!(!dir.join("rules.log.2").exists());
        assert!(std::fs::metadata(dir.join(FILE_NAME)).unwrap().len() <= MAX_FILE_BYTES);
        assert_eq!(log.entries().count(), KEEP);
        log.clear();
        assert_eq!(log.entries().count(), 0);
        assert!(!dir.join("rules.log.1").exists());
        drop(log);
        assert_eq!(RuleLog::open(Some(dir.path())).entries().count(), 0);
    }

    #[test]
    fn empty_fields_hidden_characters_and_a_long_file_read_back_safely() {
        // An empty pane name is written as "-" and reads back as no pane.
        let blank = Fired {
            pane: Some(String::new()),
            host: None,
            ..entry("x", Outcome::Shown)
        };
        let line = format_line(&blank);
        assert!(line.contains("\tx\t-\t-\t"), "{line}");
        assert_eq!(parse_line(&line).unwrap().pane, None);
        // A line someone wrote by hand with hidden characters in the pane is not shown.
        let forged = format_line(&entry("x", Outcome::Shown)).replace("web-1\t", "we\u{202E}b\t");
        assert_eq!(parse_line(&forged), None);
        assert_eq!(parse_line("not a line"), None);
        // More lines in the file than are kept: the newest KEEP come back.
        let dir = TempDir::new();
        let text: String = (0..KEEP + 20)
            .map(|n| format_line(&entry(&format!("r{n}"), Outcome::Shown)))
            .collect();
        std::fs::write(dir.join(FILE_NAME), text).unwrap();
        let log = RuleLog::open(Some(dir.path()));
        assert_eq!(log.entries().count(), KEEP);
        assert_eq!(log.entries().next().unwrap().rule, "r20");
        assert_eq!(
            format!("{log:?}"),
            format!("RuleLog {{ file: true, entries: {KEEP} }}")
        );
        // Without a state folder it lives in memory only.
        let mut memory = RuleLog::open(None);
        memory.push(&entry("one", Outcome::Shown));
        assert_eq!(memory.entries().count(), 1);
        memory.clear();
        assert_eq!(memory.entries().count(), 0);
        assert_eq!(format!("{memory:?}"), "RuleLog { file: false, entries: 0 }");
    }

    #[test]
    fn a_link_in_place_of_the_log_is_not_followed() {
        let dir = TempDir::new();
        let target = dir.join("elsewhere");
        std::fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(FILE_NAME)).unwrap();
        let mut log = RuleLog::open(Some(dir.path()));
        log.push(&entry("one", Outcome::Shown));
        assert_eq!(log.entries().count(), 1, "kept in memory");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "");
    }
}
