// SPDX-License-Identifier: GPL-3.0-or-later
//! Saved broadcast selections: a name with host names and patterns (never pane ids), applied
//! to the panes that are open at that time. Applying one never opens a connection: hosts
//! without an open pane are only counted.
//!
//! File: `$XDG_CONFIG_HOME/patina/broadcast-selections.json` (default
//! `~/.config/patina/broadcast-selections.json`), mode 600 in a folder of mode 700, written
//! atomically, read with a size limit:
//!
//! ```json
//! {"version": 1, "selections": [
//!   {"name": "DNS live", "hosts": ["dns-live-01", "dns-live-02"], "patterns": ["dns-*"]}
//! ]}
//! ```
//!
//! At most 100 selections; a name on one line (cut to 100 characters), unique ignoring case;
//! at most 1000
//! valid host names (lowercase, without `user@` and a trailing dot) and 32 patterns (see
//! `broadcast_filter`); at least one host or pattern. An entry that breaks a rule is left out
//! and counted (the notice names no hosts). A file that cannot be read is never overwritten:
//! saving reports it instead. A file with entries that were left out is copied to
//! `broadcast-selections.json.bak` before a save rewrites it (as the config file is, see
//! `config::save_protected`), and a file changed on disk since it was last read is read
//! again instead of being overwritten.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::fill;
use crate::modules::broadcast::filter::{self as broadcast_filter, Facts};
use crate::session::PaneId;

/// The file's name in the config folder.
pub const FILE_NAME: &str = "broadcast-selections.json";
const VERSION: u32 = 1;
/// Most selections kept.
pub const MAX_SELECTIONS: usize = 100;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// Most host names of one selection.
pub const MAX_HOSTS: usize = 1000;
/// Largest file that is read, and written: a list that would not fit is not saved (the
/// limits above allow far more, and a file too large to read would lose every selection).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
// The message that refuses a larger file names the size.
const _: () = assert!(MAX_FILE_BYTES == 1024 * 1024);

/// One saved selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub name: String,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub patterns: Vec<String>,
}

#[derive(Deserialize)]
struct FileIn {
    version: u32,
    #[serde(default)]
    selections: Vec<serde_json::Value>,
}

#[derive(Serialize)]
struct FileOut<'a> {
    version: u32,
    selections: &'a [Selection],
}

/// A host name as selections keep it: without `user@`, IPv6 brackets and a trailing dot,
/// lowercase; `None` if it is no valid host name.
pub fn clean_host(raw: &str) -> Option<String> {
    // The same form the open panes' hosts are compared in (`snippet_scope::Target`); a cleaned
    // host stays the same when it is cleaned again (the file reads back the same).
    let host = crate::hosts::comparable_host(raw);
    crate::hosts::validate_host(&host).then_some(host)
}

