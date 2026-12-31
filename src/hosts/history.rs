// SPDX-License-Identifier: GPL-3.0-or-later
//! Hosts the user connected to: opened from Patina or reached with `ssh`/`tsh ssh`
//! in a pane.
//!
//! File: `$XDG_STATE_HOME/patina/host-history.json` (default
//! `~/.local/state/patina/host-history.json`), mode 600 in a directory of mode
//! 700, written atomically. At most 200 entries, newest first; the same host
//! (case-insensitive) with the same user appears once and moves to the front.
//! Only host name, user and connection type are stored.
//!
//! ```json
//! {"version": 1, "entries": [{"host": "web01", "user": "root", "connect": "ssh"}]}
//! ```

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::launch::{validate_host, validate_user};
use super::{Connect, Host, HostSource, SourceId, SOURCE_HISTORY};
use crate::i18n::{fill, tr};

const FILE_NAME: &str = "host-history.json";
const VERSION: u32 = 1;
/// Most entries kept.
pub const MAX_ENTRIES: usize = 200;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

/// Serialises read-modify-write within the process (several panes may report
/// a connection at the same time).
static LOCK: Mutex<()> = Mutex::new(());

/// One remembered connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default)]
    pub connect: Connect,
}

impl Entry {
    fn same_target(&self, host: &str, user: Option<&str>) -> bool {
        self.host.eq_ignore_ascii_case(host) && self.user.as_deref() == user
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    entries: Vec<Entry>,
}

/// The real file. In tests: `None`.
pub fn default_path() -> Option<PathBuf> {
    super::files::state_file(FILE_NAME)
}

/// The entries, newest first. A missing file is an empty history. Invalid
/// entries and duplicates are dropped, the rest is cut to 200.
pub fn load(path: &Path) -> Result<Vec<Entry>, String> {
    let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(Vec::new()),
        Err(err) => return Err(super::read_error(path, err)),
    };
    let file: File = serde_json::from_str(&text).map_err(|err| super::read_error(path, err))?;
    if file.version != VERSION {
        return Err(super::read_error(
            path,
            fill(
                tr("unknown version {version}"),
                &[("version", &file.version.to_string())],
            ),
        ));
    }
    Ok(sanitize(file.entries))
}

fn sanitize(entries: Vec<Entry>) -> Vec<Entry> {
    let mut kept: Vec<Entry> = Vec::new();
    for mut entry in entries {
        if !validate_host(&entry.host) {
            continue;
        }
        entry.user = entry.user.filter(|user| validate_user(user));
        if kept
            .iter()
            .any(|known| known.same_target(&entry.host, entry.user.as_deref()))
        {
            continue;
        }
        kept.push(entry);
        if kept.len() == MAX_ENTRIES {
            break;
        }
    }
    kept
}

fn save(path: &Path, entries: Vec<Entry>) -> Result<(), String> {
    let file = File {
        version: VERSION,
        entries,
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|err| super::write_error(path, err))?;
    // The history lives in the state folder: written like the other files there.
    crate::logging::write_state_file(path, true, |out| std::io::Write::write_all(out, &json))
        .map_err(|err| super::write_error(path, err))
}

/// Remembers a connection at the front. Host and user must be valid. An
/// unreadable or corrupt history is replaced (it is only a convenience).
///
/// Only ssh (with or without a port) and tsh connections are remembered: an older Patina reads an unknown connection
/// (mosh, telnet, serial) as a corrupt file and would replace the whole history. Those hosts
/// come from the host lists and serial profiles instead.
pub fn record(path: &Path, host: &str, user: Option<&str>, connect: Connect) -> Result<(), String> {
    if !(connect.is_ssh() || connect == Connect::Tsh) {
        return Ok(());
    }
    if !validate_host(host) {
        return Err(fill(
            tr("Invalid host name: {host}"),
            &[("host", &super::printable(host))],
        ));
    }
    let user = user.map(str::trim).filter(|user| !user.is_empty());
    if let Some(user) = user {
        if !validate_user(user) {
            return Err(fill(
                tr("Invalid user name: {user}"),
                &[("user", &super::printable(user))],
            ));
        }
    }
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut entries = load(path).unwrap_or_default();
    entries.retain(|entry| !entry.same_target(host, user));
    entries.insert(
        0,
        Entry {
            host: host.to_owned(),
            user: user.map(str::to_owned),
            connect,
        },
    );
    entries.truncate(MAX_ENTRIES);
    save(path, entries)
}

/// Removes one entry (same host, case-insensitive, and same user). `Ok(false)`
/// if there was none.
#[cfg(test)]
pub fn forget(path: &Path, host: &str, user: Option<&str>) -> Result<bool, String> {
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut entries = load(path)?;
    let before = entries.len();
    entries.retain(|entry| !entry.same_target(host, user));
    if entries.len() == before {
        return Ok(false);
    }
    save(path, entries).map(|()| true)
}

/// Deletes the whole history (removes the file).
pub fn clear(path: &Path) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(super::write_error(path, err)),
    }
}

/// The history as a host source.
pub struct HistorySource {
    path: Option<PathBuf>,
}

