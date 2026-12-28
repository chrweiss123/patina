// SPDX-License-Identifier: GPL-3.0-or-later
//! The input history: the commands sent with the input editor, per host, for ↑/↓ and the
//! suggestions. Only what really went out is kept (a command the live host confirmation held
//! back counts once "Run" sends it, never when it is cancelled), and never any output.
//!
//! Kept in memory, and with `[editor] history = "file"` (the default) also in
//! `$XDG_STATE_HOME/patina/input-history.json` (default
//! `~/.local/state/patina/input-history.json`; mode 600 in a folder of mode 700, read without
//! following a link and with a size limit), newest first everywhere:
//!
//! ```json
//! {"version": 1, "hosts": [
//!   {"host": "web01.example.org", "entries": [{"at": 1766519340, "command": "systemctl status nginx"}]},
//!   {"host": "", "entries": [{"at": 1766519000, "command": "cargo test"}]}
//! ]}
//! ```
//!
//! `host` is the history's key: `""` for this computer, else the host name a pane is guessed
//! to be on (as `hosts::comparable_host` gives it). Hosts are ordered by their last use.
//!
//! Like bash's `ignorespace`, a command with a line that starts with a space is never kept
//! (in a text of several lines any of them); nor is a blank
//! one, one longer than 4096 characters or one with a control character other than Tab and line
//! breaks, nor a line sent while a pane waited for a password. A command already in the host's
//! list moves to the front. "memory" keeps the history for this session only, "off" keeps
//! nothing; both delete the file when the setting is switched (never when a system policy holds
//! the mode, and not when the config file had problems). The file holds as many of the newest
//! entries as fit into its size limit, so it can always be read again.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::HistoryMode;
use crate::i18n::{fill, tr};

/// The file's name in the state folder.
pub const FILE_NAME: &str = "input-history.json";
const VERSION: u32 = 1;
/// Largest file that is read or written.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// Longest command kept, in characters.
pub const MAX_COMMAND_CHARS: usize = 4096;
/// Most hosts kept (the ones used least recently go first).
pub const MAX_HOSTS: usize = 500;
/// The key of this computer.
pub const LOCAL: &str = "";

/// One command of the history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When it was sent: seconds since 1970, UTC.
    pub at: u64,
    pub command: String,
}

#[derive(Deserialize)]
struct FileIn {
    version: u32,
    #[serde(default)]
    hosts: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct HostIn {
    host: String,
    #[serde(default)]
    entries: Vec<serde_json::Value>,
}

/// The hosts with their entries, most recent host first, entries newest first.
type Hosts = Vec<(String, VecDeque<Entry>)>;

/// What [`parse`] read: the hosts with their entries, and how many were left out.
pub type Parsed = (Vec<(String, Vec<Entry>)>, usize);

/// Whether a command is kept at all (see the module comment).
pub fn keepable(command: &str) -> bool {
    !command.trim().is_empty()
        && !command.split('\n').any(|line| line.starts_with(' '))
        && command.chars().count() <= MAX_COMMAND_CHARS
        && !command
            .chars()
            .any(|c| c.is_control() && c != '\t' && c != '\n')
}

/// Whether `key` can be a history key: this computer (`""`) or a valid host name.
pub fn valid_key(key: &str) -> bool {
    key == LOCAL || (crate::hosts::validate_host(key) && crate::hosts::comparable_host(key) == key)
}

/// Reads the history text of the file: the hosts and entries that can be kept (at most `max`
/// per host, at most [`MAX_HOSTS`] hosts), and how many entries or hosts were left out.
pub fn parse(text: &str, max: usize) -> Result<Parsed, String> {
    let file: FileIn = serde_json::from_str(text).map_err(|err| err.to_string())?;
    if file.version != VERSION {
        return Err(fill(
            tr("unknown version {version}"),
            &[("version", &file.version.to_string())],
        ));
    }
    let mut hosts: Vec<(String, Vec<Entry>)> = Vec::new();
    let mut dropped = 0;
    for value in file.hosts {
        let Some(host) = serde_json::from_value::<HostIn>(value)
            .ok()
            .filter(|host| valid_key(&host.host))
            .filter(|host| {
                hosts.len() < MAX_HOSTS && hosts.iter().all(|(key, _)| *key != host.host)
            })
        else {
            dropped += 1;
            continue;
        };
        let mut entries: Vec<Entry> = Vec::new();
        for value in host.entries {
            match serde_json::from_value::<Entry>(value) {
                Ok(entry)
                    if keepable(&entry.command)
                        && entries.len() < max
                        && entries.iter().all(|kept| kept.command != entry.command) =>
                {
                    entries.push(entry);
                }
                _ => dropped += 1,
            }
        }
        if !entries.is_empty() {
            hosts.push((host.host, entries));
        }
    }
    Ok((hosts, dropped))
}

/// The file's text for these hosts: as many of the newest entries as fit into
/// [`MAX_FILE_BYTES`] (whole hosts in their order, entries newest first), so the file can
/// always be read again.
pub fn serialize(hosts: &[(String, VecDeque<Entry>)]) -> String {
    const END: &str = "]}";
    let mut out = format!("{{\"version\":{VERSION},\"hosts\":[");
    let fits = |out: &str, more: usize| (out.len() + more + 2 * END.len()) as u64 <= MAX_FILE_BYTES;
    let mut first_host = true;
    'hosts: for (host, entries) in hosts {
        // Plain strings and numbers only: this cannot fail.
        let Ok(name) = serde_json::to_string(host) else {
            continue;
        };
        let head = format!(
            "{}{{\"host\":{name},\"entries\":[",
            if first_host { "" } else { "," }
        );
        if entries.is_empty() || !fits(&out, head.len()) {
            if entries.is_empty() {
                continue;
            }
            break;
        }
        let mut body = String::new();
        let mut complete = true;
        for entry in entries {
            let Ok(text) = serde_json::to_string(entry) else {
                continue;
            };
            let comma = usize::from(!body.is_empty());
            if !fits(&out, head.len() + body.len() + comma + text.len()) {
                complete = false;
                break;
            }
            if comma == 1 {
                body += ",";
            }
            body += &text;
        }
        if body.is_empty() {
            break;
        }
        out += &head;
        out += &body;
        out += END;
        first_host = false;
        if !complete {
            break 'hosts;
        }
    }
    out += END;
    out
}

