// SPDX-License-Identifier: GPL-3.0-or-later
//! The broadcast history: the commands sent with the broadcast input line, with their time
//! (UTC) and the panes they went to. Only what was really delivered is kept (a command the
//! live host confirmation held back counts once "Run" sends it, never when it is cancelled),
//! and never any output. Choosing an entry fills the input line again; it never sends.
//!
//! Kept in memory (the 100 newest); with the setting `broadcast.history_file` also in
//! `$XDG_STATE_HOME/patina/broadcast-history.json` (default
//! `~/.local/state/patina/broadcast-history.json`, the 200 newest, mode 600 in a folder of
//! mode 700, read with a size limit), newest first:
//!
//! ```json
//! {"version": 1, "entries": [{"at": 1766519340, "command": "uptime", "hosts": ["web01"], "panes": 2}]}
//! ```
//!
//! Like bash's `ignorespace`, a command that starts with a space is never kept; nor is an
//! empty one or one longer than 4096 characters, nor a line sent while one of its panes waits
//! for a password (it is the password: see [`asks_secret`] and `Session::echo_hidden`). A command sent to the same panes again
//! right after itself replaces its older entry. Turning the setting off deletes the file.
//! The file holds only as many of the newest entries as fit into its size limit (the
//! memory may keep more), so it can always be read again.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::{fill, tr};

/// The file's name in the state folder.
pub const FILE_NAME: &str = "broadcast-history.json";
const VERSION: u32 = 1;
/// Entries kept in memory only.
pub const MEMORY_ENTRIES: usize = 100;
/// Entries kept while the history is also kept in the file.
pub const FILE_ENTRIES: usize = 200;
/// Longest command kept, in characters.
pub const MAX_COMMAND_CHARS: usize = 4096;
/// Most pane labels kept per entry (`panes` keeps the real count).
pub const MAX_HOSTS: usize = 64;
/// Longest pane label kept, in characters.
const MAX_LABEL_CHARS: usize = 255;
/// Largest file that is read.
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// One command of the input line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When it was sent: seconds since 1970, UTC.
    pub at: u64,
    pub command: String,
    /// How the panes it went to are named (their host, else their name, else `#id`).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// How many panes it went to.
    #[serde(default)]
    pub panes: usize,
    /// Identifies the entry while the program runs (menus and the palette name it by this);
    /// never written.
    #[serde(skip)]
    pub seq: u64,
}

#[derive(Deserialize)]
struct FileIn {
    version: u32,
    #[serde(default)]
    entries: Vec<serde_json::Value>,
}

/// Whether a command of the input line is kept at all (see the module comment). Control
/// characters other than Tab never reach a pane from the input line, so a command with one
/// is not kept either.
pub fn keepable(command: &str) -> bool {
    !command.trim().is_empty()
        && !command.starts_with(' ')
        && command.chars().count() <= MAX_COMMAND_CHARS
        && !command.chars().any(|c| c.is_control() && c != '\t')
}

/// Longest prompt row [`asks_secret`] looks at, in characters.
const MAX_PROMPT_CHARS: usize = 200;

/// Whether `row`, the text of a pane's cursor row up to the cursor (see
/// `Session::cursor_row_text`), is a prompt for a password: it ends with `:` and names a
/// password, passphrase, passcode, PIN or secret, as `[sudo] password for chris:`,
/// `chris@web01's password:`, `Enter passphrase for key '…':` or `[sudo] Passwort für chris:`
/// do. A line sent there is the secret itself, so it is neither kept in the history nor
/// compared. Best effort, for prompts on the far side of ssh, where the local terminal modes
/// say nothing; a false match only leaves a command out of the history.
pub fn asks_secret(row: &str) -> bool {
    const WORDS: [&str; 7] = [
        "password",
        "passphrase",
        "passcode",
        "passwort",
        "kennwort",
        "pin",
        "secret",
    ];
    let row = row.trim();
    if !row.ends_with(':') || row.chars().count() > MAX_PROMPT_CHARS {
        return false;
    }
    let lower = row.to_lowercase();
    lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
        WORDS
            .iter()
            .any(|known| word.starts_with(known) && (*known != "pin" || word == "pin"))
    })
}