impl HistorySource {
    pub fn new() -> Self {
        Self {
            path: default_path(),
        }
    }

    #[cfg(test)]
    pub fn with_path(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }
}

impl HostSource for HistorySource {
    fn id(&self) -> &str {
        SOURCE_HISTORY
    }

    fn label(&self) -> String {
        tr("History").to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        Ok(load(path)?
            .into_iter()
            .map(|entry| Host {
                name: entry.host,
                user: entry.user,
                source: SourceId::History,
                connect: entry.connect,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::test_support::{mode, TempDir};
    use super::*;

    fn names(path: &Path) -> Vec<String> {
        load(path)
            .unwrap()
            .into_iter()
            .map(|e| match e.user {
                Some(user) => format!("{user}@{}", e.host),
                None => e.host,
            })
            .collect()
    }

    #[test]
    fn records_newest_first_without_duplicates() {
        let temp = TempDir::new();
        let path = temp.0.join("state").join("patina").join(FILE_NAME);
        assert!(load(&path).unwrap().is_empty());
        record(&path, "a", None, Connect::Ssh).unwrap();
        record(&path, "b", Some("root"), Connect::Ssh).unwrap();
        record(&path, "b", None, Connect::Ssh).unwrap();
        record(&path, "A", None, Connect::Tsh).unwrap();
        // Other connections are never written (an older Patina could not read them).
        record(&path, "sw01", None, Connect::Telnet(23)).unwrap();
        record(&path, "m1", None, Connect::Mosh).unwrap();
        record(&path, "usb0", None, Connect::Serial).unwrap();
        assert_eq!(names(&path), ["A", "b", "root@b"]);
        assert_eq!(load(&path).unwrap()[0].connect, Connect::Tsh);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }

    #[test]
    fn an_ssh_connection_with_a_port_is_remembered_with_its_port() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        record(&path, "nas", Some("ann"), Connect::SshPort(2222)).unwrap();
        let entries = load(&path).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].connect, Connect::SshPort(2222));
    }

    #[test]
    fn keeps_at_most_200() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        for i in 0..210 {
            record(&path, &format!("h{i}"), None, Connect::Ssh).unwrap();
        }
        let entries = names(&path);
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries[0], "h209");
        assert_eq!(entries[199], "h10");
    }

    #[test]
    fn invalid_values_are_refused_and_filtered() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        assert!(record(&path, "-oProxyCommand=x", None, Connect::Ssh).is_err());
        assert!(record(&path, "ok", Some("a b"), Connect::Ssh).is_err());
        assert!(!path.exists());
        record(&path, "ok", Some(" "), Connect::Ssh).unwrap();
        assert_eq!(names(&path), ["ok"]);

        std::fs::write(
            &path,
            r#"{"version":1,"entries":[{"host":"x y"},{"host":"good","user":"-bad"},{"host":"GOOD"},{"host":"t","connect":"tsh"},{"host":"u","extra":1}]}"#,
        )
        .unwrap();
        let entries = load(&path).unwrap();
        assert_eq!(
            entries,
            [
                Entry {
                    host: "good".into(),
                    user: None,
                    connect: Connect::Ssh
                },
                Entry {
                    host: "t".into(),
                    user: None,
                    connect: Connect::Tsh
                },
                Entry {
                    host: "u".into(),
                    user: None,
                    connect: Connect::Ssh
                },
            ]
        );
    }

    #[test]
    fn corrupt_or_foreign_files() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        std::fs::write(&path, "not json").unwrap();
        assert!(load(&path).is_err());
        assert!(HistorySource::with_path(path.clone()).load().is_err());
        std::fs::write(&path, r#"{"version":2,"entries":[]}"#).unwrap();
        assert!(load(&path).is_err());
        // Recording starts a fresh history.
        record(&path, "new", None, Connect::Ssh).unwrap();
        assert_eq!(names(&path), ["new"]);
    }

    #[test]
    fn forget_and_clear() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        record(&path, "a", None, Connect::Ssh).unwrap();
        record(&path, "b", Some("u"), Connect::Ssh).unwrap();
        assert_eq!(forget(&path, "B", Some("u")), Ok(true));
        assert_eq!(forget(&path, "b", Some("u")), Ok(false));
        assert_eq!(names(&path), ["a"]);
        clear(&path).unwrap();
        assert!(!path.exists());
        clear(&path).unwrap();
        assert!(load(&path).unwrap().is_empty());
    }

    #[test]
    fn source_yields_history_hosts() {
        let temp = TempDir::new();
        let path = temp.0.join(FILE_NAME);
        record(&path, "n1", None, Connect::Tsh).unwrap();
        record(&path, "n2", Some("root"), Connect::Ssh).unwrap();
        let hosts = HistorySource::with_path(path).load().unwrap();
        assert_eq!(
            hosts,
            [
                Host {
                    name: "n2".into(),
                    user: Some("root".into()),
                    source: SourceId::History,
                    connect: Connect::Ssh
                },
                Host {
                    name: "n1".into(),
                    user: None,
                    source: SourceId::History,
                    connect: Connect::Tsh
                },
            ]
        );
        assert!(HistorySource::new().load().unwrap().is_empty());
    }
}