impl Selection {
    /// The selection as it is kept, if it keeps every rule (see the module comment): the
    /// name on one line, hosts cleaned, patterns in lowercase, each once.
    pub fn normalised(&self) -> Option<Selection> {
        let name = crate::cleantext::name(&self.name, MAX_NAME_CHARS)?;
        if self.hosts.len() > MAX_HOSTS || self.patterns.len() > broadcast_filter::MAX_PATTERNS {
            return None;
        }
        let mut hosts: Vec<String> = Vec::new();
        for host in &self.hosts {
            let host = clean_host(host)?;
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        let mut patterns: Vec<String> = Vec::new();
        for pattern in &self.patterns {
            // Checked as kept: lowercase can be longer (`İ` becomes two characters).
            let pattern = pattern.trim().to_lowercase();
            if !crate::snippet_scope::pattern_ok(&pattern) || pattern.contains([',', ' ']) {
                return None;
            }
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
        if hosts.is_empty() && patterns.is_empty() {
            return None;
        }
        Some(Selection {
            name,
            hosts,
            patterns,
        })
    }

    /// "3 hosts · 1 pattern", for the settings and the palette.
    pub fn summary(&self) -> String {
        format!(
            "{} · {}",
            crate::modules::mtn("broadcast", "count-hosts", self.hosts.len()),
            crate::modules::mtn("broadcast", "count-patterns", self.patterns.len())
        )
    }
}

/// Whether two names are the same, ignoring case.
pub fn same_name(a: &str, b: &str) -> bool {
    crate::cleantext::same_name(a.trim(), b.trim())
}

/// The selections of a file's text, and how many entries were left out. Text that is no
/// such file (bad JSON, another version) is an error.
pub fn parse(text: &str) -> Result<(Vec<Selection>, usize), String> {
    let file: FileIn = serde_json::from_str(text).map_err(|err| err.to_string())?;
    if file.version != VERSION {
        return Err(crate::modules::mta(
            "broadcast",
            "unknown-version-version",
            &[("version", &file.version.to_string())],
        ));
    }
    let mut kept: Vec<Selection> = Vec::new();
    let mut dropped = 0;
    for value in file.selections {
        let usable = serde_json::from_value::<Selection>(value)
            .ok()
            .and_then(|selection| selection.normalised())
            .filter(|selection| {
                !kept
                    .iter()
                    .any(|known| same_name(&known.name, &selection.name))
            })
            .filter(|_| kept.len() < MAX_SELECTIONS);
        match usable {
            Some(selection) => kept.push(selection),
            None => dropped += 1,
        }
    }
    Ok((kept, dropped))
}

/// The file's text for `selections` (at most [`MAX_SELECTIONS`]).
pub fn serialize(selections: &[Selection]) -> String {
    let file = FileOut {
        version: VERSION,
        selections: &selections[..selections.len().min(MAX_SELECTIONS)],
    };
    // Plain strings and lists only: this cannot fail.
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// A selection from what was typed: the name, the hosts (separated by commas or white
/// space) and the patterns (the same). The error is a text for the user.
pub fn from_texts(name: &str, hosts: &str, patterns: &str) -> Result<Selection, String> {
    let Some(name) = crate::cleantext::name(name, MAX_NAME_CHARS) else {
        return Err(crate::modules::mt("broadcast", "a-selection-needs-a-name").to_owned());
    };
    let mut cleaned: Vec<String> = Vec::new();
    for item in broadcast_filter::split_items(hosts) {
        let Some(host) = clean_host(item) else {
            return Err(crate::modules::mta(
                "broadcast",
                "invalid-host-name-host",
                &[("host", &crate::hosts::printable(item))],
            ));
        };
        if !cleaned.contains(&host) {
            cleaned.push(host);
        }
    }
    if cleaned.len() > MAX_HOSTS {
        return Err(crate::modules::mta(
            "broadcast",
            "a-selection-can-hold-at-most-count-hosts",
            &[("count", &MAX_HOSTS.to_string())],
        ));
    }
    let (patterns, rejected) = broadcast_filter::parse_patterns(patterns);
    if rejected > 0 {
        return Err(
            crate::modules::mt("broadcast", "check-the-patterns-at-most-32-without").to_owned(),
        );
    }
    if cleaned.is_empty() && patterns.is_empty() {
        return Err(crate::modules::mt("broadcast", "add-a-host-or-a-pattern").to_owned());
    }
    Ok(Selection {
        name,
        hosts: cleaned,
        patterns,
    })
}

/// What a selection finds among the open panes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// The panes it takes in, in the order given.
    pub panes: Vec<PaneId>,
    /// Saved hosts that no open pane has.
    pub missing: usize,
}

/// The panes of `panes` that `selection` takes in: one of their hosts is a saved host, or a
/// saved pattern matches them (`broadcast_filter::matches`).
pub fn resolve(selection: &Selection, panes: &[(PaneId, Facts)]) -> Resolved {
    let host_of = |facts: &Facts, host: &str| facts.hosts.iter().any(|known| known == host);
    let chosen = panes
        .iter()
        .filter(|(_, facts)| {
            selection.hosts.iter().any(|host| host_of(facts, host))
                || selection
                    .patterns
                    .iter()
                    .any(|pattern| broadcast_filter::matches(pattern, facts))
        })
        .map(|(pane, _)| *pane)
        .collect();
    let missing = selection
        .hosts
        .iter()
        .filter(|host| !panes.iter().any(|(_, facts)| host_of(facts, host)))
        .count();
    Resolved {
        panes: chosen,
        missing,
    }
}

/// The real file, next to the config file. Tests never touch the user's files: `None`.
pub fn default_path() -> Option<PathBuf> {
    crate::hosts::files::config_file(FILE_NAME)
}

/// The selections the app knows, and the file they come from (`None`: kept in memory only).
#[derive(Debug, Default)]
pub struct Store {
    pub path: Option<PathBuf>,
    stamp: Option<crate::config::Stamp>,
    pub list: Vec<Selection>,
    /// The backups this process wrote (see `config::save_protected`).
    backups: crate::config::Backups,
    /// What the user should know about the last change (a backup, the file read again).
    notices: Vec<String>,
}

/// Reads the file: the selections, or a notice why it could not be read (a missing file is
/// an empty list). A second notice counts the entries that were left out.
fn read(path: &Path) -> (Option<Vec<Selection>>, Vec<String>) {
    let text = match crate::config::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return (Some(Vec::new()), Vec::new()),
        Err(err) => return (None, vec![unreadable(&err.to_string())]),
    };
    match parse(&text) {
        Ok((list, 0)) => (Some(list), Vec::new()),
        Ok((list, dropped)) => (
            Some(list),
            vec![format!(
                "{} {}",
                fill(
                    if dropped == 1 {
                        crate::modules::mt(
                            "broadcast",
                            "t-1-saved-broadcast-selection-could-not-be",
                        )
                    } else {
                        crate::modules::mtt(
                            "broadcast",
                            "count-saved-broadcast-selections-could-not",
                        )
                    },
                    &[("count", &dropped.to_string())],
                ),
                crate::modules::mta(
                    "broadcast",
                    "before-the-selections-are-saved-again-the",
                    &[(
                        "path",
                        &crate::config::backup_path(path).display().to_string()
                    )],
                )
            )],
        ),
        Err(reason) => (None, vec![unreadable(&reason)]),
    }
}

fn unreadable(reason: &str) -> String {
    crate::modules::mta(
        "broadcast",
        "could-not-read-the-broadcast-selections",
        &[("reason", reason)],
    )
}

fn unsaved(reason: &str) -> String {
    crate::modules::mta(
        "broadcast",
        "could-not-save-the-broadcast-selections",
        &[("reason", reason)],
    )
}

/// The selections of the file at `path` (a missing file: none), for an export or an import;
/// the error is a text for the user.
pub fn load_file(path: &Path) -> Result<Vec<Selection>, String> {
    match read(path) {
        (Some(list), _) => Ok(list),
        (None, notices) => Err(notices.concat()),
    }
}

/// Writes `selections` (at most [`MAX_SELECTIONS`]) to the file at `path`. A file that is there
/// but cannot be read is not overwritten, and neither is one the next start could not read
/// back. The error is a text for the user.
pub fn write_file(path: &Path, selections: &[Selection]) -> Result<(), String> {
    let text = writable_text(path, selections)?;
    crate::config::write_atomic(path, |file| {
        std::io::Write::write_all(file, text.as_bytes())
    })
    .map_err(|err| unsaved(&err.to_string()))
}

/// Like [`write_file`], but a file with entries that were left out (which the rewrite drops)
/// is copied to its backup first (`config::save_protected`): the path of the backup if one
/// was made.
fn write_protected(
    path: &Path,
    selections: &[Selection],
    backups: &mut crate::config::Backups,
) -> Result<Option<PathBuf>, String> {
    use crate::config::{SaveError, Saved};

    let text = writable_text(path, selections)?;
    let loses = |old: &str| !matches!(parse(old), Ok((_, 0)));
    let kind = crate::formats::Kind::BroadcastSelections;
    match crate::config::save_protected(path, kind, backups, MAX_FILE_BYTES, loses, |file| {
        std::io::Write::write_all(file, text.as_bytes())
    }) {
        Ok(Saved::Written) => Ok(None),
        // A migration (none yet: the file is still format 1) keeps the old file the same way.
        Ok(Saved::BackedUp(backup) | Saved::Migrated(backup)) => Ok(Some(backup)),
        Err(SaveError::Io(err)) => Err(unsaved(&err.to_string())),
        Err(SaveError::MigrationBackupsFull) => Err(unsaved(crate::formats::backups_full_reason())),
        Err(SaveError::BackupInUse(backup)) => Err(unsaved(&crate::modules::mta(
            "broadcast",
            "the-file-has-entries-patina-could-not-read",
            &[("path", &backup.display().to_string())],
        ))),
    }
}

/// The text a save writes to `path`: refused when the file there cannot be read, or when the
/// text would be too large to read back.
fn writable_text(path: &Path, selections: &[Selection]) -> Result<String, String> {
    match crate::config::read_bounded(path, MAX_FILE_BYTES) {
        Ok(None) => {}
        Ok(Some(text)) => {
            if let Err(reason) = parse(&text) {
                return Err(unsaved(&crate::modules::mta(
                    "broadcast",
                    "the-file-cannot-be-read-reason-correct-or",
                    &[("reason", &reason)],
                )));
            }
        }
        Err(err) => return Err(unsaved(&err.to_string())),
    }
    let text = serialize(selections);
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(unsaved(crate::modules::mt(
            "broadcast",
            "the-selections-would-make-the-file-larger",
        )));
    }
    Ok(text)
}