/// The pane labels as an entry keeps them: one line each, at most `MAX_HOSTS`.
fn clean_hosts(hosts: Vec<String>) -> Vec<String> {
    hosts
        .iter()
        .filter_map(|host| crate::cleantext::name(host, MAX_LABEL_CHARS))
        .take(MAX_HOSTS)
        .collect()
}

/// The entry as it is kept, if it is one to keep.
fn cleaned(mut entry: Entry) -> Option<Entry> {
    if !keepable(&entry.command) {
        return None;
    }
    entry.hosts = clean_hosts(entry.hosts);
    entry.panes = entry.panes.max(entry.hosts.len());
    Some(entry)
}

/// Reads the history text of the file: the entries that can be kept (newest first, at
/// most `FILE_ENTRIES`), and how many were left out.
pub fn parse(text: &str) -> Result<(Vec<Entry>, usize), String> {
    let file: FileIn = serde_json::from_str(text).map_err(|err| err.to_string())?;
    if file.version != VERSION {
        return Err(fill(
            tr("unknown version {version}"),
            &[("version", &file.version.to_string())],
        ));
    }
    let mut kept = Vec::new();
    let mut dropped = 0;
    for value in file.entries {
        match serde_json::from_value::<Entry>(value)
            .ok()
            .and_then(cleaned)
        {
            Some(entry) if kept.len() < FILE_ENTRIES => kept.push(entry),
            _ => dropped += 1,
        }
    }
    Ok((kept, dropped))
}

/// The file's text for these entries (newest first): as many of the newest as fit into
/// [`MAX_FILE_BYTES`] (at most [`FILE_ENTRIES`]), so the file can always be read again.
pub fn serialize<'a>(entries: impl Iterator<Item = &'a Entry>) -> String {
    const END: &str = "]}";
    let mut out = format!("{{\"version\":{VERSION},\"entries\":[");
    let mut first = true;
    for entry in entries.take(FILE_ENTRIES) {
        // Plain strings and numbers only: this cannot fail.
        let Ok(text) = serde_json::to_string(entry) else {
            continue;
        };
        let comma = usize::from(!first);
        if (out.len() + comma + text.len() + END.len()) as u64 > MAX_FILE_BYTES {
            break;
        }
        if !first {
            out.push(',');
        }
        out.push_str(&text);
        first = false;
    }
    out.push_str(END);
    out
}

/// Where the file is; `None` in tests (they never touch the user's files).
pub fn default_path() -> Option<PathBuf> {
    crate::logging::state_dir().map(|dir| dir.join(FILE_NAME))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    crate::logging::write_state_file(path, false, |out| {
        std::io::Write::write_all(out, text.as_bytes())
    })
    .map_err(|err| err.to_string())
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.to_string()),
        _ => Ok(()),
    }
}

/// The history of the running program, with its file when the setting asks for one.
#[derive(Debug, Default)]
pub struct History {
    /// Newest first.
    entries: VecDeque<Entry>,
    next_seq: u64,
    /// The file (`None`: memory only, as in tests).
    pub path: Option<PathBuf>,
    /// The setting: also keep the history in the file.
    file: bool,
    /// The last write failed (reported once until a write works again).
    failed: bool,
}

impl History {
    /// The history at start: the file's entries when `file` is on. With it off, a file left
    /// from before is deleted, but only when `tidy` (the config file was read without any
    /// problem: one that could not be used gives the default "off", which must not cost a
    /// history the user chose to keep). Returns what the user should know (counts only, no
    /// commands).
    pub fn open(path: Option<PathBuf>, file: bool, tidy: bool) -> (Self, Vec<String>) {
        let mut history = Self {
            path,
            file,
            ..Self::default()
        };
        let mut notices = Vec::new();
        let Some(path) = history.path.clone() else {
            return (history, notices);
        };
        if !file {
            if tidy {
                if let Err(err) = remove(&path) {
                    log::warn!("could not delete the broadcast history file: {err}");
                }
            }
            return (history, notices);
        }
        let loaded = match crate::config::read_bounded(&path, MAX_FILE_BYTES) {
            Ok(None) => return (history, notices),
            Ok(Some(text)) => parse(&text),
            Err(err) => Err(err.to_string()),
        };
        match loaded {
            Ok((entries, dropped)) => {
                if dropped > 0 {
                    log::warn!("{dropped} entries of the broadcast history file were left out");
                }
                for entry in entries {
                    history.push_back(entry);
                }
            }
            Err(err) => notices.push(fill(
                tr("The broadcast history could not be read; it starts empty: {error}"),
                &[("error", &err)],
            )),
        }
        (history, notices)
    }