/// Where the file is; `None` in tests (they never touch the user's files).
pub fn default_path() -> Option<PathBuf> {
    crate::logging::state_dir().map(|dir| dir.join(FILE_NAME))
}

/// The file's text: a regular file (never through a link) of at most [`MAX_FILE_BYTES`];
/// `None` if it is not there.
fn read_private(path: &Path) -> io::Result<Option<String>> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path);
    let file = match opened {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(tr("not a regular file")));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::other(tr("the file is too large")));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| io::Error::other(tr("the file is not valid UTF-8")))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    crate::logging::write_state_file(path, false, |out| {
        std::io::Write::write_all(out, text.as_bytes())
    })
    .map_err(|err| err.to_string())
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err.to_string()),
        _ => Ok(()),
    }
}

/// The hosts of the file (none when there is no file).
fn read_file(path: &Path, max: usize) -> Result<Hosts, String> {
    let text = match read_private(path) {
        Ok(None) => return Ok(Vec::new()),
        Ok(Some(text)) => text,
        Err(err) => return Err(err.to_string()),
    };
    let (hosts, dropped) = parse(&text, max)?;
    if dropped > 0 {
        log::warn!("{dropped} entries of the input history file were left out");
    }
    Ok(hosts
        .into_iter()
        .map(|(host, entries)| (host, entries.into()))
        .collect())
}

/// The input history of the running program.
#[derive(Debug, Default)]
pub struct History {
    /// Most recent host first, entries newest first.
    hosts: Hosts,
    /// The file (`None`: memory only, as in tests).
    pub path: Option<PathBuf>,
    mode: HistoryMode,
    /// Entries kept per host.
    max: usize,
    /// The last write failed (reported once until a write works again).
    failed: bool,
}

/// Entries kept per host for the setting `max`.
fn per_host(max: u32) -> usize {
    let (low, high) = crate::config::EDITOR_HISTORY_RANGE;
    max.clamp(low, high) as usize
}

impl History {
    /// The history at start, in the mode that applies (the setting, made stricter by the
    /// system policy): the file's entries with `File`. In the other modes a file left from
    /// before is deleted, but only when `tidy` (the user chose the mode, and the config file
    /// was read without any problem). Returns what the user should know (counts only, no
    /// commands).
    pub fn open(
        path: Option<PathBuf>,
        mode: HistoryMode,
        max: u32,
        tidy: bool,
    ) -> (Self, Vec<String>) {
        let mut history = Self {
            path,
            mode,
            max: per_host(max),
            ..Self::default()
        };
        let mut notices = Vec::new();
        let Some(path) = history.path.clone() else {
            return (history, notices);
        };
        if mode != HistoryMode::File {
            if tidy {
                if let Err(err) = remove(&path) {
                    log::warn!("could not delete the input history file: {err}");
                }
            }
            return (history, notices);
        }
        match read_file(&path, history.max) {
            Ok(hosts) => history.hosts = hosts,
            Err(err) => notices.push(fill(
                tr("The input history could not be read; it starts empty: {error}"),
                &[("error", &err)],
            )),
        }
        (history, notices)
    }