impl Store {
    /// The store of the file at `path` (`None`: memory only), and notices about the file.
    pub fn open(path: Option<PathBuf>) -> (Self, Vec<String>) {
        let mut store = Self {
            path,
            ..Self::default()
        };
        let notices = store.read_file();
        (store, notices)
    }

    fn read_file(&mut self) -> Vec<String> {
        let Some(path) = self.path.clone() else {
            return Vec::new();
        };
        self.stamp = crate::config::stamp_of(&path);
        let (list, notices) = read(&path);
        // An unreadable file leaves the selections as they were.
        if let Some(list) = list {
            self.list = list;
        }
        notices
    }

    /// Reads the file again if it changed since the last read or write: `None` if it did not,
    /// else the notices about it.
    pub fn reload(&mut self) -> Option<Vec<String>> {
        let path = self.path.as_deref()?;
        if crate::config::stamp_of(path) == self.stamp {
            return None;
        }
        Some(self.read_file())
    }

    /// The selection named `name` (ignoring case).
    pub fn find(&self, name: &str) -> Option<&Selection> {
        self.list
            .iter()
            .find(|selection| same_name(&selection.name, name))
    }

    /// Replaces all selections and writes the file. A file that is there but cannot be read
    /// is not overwritten; one that changed on disk since it was read is read again instead
    /// (the change is to be repeated); one with entries that were left out is backed up first.
    /// The error is a text for the user; [`Store::take_notices`] has what else to say.
    pub fn put(&mut self, list: Vec<Selection>) -> Result<(), String> {
        let list: Vec<Selection> = list.into_iter().take(MAX_SELECTIONS).collect();
        if let Some(path) = self.path.clone() {
            // As for the snippets: a hand edit the poll has not seen yet is read, not overwritten.
            if crate::config::stamp_of(&path) != self.stamp {
                let notices = self.read_file();
                self.notices.extend(notices);
                return Err(unsaved(crate::modules::mt(
                    "broadcast",
                    "the-file-was-changed-on-disk-and-has-been",
                )));
            }
            if let Some(backup) = write_protected(&path, &list, &mut self.backups)? {
                self.notices.push(crate::modules::mta(
                    "broadcast",
                    "the-broadcast-selections-file-had-entries",
                    &[("path", &backup.display().to_string())],
                ));
            }
            self.stamp = crate::config::stamp_of(&path);
        }
        self.list = list;
        Ok(())
    }