    fn push_back(&mut self, mut entry: Entry) {
        entry.seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push_back(entry);
    }

    /// How many entries are kept.
    pub fn cap(&self) -> usize {
        if self.file {
            FILE_ENTRIES
        } else {
            MEMORY_ENTRIES
        }
    }

    /// Newest first.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn find(&self, seq: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.seq == seq)
    }

    /// Keeps a command that was sent to the panes named `hosts` (`panes` of them) at `at`.
    /// Returns whether it was kept, and an error to show if the file could not be written
    /// (once until a write works again).
    pub fn record(
        &mut self,
        at: u64,
        command: &str,
        hosts: Vec<String>,
        panes: usize,
    ) -> (bool, Option<String>) {
        let Some(mut entry) = cleaned(Entry {
            at,
            command: command.to_owned(),
            hosts,
            panes,
            seq: 0,
        }) else {
            return (false, None);
        };
        if self
            .entries
            .front()
            .is_some_and(|newest| newest.command == entry.command && newest.hosts == entry.hosts)
        {
            self.entries.pop_front();
        }
        entry.seq = self.next_seq;
        self.next_seq += 1;
        self.entries.push_front(entry);
        self.entries.truncate(self.cap());
        (true, self.save())
    }

    /// Writes the file if the setting asks for one; an error only if it is new.
    fn save(&mut self) -> Option<String> {
        if !self.file {
            return None;
        }
        let path = self.path.clone()?;
        match write(&path, &serialize(self.entries.iter())) {
            Ok(()) => {
                self.failed = false;
                None
            }
            Err(err) => {
                log::warn!("could not write the broadcast history file: {err}");
                let first = !self.failed;
                self.failed = true;
                first.then(|| {
                    fill(
                        tr("The broadcast history could not be saved: {error}"),
                        &[("error", &err)],
                    )
                })
            }
        }
    }

    /// Switches the file on (it gets the entries kept now) or off (the memory keeps the 100
    /// newest, and the file is deleted when `tidy`). Like [`History::open`]: off without
    /// `tidy` comes from a changed config file with problems, whose default "off" must not cost
    /// a history the user chose to keep; it only stops writing.
    pub fn set_file(&mut self, on: bool, tidy: bool) -> Option<String> {
        if on == self.file {
            return None;
        }
        self.file = on;
        self.failed = false;
        if on {
            return self.save();
        }
        self.entries.truncate(self.cap());
        if !tidy {
            return None;
        }
        let path = self.path.clone()?;
        remove(&path).err().map(|err| {
            log::warn!("could not delete the broadcast history file: {err}");
            fill(
                tr("The broadcast history file could not be deleted: {error}"),
                &[("error", &err)],
            )
        })
    }

    /// Forgets every entry, and deletes the file.
    pub fn clear(&mut self) -> Option<String> {
        self.entries.clear();
        self.failed = false;
        let path = self.path.clone()?;
        remove(&path).err().map(|err| {
            log::warn!("could not delete the broadcast history file: {err}");
            fill(
                tr("The broadcast history file could not be deleted: {error}"),
                &[("error", &err)],
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn hosts(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn commands(history: &History) -> Vec<String> {
        history
            .entries()
            .map(|entry| entry.command.clone())
            .collect()
    }

    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn what_is_kept_and_what_is_not() {
        assert!(keepable("uptime"));
        assert!(keepable("df -h\t/"));
        assert!(!keepable(""));
        assert!(!keepable("   "));
        assert!(!keepable(" secret --token x"));
        assert!(!keepable("a\u{1b}[31m"));
        assert!(!keepable(&"x".repeat(MAX_COMMAND_CHARS + 1)));
        assert!(keepable(&"ä".repeat(MAX_COMMAND_CHARS)));
    }

    #[test]
    fn password_prompts_are_recognised() {
        for row in [
            "[sudo] password for chris:",
            "[sudo] password for chris: ",
            "chris@web01's password:",
            "Password for chris@laptop:",
            "Password:",
            "Enter passphrase for key '/home/c/.ssh/id_ed25519':",
            "[sudo] Passwort für chris:",
            "Enter PIN for 'PIV Card':",
            "(current) UNIX password:",
            "Retype new password:",
            "Vault passwords:",
            "Kennwort:",
        ] {
            assert!(asks_secret(row), "{row}");
        }
        for row in [
            "",
            "$",
            "chris@laptop:~$",
            "root@db-live-01:~#",
            "password: $",
            "Username:",
            "Pinned:",
            "Spinning up:",
            "Login incorrect",
            "Password changed.",
        ] {
            assert!(!asks_secret(row), "{row}");
        }
        assert!(!asks_secret(&format!(
            "{} password:",
            "x".repeat(MAX_PROMPT_CHARS)
        )));

        let mut history = History::default();
        assert_eq!(history.record(1, " ls", hosts(&["a"]), 1), (false, None));
        assert_eq!(history.record(1, "", hosts(&["a"]), 1), (false, None));
        assert!(history.is_empty());
        assert_eq!(history.record(1, "ls", hosts(&["a"]), 1), (true, None));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn newest_first_bounded_and_repeats_collapse() {
        let mut history = History::default();
        for n in 0..(MEMORY_ENTRIES + 20) {
            history.record(n as u64, &format!("cmd {n}"), hosts(&["web01"]), 1);
        }
        assert_eq!(history.len(), MEMORY_ENTRIES);
        assert_eq!(
            history.entries().next().unwrap().command,
            format!("cmd {}", MEMORY_ENTRIES + 19)
        );
        // The same command to the same panes right after itself: one entry, the newer one.
        let mut history = History::default();
        history.record(1, "uptime", hosts(&["a", "b"]), 2);
        history.record(2, "uptime", hosts(&["a", "b"]), 2);
        assert_eq!(history.len(), 1);
        assert_eq!(history.entries().next().unwrap().at, 2);
        // To other panes, or not right after: kept twice.
        history.record(3, "uptime", hosts(&["a"]), 1);
        history.record(4, "w", hosts(&["a"]), 1);
        history.record(5, "uptime", hosts(&["a"]), 1);
        assert_eq!(commands(&history), ["uptime", "w", "uptime", "uptime"]);
        // Every entry has its own number; the numbers find them.
        let seqs: Vec<u64> = history.entries().map(|entry| entry.seq).collect();
        assert_eq!(seqs.len(), 4);
        assert!(seqs.windows(2).all(|pair| pair[0] > pair[1]));
        assert_eq!(history.find(seqs[1]).unwrap().command, "w");
        assert!(history.find(999).is_none());
    }

    #[test]
    fn labels_are_bounded_and_the_count_stays_real() {
        let mut history = History::default();
        let many: Vec<String> = (0..100).map(|n| format!("web{n:02}")).collect();
        history.record(1, "uptime", many, 100);
        let entry = history.entries().next().unwrap();
        assert_eq!(entry.hosts.len(), MAX_HOSTS);
        assert_eq!(entry.panes, 100);
        // Labels are one line; empty ones are left out.
        history.record(2, "w", hosts(&["a\nb", "  ", "\u{202e}x"]), 3);
        assert_eq!(history.entries().next().unwrap().hosts, ["a b", "x"]);
    }

    #[test]
    fn the_file_round_trips_and_bad_entries_are_left_out() {
        let mut history = History::default();
        history.record(10, "uptime", hosts(&["web01", "web02"]), 2);
        history.record(20, "df -h", hosts(&["web01"]), 1);
        let text = serialize(history.entries());
        assert!(text.starts_with("{\"version\":1,\"entries\":[{"));
        assert!(!text.contains("seq"));
        let (entries, dropped) = parse(&text).unwrap();
        assert_eq!(dropped, 0);
        let mut want: Vec<Entry> = history.entries().cloned().collect();
        for entry in &mut want {
            entry.seq = 0;
        }
        assert_eq!(entries, want);

        let text = r#"{"version": 1, "entries": [
            {"at": 1, "command": "ok", "hosts": ["a"], "panes": 1},
            {"at": 2, "command": " hidden"},
            {"at": 3, "command": "bad\u001b"},
            {"at": "x", "command": "wrong type"},
            {"at": 4, "command": "no hosts"}
        ]}"#;
        let (entries, dropped) = parse(text).unwrap();
        assert_eq!(dropped, 3);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].panes, 0);
        assert!(parse(r#"{"version": 2, "entries": []}"#).is_err());
        assert!(parse("not json").is_err());
    }

    #[test]
    fn the_file_only_with_the_setting_and_gone_when_it_is_off() {
        let dir = TempDir::new();
        let path = dir.path().join("state").join(FILE_NAME);
        // Off: a command leaves no file.
        let (mut history, notices) = History::open(Some(path.clone()), false, true);
        assert!(notices.is_empty());
        history.record(1, "uptime", hosts(&["web01"]), 1);
        assert!(!path.exists());
        // On: the entries kept now are written, readable only by the user.
        assert_eq!(history.set_file(true, true), None);
        assert!(path.exists());
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        history.record(2, "df -h", hosts(&["web01"]), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("uptime") && text.contains("df -h"));
        // A restart with the setting on brings them back.
        let (again, notices) = History::open(Some(path.clone()), true, true);
        assert!(notices.is_empty());
        assert_eq!(commands(&again), ["df -h", "uptime"]);
        // Off deletes the file; the memory stays.
        assert_eq!(history.set_file(false, true), None);
        assert!(!path.exists());
        assert_eq!(history.len(), 2);
        // A file left from before is deleted when the setting is off at start, but not
        // when the config file could not be read (its "off" is only the default then).
        std::fs::write(&path, &text).unwrap();
        let (history, _) = History::open(Some(path.clone()), false, false);
        assert!(history.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let (history, _) = History::open(Some(path.clone()), false, true);
        assert!(history.is_empty());
        assert!(!path.exists());
    }

    #[test]
    fn the_file_never_grows_beyond_what_is_read_back() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE_NAME);
        let (mut history, _) = History::open(Some(path.clone()), true, true);
        // The longest commands to the most panes with the longest names (about 60 KB an
        // entry): 30 of them are more than 1 MiB.
        let labels: Vec<String> = (0..MAX_HOSTS)
            .map(|i| format!("{i:02}-{}", "€".repeat(MAX_LABEL_CHARS - 3)))
            .collect();
        let count = 30;
        for n in 0..count {
            let command = format!("echo {n} {}", "€".repeat(MAX_COMMAND_CHARS - 20));
            let (kept, error) = history.record(n as u64, &command, labels.clone(), 64);
            assert!(kept && error.is_none());
        }
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size <= MAX_FILE_BYTES, "{size}");
        // The newest come back after a restart; the memory still has them all.
        let (again, notices) = History::open(Some(path.clone()), true, true);
        assert!(notices.is_empty(), "{notices:?}");
        assert!(again.len() > 1 && again.len() < count, "{}", again.len());
        let newest: Vec<String> = commands(&history).into_iter().take(again.len()).collect();
        assert_eq!(commands(&again), newest);
        assert_eq!(history.len(), count);
    }

    #[test]
    fn clearing_and_a_broken_file() {
        let dir = TempDir::new();
        let path = dir.path().join(FILE_NAME);
        let (mut history, _) = History::open(Some(path.clone()), true, true);
        history.record(1, "uptime", hosts(&["web01"]), 1);
        assert!(path.exists());
        assert_eq!(history.clear(), None);
        assert!(history.is_empty());
        assert!(!path.exists());
        // A broken file: a notice (without its content), an empty history, replaced by the
        // next command.
        std::fs::write(&path, "{\"version\": 1, \"entries\": [secret").unwrap();
        let (mut history, notices) = History::open(Some(path.clone()), true, true);
        assert_eq!(notices.len(), 1);
        assert!(!notices[0].contains("secret"));
        assert!(history.is_empty());
        history.record(2, "w", hosts(&["web01"]), 1);
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap())
                .unwrap()
                .0
                .len(),
            1
        );
        // The cap follows the setting: 200 with the file, 100 without.
        for n in 0..FILE_ENTRIES + 5 {
            history.record(n as u64, &format!("c{n}"), Vec::new(), 1);
        }
        assert_eq!(history.len(), FILE_ENTRIES);
        history.set_file(false, true);
        assert_eq!(history.len(), MEMORY_ENTRIES);
    }
}