    /// Follows a changed mode or size (see [`History::open`] for `tidy`). `File`: the entries
    /// of a file still there are merged with the ones kept now and the file gets them all;
    /// `Memory`: the file is no longer written (deleted when `tidy`); `Off`: nothing is kept
    /// (the file deleted when `tidy`, also when the mode stays). An error to show, if any.
    pub fn set_mode(&mut self, mode: HistoryMode, max: u32, tidy: bool) -> Option<String> {
        let max = per_host(max);
        let resized = max != self.max;
        self.max = max;
        for (_, entries) in &mut self.hosts {
            entries.truncate(max);
        }
        if mode == self.mode {
            // A file left while a policy held the mode goes once the user picks it too.
            if tidy && mode != HistoryMode::File {
                return self.delete_file();
            }
            return if resized { self.save() } else { None };
        }
        self.mode = mode;
        self.failed = false;
        match mode {
            HistoryMode::File => {
                let path = self.path.clone()?;
                match read_file(&path, max) {
                    Ok(older) => {
                        self.merge(older);
                        self.save()
                    }
                    Err(err) => Some(fill(
                        tr("The input history could not be read; it starts empty: {error}"),
                        &[("error", &err)],
                    )),
                }
            }
            HistoryMode::Memory | HistoryMode::Off => {
                if mode == HistoryMode::Off {
                    self.hosts.clear();
                }
                if tidy {
                    self.delete_file()
                } else {
                    None
                }
            }
        }
    }

    /// Adds the hosts and entries of `older` (the file's) after the ones kept now.
    fn merge(&mut self, older: Hosts) {
        for (host, entries) in older {
            let count = self.hosts.len();
            match self.hosts.iter_mut().find(|(key, _)| *key == host) {
                Some((_, kept)) => {
                    for entry in entries {
                        if kept.len() < self.max && kept.iter().all(|e| e.command != entry.command)
                        {
                            kept.push_back(entry);
                        }
                    }
                }
                None if count < MAX_HOSTS => self.hosts.push((host, entries)),
                None => {}
            }
        }
    }

    /// Keeps `command`, sent at `at` from a pane with the history key `key`. Returns whether it
    /// was kept, and an error to show if the file could not be written (once until a write
    /// works again).
    pub fn record(&mut self, key: &str, at: u64, command: &str) -> (bool, Option<String>) {
        if self.mode == HistoryMode::Off || !keepable(command) || !valid_key(key) {
            return (false, None);
        }
        let index = self.hosts.iter().position(|(host, _)| host == key);
        let mut entries = match index {
            Some(index) => self.hosts.remove(index).1,
            None => VecDeque::new(),
        };
        entries.retain(|entry| entry.command != command);
        entries.push_front(Entry {
            at,
            command: command.to_owned(),
        });
        entries.truncate(self.max.max(1));
        self.hosts.insert(0, (key.to_owned(), entries));
        self.hosts.truncate(MAX_HOSTS);
        (true, self.save())
    }

    /// The commands kept for `key`, newest first.
    pub fn entries(&self, key: &str) -> impl Iterator<Item = &Entry> {
        self.hosts
            .iter()
            .find(|(host, _)| host == key)
            .into_iter()
            .flat_map(|(_, entries)| entries.iter())
    }

    /// The hosts with their number of commands, most recent first (for the settings page).
    pub fn hosts(&self) -> Vec<(String, usize)> {
        self.hosts
            .iter()
            .map(|(host, entries)| (host.clone(), entries.len()))
            .collect()
    }

    /// The history is kept on disk ("file"); otherwise nothing derived from it may be either.
    pub fn on_disk(&self) -> bool {
        self.mode == HistoryMode::File
    }

    /// A history file from before is still on disk while the history is not kept there (a
    /// system policy holds "memory" or "off"): only "delete all" removes it then.
    pub fn file_left(&self) -> bool {
        self.mode != HistoryMode::File
            && self
                .path
                .as_ref()
                .is_some_and(|path| path.symlink_metadata().is_ok())
    }