    /// The notices of the last changes (see [`Store::put`]), once.
    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    /// Adds `selection`, or replaces the one of the same name (ignoring case) in its place.
    pub fn upsert(&mut self, selection: Selection) -> Result<(), String> {
        let mut list = self.list.clone();
        match list
            .iter_mut()
            .find(|known| same_name(&known.name, &selection.name))
        {
            Some(known) => *known = selection,
            None => {
                if list.len() >= MAX_SELECTIONS {
                    return Err(unsaved(&crate::modules::mta(
                        "broadcast",
                        "at-most-count-selections",
                        &[("count", &MAX_SELECTIONS.to_string())],
                    )));
                }
                list.push(selection);
            }
        }
        self.put(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn selection(name: &str, hosts: &[&str], patterns: &[&str]) -> Selection {
        Selection {
            name: name.into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            patterns: patterns
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
        }
    }

    fn facts(name: &str, hosts: &[&str]) -> Facts {
        Facts {
            name: name.into(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            live: false,
            labels: Vec::new(),
        }
    }

    #[test]
    fn the_file_round_trips_and_keeps_the_rules() {
        let list = vec![
            selection("DNS live", &["dns-live-01", "dns-live-02"], &["dns-*"]),
            selection("Web", &[], &["web*"]),
        ];
        let text = serialize(&list);
        assert!(text.contains("\"version\": 1"));
        assert_eq!(parse(&text), Ok((list.clone(), 0)));
        // Hosts are cleaned, patterns lowercased, duplicates dropped.
        let messy = selection(
            "  Mixed\tname ",
            &["Root@WEB01.", "web01", "[fe80::1]"],
            &["DNS-*", "dns-*"],
        );
        assert_eq!(
            messy.normalised(),
            Some(selection("Mixed name", &["web01", "fe80::1"], &["dns-*"]))
        );
    }

    #[test]
    fn entries_that_break_a_rule_are_left_out_and_counted() {
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        let text = format!(
            r#"{{"version": 1, "selections": [
                {{"name": "ok", "hosts": ["web01"]}},
                {{"name": "OK", "hosts": ["web02"]}},
                {{"name": "", "hosts": ["web03"]}},
                {{"name": "nothing"}},
                {{"name": "bad host", "hosts": ["web 01"]}},
                {{"name": "bad pattern", "patterns": ["a\u0007"]}},
                {{"name": 5, "hosts": ["web04"]}},
                {{"name": "{long}", "hosts": ["web05"]}},
                "not an object"
            ]}}"#
        );
        let (kept, dropped) = parse(&text).unwrap();
        // An overlong name is cut to its first 100 characters.
        let cut = "x".repeat(MAX_NAME_CHARS);
        assert_eq!(
            kept,
            [
                selection("ok", &["web01"], &[]),
                selection(&cut, &["web05"], &[])
            ]
        );
        assert_eq!(dropped, 7);
        // More than 100: the rest is counted.
        let many: Vec<Selection> = (0..=MAX_SELECTIONS)
            .map(|i| selection(&format!("s{i}"), &["web01"], &[]))
            .collect();
        let entries: Vec<String> = many
            .iter()
            .map(|s| serde_json::to_string(s).unwrap())
            .collect();
        let text = format!(r#"{{"version":1,"selections":[{}]}}"#, entries.join(","));
        let (kept, dropped) = parse(&text).unwrap();
        assert_eq!((kept.len(), dropped), (MAX_SELECTIONS, 1));
        assert_eq!(serialize(&many).matches("\"name\"").count(), MAX_SELECTIONS);
        // Not such a file at all.
        assert!(parse("").is_err());
        assert!(parse(r#"{"version": 2, "selections": []}"#).is_err());
        assert!(parse("[]").is_err());
        let hosts: Vec<String> = (0..=MAX_HOSTS).map(|i| format!("h{i}")).collect();
        assert!(Selection {
            name: "many".into(),
            hosts,
            patterns: Vec::new()
        }
        .normalised()
        .is_none());
        // A pattern too long once in lowercase (`İ` is two characters there) never reaches
        // the file, so what is written reads back the same.
        let dotted = "\u{130}".repeat(crate::snippet_scope::MAX_PATTERN_CHARS);
        assert_eq!(selection("dotted", &[], &[&dotted]).normalised(), None);
    }

    #[test]
    fn typed_selections_are_checked() {
        assert_eq!(
            from_texts(
                " DNS ",
                "dns-live-01, root@DNS-LIVE-02 dns-live-01",
                "dns-*"
            ),
            Ok(selection(
                "DNS",
                &["dns-live-01", "dns-live-02"],
                &["dns-*"]
            ))
        );
        assert_eq!(
            from_texts("", "web01", ""),
            Err("A selection needs a name.".to_owned())
        );
        assert_eq!(
            from_texts("x", " , ", " "),
            Err("Add a host or a pattern.".to_owned())
        );
        assert_eq!(
            from_texts("x", "web_01 we%b", ""),
            Err("Invalid host name: we%b".to_owned())
        );
        assert!(from_texts("x", "", "a\u{1}b").is_err());
        let selection = from_texts("x", "", "*-live-*").unwrap();
        assert_eq!(selection.summary(), "0 hosts · 1 pattern");
        let selection = from_texts("x", "web01", "a* b*").unwrap();
        assert_eq!(selection.summary(), "1 host · 2 patterns");
    }

    #[test]
    fn a_cleaned_host_stays_the_same_when_cleaned_again() {
        for (raw, clean) in [
            ("root@[FE00::1]", "fe00::1"),
            ("[fe00::1].", "fe00::1"),
            ("[fe00::1.]", "fe00::1"),
            ("Web-01.example.", "web-01.example"),
        ] {
            assert_eq!(clean_host(raw).as_deref(), Some(clean), "{raw}");
            assert_eq!(clean_host(clean).as_deref(), Some(clean), "{raw} again");
        }
        assert_eq!(clean_host("[[fe00::1]]").as_deref(), Some("fe00::1"));
        assert_eq!(clean_host("[]"), None);
    }

    #[test]
    fn a_selection_takes_in_open_panes_by_host_pattern_or_name() {
        let panes = [
            (1, facts("bash", &["dns-live-01"])),
            (2, facts("bash", &["web01", "web01.example.com"])),
            (3, facts("api-frontend", &[])),
            (4, facts("bash", &["db01"])),
        ];
        let saved = selection("Mix", &["web01.example.com", "gone01"], &["dns-*", "api*"]);
        assert_eq!(
            resolve(&saved, &panes),
            Resolved {
                panes: vec![1, 2, 3],
                missing: 1
            }
        );
        let none = selection("None", &["gone01", "gone02"], &["nothing-*"]);
        assert_eq!(
            resolve(&none, &panes),
            Resolved {
                panes: Vec::new(),
                missing: 2
            }
        );
    }

    #[test]
    fn a_save_backs_up_entries_it_drops_and_never_overwrites_an_unread_edit() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE_NAME);
        let backup = crate::config::backup_path(&path);
        // One entry breaks a rule (no host, no pattern): it is left out, and the first save keeps
        // the file as it was.
        let hand = r#"{"version":1,"selections":[{"name":"a","hosts":["web01"]},{"name":"bad"}]}"#;
        std::fs::write(&path, hand).unwrap();
        let (mut store, notices) = Store::open(Some(path.clone()));
        assert_eq!(notices.len(), 1);
        assert_eq!(store.list, [selection("a", &["web01"], &[])]);
        store.upsert(selection("c", &["web03"], &[])).unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), hand);
        let notices = store.take_notices();
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0]
                .starts_with("The broadcast selections file had entries Patina could not read"),
            "{notices:?}"
        );
        assert!(store.take_notices().is_empty(), "said once");
        let (again, notices) = Store::open(Some(path.clone()));
        assert!(notices.is_empty());
        assert_eq!(again.list.len(), 2);
        // The next save has nothing to lose: no second backup, no notice.
        store.upsert(selection("d", &["web04"], &[])).unwrap();
        assert!(store.take_notices().is_empty());
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), hand);
        // A hand edit the poll has not seen yet: read, not overwritten; the save is refused.
        let edited = r#"{"version":1,"selections":[{"name":"edited","hosts":["web09"]}]}"#;
        std::fs::write(&path, edited).unwrap();
        let err = store.upsert(selection("e", &["web05"], &[])).unwrap_err();
        assert!(err.contains("changed on disk"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
        assert_eq!(store.list, [selection("edited", &["web09"], &[])]);
        // Repeated, it goes through on top of the edit.
        store.upsert(selection("e", &["web05"], &[])).unwrap();
        let (again, _) = Store::open(Some(path.clone()));
        assert_eq!(
            again.list,
            [
                selection("edited", &["web09"], &[]),
                selection("e", &["web05"], &[])
            ]
        );
    }

    #[test]
    fn the_store_writes_a_private_file_and_never_overwrites_a_broken_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new();
        let path = dir.path().join("sub").join(FILE_NAME);
        let (mut store, notices) = Store::open(Some(path.clone()));
        assert!(store.list.is_empty() && notices.is_empty());
        assert_eq!(store.reload(), None, "nothing changed");
        store
            .upsert(selection("DNS", &["dns-live-01"], &[]))
            .unwrap();
        store.upsert(selection("dns", &[], &["dns-*"])).unwrap();
        assert_eq!(store.list, [selection("dns", &[], &["dns-*"])]);
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(store.reload(), None, "our own write");
        // Changed outside: read again, with a notice for a broken entry.
        std::fs::write(
            &path,
            r#"{"version":1,"selections":[{"name":"a","hosts":["web01"]},{"name":"b"}]}"#,
        )
        .unwrap();
        let notices = store.reload().expect("changed");
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0].starts_with("1 saved broadcast selection could not be read. ")
                && notices[0].ends_with(&format!("{FILE_NAME}.bak.")),
            "{notices:?}"
        );
        assert_eq!(store.find("A"), Some(&selection("a", &["web01"], &[])));
        // A file that cannot be read stays: the selections stay as they were, saving refuses.
        std::fs::write(&path, "{ broken").unwrap();
        let notices = store.reload().expect("changed");
        assert!(notices[0].starts_with("Could not read the broadcast selections"));
        assert_eq!(store.list.len(), 1);
        let err = store.upsert(selection("c", &["web02"], &[])).unwrap_err();
        assert!(
            err.starts_with("Could not save the broadcast selections"),
            "{err}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ broken");
        // A list too large for the file is refused, and the file stays readable.
        std::fs::remove_file(&path).unwrap();
        let (mut store, _) = Store::open(Some(path.clone()));
        let hosts = |i: usize| -> Vec<String> {
            (0..MAX_HOSTS)
                .map(|h| format!("web-{i:03}-{h:04}.production.example.com"))
                .collect()
        };
        let mut saved = 0;
        let err = loop {
            let next = Selection {
                name: format!("s{saved}"),
                hosts: hosts(saved),
                patterns: Vec::new(),
            };
            match store.upsert(next) {
                Ok(()) => saved += 1,
                Err(err) => break err,
            }
            assert!(saved < MAX_SELECTIONS, "the limit is never reached");
        };
        assert!(err.contains("larger than 1 MiB"), "{err}");
        assert!(saved > 0);
        assert_eq!(store.list.len(), saved);
        let (again, notices) = Store::open(Some(path.clone()));
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(again.list.len(), saved);
        // Memory only without a file.
        let (mut memory, _) = Store::open(None);
        memory.put(vec![selection("m", &["web01"], &[])]).unwrap();
        assert_eq!(memory.list.len(), 1);
        assert_eq!(memory.reload(), None);
    }
}