    /// Forgets the commands of `key`; the file is written again (an error to show, if any).
    pub fn forget_host(&mut self, key: &str) -> Option<String> {
        let before = self.hosts.len();
        self.hosts.retain(|(host, _)| host != key);
        if self.hosts.len() == before {
            return None;
        }
        if self.hosts.is_empty() {
            return self.delete_file_if_written();
        }
        self.save()
    }

    /// Forgets every command, and deletes the file.
    pub fn clear(&mut self) -> Option<String> {
        self.hosts.clear();
        self.failed = false;
        self.delete_file()
    }

    /// Writes the file in the mode `File`; an error only if it is new.
    fn save(&mut self) -> Option<String> {
        if self.mode != HistoryMode::File {
            return None;
        }
        let path = self.path.clone()?;
        match write(&path, &serialize(&self.hosts)) {
            Ok(()) => {
                self.failed = false;
                None
            }
            Err(err) => {
                log::warn!("could not write the input history file: {err}");
                let first = !self.failed;
                self.failed = true;
                first.then(|| {
                    fill(
                        tr("The input history could not be saved: {error}"),
                        &[("error", &err)],
                    )
                })
            }
        }
    }

    /// Deletes the file when this history writes it (mode `File`): an empty history leaves no
    /// file behind.
    fn delete_file_if_written(&self) -> Option<String> {
        if self.mode == HistoryMode::File {
            self.delete_file()
        } else {
            None
        }
    }

    /// Deletes the file (if there is one); an error to show if that failed.
    fn delete_file(&self) -> Option<String> {
        let path = self.path.as_ref()?;
        remove(path).err().map(|err| {
            log::warn!("could not delete the input history file: {err}");
            fill(
                tr("The input history file could not be deleted: {error}"),
                &[("error", &err)],
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::PermissionsExt;

    fn commands(history: &History, key: &str) -> Vec<String> {
        history
            .entries(key)
            .map(|entry| entry.command.clone())
            .collect()
    }

    fn file_mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn only_commands_worth_keeping_are_kept() {
        assert!(keepable("uptime"));
        assert!(keepable("for f in *; do\n\techo \"$f\"\ndone"));
        assert!(!keepable(" export TOKEN=x"), "a leading space keeps it out");
        // Any line of several: a secret on the second line, or after a blank first line.
        assert!(!keepable("ls\n export TOKEN=x"));
        assert!(!keepable("\n export TOKEN=x"));
        assert!(keepable("ls\nexport PATH=$PATH"));
        assert!(!keepable(""));
        assert!(!keepable("  \n\t"));
        assert!(!keepable("echo \x1b[31m"));
        assert!(!keepable("echo a\rb"));
        assert!(!keepable("echo \u{85}"));
        assert!(keepable(&"x".repeat(MAX_COMMAND_CHARS)));
        assert!(!keepable(&"x".repeat(MAX_COMMAND_CHARS + 1)));
        assert!(valid_key(LOCAL));
        assert!(valid_key("web01.example.org"));
        assert!(valid_key("10.0.0.1"));
        assert!(!valid_key("Web01"), "keys are compared in lower case");
        assert!(!valid_key("root@web01"));
        assert!(!valid_key("web 01"));
        assert!(!valid_key("-oProxyCommand=x"));
    }

    #[test]
    fn a_command_moves_to_the_front_and_each_host_keeps_its_own() {
        let (mut history, notices) = History::open(None, HistoryMode::Memory, 10, true);
        assert!(notices.is_empty());
        for command in ["ls", "uptime", "ls"] {
            assert_eq!(history.record("web01", 1, command), (true, None));
        }
        assert_eq!(commands(&history, "web01"), ["ls", "uptime"]);
        assert!(history.record(LOCAL, 2, "cargo test").0);
        assert_eq!(commands(&history, LOCAL), ["cargo test"]);
        assert_eq!(
            history.hosts(),
            [(LOCAL.to_owned(), 1), ("web01".to_owned(), 2)]
        );
        assert!(!history.record("web01", 3, " secret").0);
        assert!(!history.record("Not A Host", 3, "ls").0);
        // At most `max` per host (at least ten), the oldest go first.
        for n in 0..12 {
            history.record("web02", n, &format!("echo {n}"));
        }
        let kept = commands(&history, "web02");
        assert_eq!(kept.len(), 10);
        assert_eq!(kept[0], "echo 11");
        assert_eq!(kept[9], "echo 2");
        // At most MAX_HOSTS hosts: the one used least recently goes.
        for n in 0..MAX_HOSTS {
            history.record(&format!("h{n}"), 1, "ls");
        }
        assert_eq!(history.hosts().len(), MAX_HOSTS);
        assert_eq!(commands(&history, "web01"), Vec::<String>::new());
        assert_eq!(commands(&history, "h0"), ["ls"]);
    }

    #[test]
    fn the_file_round_trips_and_leaves_out_what_cannot_be_kept() {
        let hosts: Hosts = vec![
            (
                "web01".to_owned(),
                VecDeque::from([
                    Entry {
                        at: 2,
                        command: "for f in *; do\ngzip \"$f\"\ndone".to_owned(),
                    },
                    Entry {
                        at: 1,
                        command: "uptime".to_owned(),
                    },
                ]),
            ),
            (
                LOCAL.to_owned(),
                VecDeque::from([Entry {
                    at: 3,
                    command: "cargo test".to_owned(),
                }]),
            ),
        ];
        let text = serialize(&hosts);
        let (read, dropped) = parse(&text, 1000).unwrap();
        assert_eq!(dropped, 0);
        let expected: Vec<(String, Vec<Entry>)> = hosts
            .iter()
            .map(|(host, entries)| (host.clone(), entries.iter().cloned().collect()))
            .collect();
        assert_eq!(read, expected);
        // Broken entries, bad keys, repeats and leading-space lines are left out and counted.
        let text = r#"{"version":1,"hosts":[
            {"host":"web01","entries":[{"at":1,"command":" export TOKEN=x"},{"at":2,"command":"ls"},
                                       {"at":3,"command":"ls"},{"at":"x","command":"pwd"},{"at":4,"command":"a\u001bb"},
                                       {"at":5,"command":"for f in *; do\n  gzip $f\ndone"}]},
            {"host":"bad host","entries":[{"at":1,"command":"ls"}]},
            {"host":"web01","entries":[{"at":1,"command":"df"}]},
            {"nohost":1}
        ]}"#;
        let (read, dropped) = parse(text, 1000).unwrap();
        assert_eq!(
            read,
            [(
                "web01".to_owned(),
                vec![Entry {
                    at: 2,
                    command: "ls".to_owned()
                }]
            )]
        );
        assert_eq!(dropped, 8);
        // Per host at most `max`.
        let (read, dropped) = parse(&serialize(&hosts), 1).unwrap();
        assert_eq!(read[0].1.len(), 1);
        assert_eq!(dropped, 1);
        assert!(parse(r#"{"version":2,"hosts":[]}"#, 10)
            .unwrap_err()
            .contains("version 2"));
        assert!(parse("not json", 10).is_err());
    }

    #[test]
    fn the_file_keeps_the_newest_that_fit_its_size() {
        let long = "x".repeat(4000);
        let mut hosts: Hosts = Vec::new();
        for host in 0..3 {
            let entries = (0..300)
                .map(|n| Entry {
                    at: n,
                    command: format!("{n} {long}"),
                })
                .collect();
            hosts.push((format!("h{host}"), entries));
        }
        let text = serialize(&hosts);
        assert!(text.len() as u64 <= MAX_FILE_BYTES);
        let (read, dropped) = parse(&text, 10_000).unwrap();
        assert_eq!(dropped, 0);
        // The first host whole, the second cut after its newest, nothing of the third.
        assert_eq!(read[0].1.len(), 300);
        assert!(read.len() == 2 && !read[1].1.is_empty() && read[1].1.len() < 300);
        assert_eq!(read[1].1[0].at, 0);
        assert_eq!(serialize(&hosts), text, "deterministic");
    }

    #[test]
    fn the_file_is_private_and_follows_the_mode() {
        let dir = TempDir::new();
        let path = dir.0.join("state").join(FILE_NAME);
        let (mut history, notices) =
            History::open(Some(path.clone()), HistoryMode::File, 1000, true);
        assert!(notices.is_empty());
        assert!(!path.exists(), "nothing is written before a command");
        history.record("web01", 1, "uptime");
        assert_eq!(file_mode(&path), 0o600);
        assert_eq!(file_mode(path.parent().unwrap()), 0o700);
        // Read again at the next start.
        let (again, _) = History::open(Some(path.clone()), HistoryMode::File, 1000, true);
        assert_eq!(commands(&again, "web01"), ["uptime"]);
        // Memory: the file is deleted only when the user chose it (tidy).
        assert_eq!(history.set_mode(HistoryMode::Memory, 1000, false), None);
        assert!(path.exists());
        history.record("web01", 2, "df -h");
        assert!(!std::fs::read_to_string(&path).unwrap().contains("df -h"));
        // Back to the file: both are merged, the file gets them.
        assert_eq!(history.set_mode(HistoryMode::File, 1000, true), None);
        assert_eq!(commands(&history, "web01"), ["df -h", "uptime"]);
        assert!(std::fs::read_to_string(&path).unwrap().contains("df -h"));
        assert_eq!(history.set_mode(HistoryMode::Memory, 1000, true), None);
        assert!(!path.exists());
        assert_eq!(commands(&history, "web01"), ["df -h", "uptime"]);
        // Off: nothing is kept.
        assert_eq!(history.set_mode(HistoryMode::Off, 1000, true), None);
        assert!(history.hosts().is_empty());
        assert!(!history.record("web01", 3, "ls").0);
        // Memory and off at start delete a file left from before only with tidy.
        std::fs::write(&path, serialize(&[("web01".to_owned(), VecDeque::new())])).unwrap();
        let (mut memory, _) = History::open(Some(path.clone()), HistoryMode::Memory, 1000, false);
        assert!(path.exists() && memory.hosts().is_empty());
        assert!(memory.file_left(), "offered for deleting");
        // The policy held memory; once the user picks it too, the file goes.
        assert_eq!(memory.set_mode(HistoryMode::Memory, 1000, false), None);
        assert!(path.exists());
        assert_eq!(memory.set_mode(HistoryMode::Memory, 1000, true), None);
        assert!(!path.exists());
        std::fs::write(&path, serialize(&[("web01".to_owned(), VecDeque::new())])).unwrap();
        let _ = History::open(Some(path.clone()), HistoryMode::Off, 1000, true);
        assert!(!path.exists());
    }

    #[test]
    fn a_link_or_a_broken_file_is_not_read() {
        let dir = TempDir::new();
        let state = dir.0.join("state");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = state.join(FILE_NAME);
        let elsewhere = dir.0.join("elsewhere.json");
        let hosts: Hosts = vec![(
            "web01".to_owned(),
            VecDeque::from([Entry {
                at: 1,
                command: "ls".to_owned(),
            }]),
        )];
        std::fs::write(&elsewhere, serialize(&hosts)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        let (mut history, notices) =
            History::open(Some(path.clone()), HistoryMode::File, 1000, true);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(history.hosts().is_empty());
        // The next command replaces the link with a file; the target stays as it was.
        history.record("web02", 1, "uptime");
        assert!(!std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(std::fs::read_to_string(&elsewhere)
            .unwrap()
            .contains("\"ls\""));
        std::fs::write(&path, "{\"version\":7,\"hosts\":[]}").unwrap();
        let (_, notices) = History::open(Some(path.clone()), HistoryMode::File, 1000, true);
        assert!(notices[0].contains("version 7"), "{notices:?}");
        std::fs::write(&path, vec![b'x'; MAX_FILE_BYTES as usize + 1]).unwrap();
        let (_, notices) = History::open(Some(path), HistoryMode::File, 1000, true);
        assert_eq!(notices.len(), 1);
    }

    #[test]
    fn hosts_are_deleted_one_by_one_or_all() {
        let dir = TempDir::new();
        let path = dir.0.join("state").join(FILE_NAME);
        let (mut history, _) = History::open(Some(path.clone()), HistoryMode::File, 1000, true);
        history.record("web01", 1, "uptime");
        history.record(LOCAL, 2, "cargo test");
        assert_eq!(history.forget_host("nothing"), None);
        assert_eq!(history.forget_host("web01"), None);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("uptime"));
        assert_eq!(history.hosts(), [(LOCAL.to_owned(), 1)]);
        assert_eq!(history.forget_host(LOCAL), None);
        assert!(!path.exists(), "an empty history leaves no file");
        history.record("web01", 3, "ls");
        assert_eq!(history.clear(), None);
        assert!(history.hosts().is_empty() && !path.exists());
        // A smaller size cuts every host at once.
        for n in 0..20 {
            history.record("web01", n, &format!("echo {n}"));
        }
        assert_eq!(history.set_mode(HistoryMode::File, 10, true), None);
        assert_eq!(commands(&history, "web01").len(), 10);
        let (again, _) = History::open(Some(path), HistoryMode::File, 1000, true);
        assert_eq!(commands(&again, "web01").len(), 10);
    }
}
