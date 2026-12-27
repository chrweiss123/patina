// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin action log: one line per thing a plugin did or tried (time, plugin, right, pane,
//! outcome, a count), never any content: no text, no screen data, no ssh host names. A network
//! request adds the approved server it went to, the status and the size of the response and
//! whether the plugin's token went with it; never a path, a query, a header or a body. A request
//! to a plugin repository is logged the same way, with the repository's id in place of the
//! plugin and what was fetched (`repo.index`, …) in place of the token column.
//!
//! `$XDG_STATE_HOME/patina/plugins.log` (and `.1`), 256 KiB each, mode 600; the newest
//! [`KEEP`] entries are also kept in memory for the settings page.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::net::{parse_host_entry, HostEntry};
use super::{valid_name, Right};
use crate::i18n::tr;
use crate::logging::Rotator;

pub const FILE_NAME: &str = "plugins.log";
const MAX_FILES: usize = 2;
const MAX_FILE_BYTES: u64 = 256 << 10;
/// Entries kept in memory.
pub const KEEP: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Done (a command ran, hosts or snippets were delivered, a hint shown).
    Ok,
    /// Text was typed into a pane.
    Sent,
    /// Text waits for the user's confirmation (live pane or several panes).
    Held,
    /// The user declined the confirmation.
    Declined,
    /// Not allowed (right not granted, text not allowed, no target).
    Refused,
    /// Over the rate limit.
    RateLimited,
    /// The call failed (trap, out of fuel, invalid answer, reported error).
    Failed,
    /// Suspended after repeated failures.
    Suspended,
}

impl Outcome {
    const ALL: [Outcome; 8] = [
        Outcome::Ok,
        Outcome::Sent,
        Outcome::Held,
        Outcome::Declined,
        Outcome::Refused,
        Outcome::RateLimited,
        Outcome::Failed,
        Outcome::Suspended,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Sent => "sent",
            Outcome::Held => "held",
            Outcome::Declined => "declined",
            Outcome::Refused => "refused",
            Outcome::RateLimited => "rate-limited",
            Outcome::Failed => "failed",
            Outcome::Suspended => "suspended",
        }
    }

    fn from_id(id: &str) -> Option<Outcome> {
        Outcome::ALL.into_iter().find(|outcome| outcome.id() == id)
    }

    /// For the settings page.
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Ok => tr("done"),
            Outcome::Sent => tr("sent"),
            Outcome::Held => tr("waiting for confirmation"),
            Outcome::Declined => tr("declined"),
            Outcome::Refused => tr("refused"),
            Outcome::RateLimited => tr("too often"),
            Outcome::Failed => tr("failed"),
            Outcome::Suspended => tr("suspended"),
        }
    }
}

/// What a request to a plugin repository fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoWhat {
    /// `minisign.pub` (when a repository is added).
    Key,
    /// `index.json`.
    Index,
    /// `index.json.minisig`.
    Signature,
    /// A plugin file.
    Plugin,
}

impl RepoWhat {
    const ALL: [RepoWhat; 4] = [
        RepoWhat::Key,
        RepoWhat::Index,
        RepoWhat::Signature,
        RepoWhat::Plugin,
    ];

    /// How the log file writes it (in the token column of a network line).
    pub fn id(self) -> &'static str {
        match self {
            RepoWhat::Key => "repo.key",
            RepoWhat::Index => "repo.index",
            RepoWhat::Signature => "repo.signature",
            RepoWhat::Plugin => "repo.plugin",
        }
    }

    fn from_id(id: &str) -> Option<RepoWhat> {
        RepoWhat::ALL.into_iter().find(|what| what.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Unix seconds.
    pub time: u64,
    pub plugin: String,
    pub right: Right,
    /// The pane's number, if a pane was involved.
    pub pane: Option<u64>,
    pub outcome: Outcome,
    /// How many (hosts, snippets, panes, dropped entries), if it matters.
    pub count: Option<u32>,
    /// A network request (right `network`; `count` is not used then).
    pub net: Option<NetInfo>,
    /// A request to a plugin repository (with `net`; `plugin` is the repository's id then).
    pub repo: Option<RepoWhat>,
    /// The plugin was installed or updated from a trusted source without the review, with
    /// `right` (one line per right): `repo.<id>` or `key.<key line>` (`trusted::Via::log_id`).
    pub trusted: Option<String>,
}

/// What the log keeps of a network request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetInfo {
    /// The approved server (`HostEntry::id`); `None` for a name the plugin made up (that is
    /// content).
    pub host: Option<String>,
    /// The response status, if a response came.
    pub status: Option<u16>,
    /// The size of the response body.
    pub bytes: u32,
    /// Whether the plugin's token was added.
    pub token: bool,
}

/// One line of the file (with its line break): `<iso time>\t<plugin>\t<right>\t<pane or ->\t<outcome>[\t<count>]`,
/// for an install from a trusted source `…\t<outcome>\ttrusted.<source>`,
/// or for a network request `…\t<outcome>\t<bytes>\t<server or ->\t<status or ->\t<token or ->`
/// (a repository request: `repo.key`, `repo.index`, `repo.signature` or `repo.plugin` in place of
/// the token).
pub fn format_line(entry: &Entry) -> String {
    let pane = entry
        .pane
        .map_or_else(|| "-".to_owned(), |pane| pane.to_string());
    let mut line = format!(
        "{}\t{}\t{}\t{}\t{}",
        crate::logging::iso_time(entry.time),
        entry.plugin,
        entry.right.id(),
        pane,
        entry.outcome.id()
    );
    if let Some(net) = &entry.net {
        let status = net
            .status
            .map_or_else(|| "-".to_owned(), |status| status.to_string());
        line.push_str(&format!(
            "\t{}\t{}\t{}\t{}",
            net.bytes,
            net.host.as_deref().unwrap_or("-"),
            status,
            match (entry.repo, net.token) {
                (Some(what), _) => what.id(),
                (None, true) => "token",
                (None, false) => "-",
            }
        ));
    } else if let Some(source) = &entry.trusted {
        line.push_str(&format!("\ttrusted.{source}"));
    } else if let Some(count) = entry.count {
        line.push_str(&format!("\t{count}"));
    }
    line.push('\n');
    line
}

/// The four fields of a network line after the outcome.
fn parse_net(fields: &[&str]) -> Option<(NetInfo, Option<RepoWhat>)> {
    let [bytes, host, status, token] = fields else {
        return None;
    };
    let host = match *host {
        "-" => None,
        id => Some(parse_host_entry(id).filter(|entry| entry.id() == id)?.id()),
    };
    let status = match *status {
        "-" => None,
        number => Some(
            number
                .parse::<u16>()
                .ok()
                .filter(|n| (100..=999).contains(n))?,
        ),
    };
    let (token, repo) = match *token {
        "token" => (true, None),
        "-" => (false, None),
        id => (false, Some(RepoWhat::from_id(id)?)),
    };
    Some((
        NetInfo {
            host,
            status,
            bytes: bytes.parse().ok()?,
            token,
        },
        repo,
    ))
}

/// Reads a line written by [`format_line`]; anything else is `None`.
pub fn parse_line(line: &str) -> Option<Entry> {
    let mut fields = line.trim_end_matches('\n').split('\t');
    let time = parse_iso(fields.next()?)?;
    let plugin = fields.next()?;
    if !valid_name(plugin) {
        return None;
    }
    let right = Right::from_id(fields.next()?)?;
    let pane = match fields.next()? {
        "-" => None,
        number => Some(number.parse().ok()?),
    };
    let outcome = Outcome::from_id(fields.next()?)?;
    let rest: Vec<&str> = fields.collect();
    let mut trusted = None;
    let (count, net, repo) = match rest.as_slice() {
        [] => (None, None, None),
        [source] if source.starts_with("trusted.") => {
            trusted = Some(trusted_source(&source["trusted.".len()..])?);
            (None, None, None)
        }
        [number] => (Some(number.parse().ok()?), None, None),
        net if right == Right::Network => {
            let (net, repo) = parse_net(net)?;
            (None, Some(net), repo)
        }
        _ => return None,
    };
    Some(Entry {
        time,
        plugin: plugin.to_owned(),
        right,
        pane,
        outcome,
        count,
        net,
        repo,
        trusted,
    })
}

/// A trusted source as the log writes it: `repo.<valid name>` or `key.<key line>`.
fn trusted_source(text: &str) -> Option<String> {
    let ok = match text.split_once('.') {
        Some(("repo", id)) => valid_name(id),
        Some(("key", key)) => super::repo::key_ok(key),
        _ => false,
    };
    ok.then(|| text.to_owned())
}

/// Records that `plugin` was installed or updated from the trusted source `source`
/// (`trusted::Via::log_id`) with `rights`: one line per right, stamped now.
pub fn record_trusted(log: &Shared, plugin: &str, source: &str, rights: &BTreeSet<Right>) {
    let time = crate::clock::now_secs();
    for right in rights {
        record(
            log,
            Entry {
                time,
                plugin: plugin.to_owned(),
                right: *right,
                pane: None,
                outcome: Outcome::Ok,
                count: None,
                net: None,
                repo: None,
                trusted: Some(source.to_owned()),
            },
        );
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` (as `logging::iso_time` writes it) back to Unix seconds.
pub(crate) fn parse_iso(text: &str) -> Option<u64> {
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

/// The log: file (if there is a state folder) and the newest entries in memory.
pub struct ActionLog {
    file: Option<Rotator>,
    entries: VecDeque<Entry>,
}

/// Shared between the UI thread and host sources loading on their own threads.
pub type Shared = Arc<Mutex<ActionLog>>;

impl ActionLog {
    /// Opens the log in `state_dir` and reads back its newest entries; without a folder (tests,
    /// no home) the log lives in memory only.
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

    pub fn shared(self) -> Shared {
        Arc::new(Mutex::new(self))
    }

    pub fn push(&mut self, entry: Entry) {
        if let Some(file) = &mut self.file {
            let _ = file.write_line(&format_line(&entry));
        }
        if self.entries.len() == KEEP {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    /// Oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        if let Some(file) = &mut self.file {
            let _ = file.clear();
        }
    }
}

/// Adds an entry to a shared log (a poisoned lock is used as it is: the log holds no invariants).
pub fn record(log: &Shared, entry: Entry) {
    log.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(entry);
}

/// Records an entry stamped now, without a network part; nothing without a log.
pub fn record_now(
    log: Option<&Shared>,
    plugin: &str,
    right: Right,
    pane: Option<u64>,
    outcome: Outcome,
    count: Option<usize>,
) {
    if let Some(log) = log {
        record(
            log,
            Entry {
                time: crate::clock::now_secs(),
                plugin: plugin.to_owned(),
                right,
                pane,
                outcome,
                count: count.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
                net: None,
                repo: None,
                trusted: None,
            },
        );
    }
}

/// Records a request to the plugin repository `repo` (its id), stamped now: what was fetched
/// from which server, the status and the size; a refused one (`Outcome::Refused`) was never
/// made.
pub fn record_repo(
    log: &Shared,
    repo: &str,
    what: RepoWhat,
    host: &HostEntry,
    status: Option<u16>,
    bytes: u64,
    outcome: Outcome,
) {
    record(
        log,
        Entry {
            time: crate::clock::now_secs(),
            plugin: repo.to_owned(),
            right: Right::Network,
            pane: None,
            outcome,
            count: None,
            net: Some(NetInfo {
                host: Some(host.id()),
                status,
                bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
                token: false,
            }),
            repo: Some(what),
            trusted: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;

    fn entry(outcome: Outcome, pane: Option<u64>, count: Option<u32>) -> Entry {
        Entry {
            time: 1_766_400_000,
            plugin: "send-selection".into(),
            right: Right::PaneSend,
            pane,
            outcome,
            count,
            net: None,
            repo: None,
            trusted: None,
        }
    }

    #[test]
    fn a_trusted_install_is_one_line_per_right_naming_its_source() {
        use crate::plugin::fixtures::KEY_A;
        let log = ActionLog::open(None).shared();
        record_trusted(
            &log,
            "alarm-feed",
            "repo.team",
            &[Right::Status, Right::Network].into(),
        );
        let entries: Vec<Entry> = log.lock().unwrap().entries().cloned().collect();
        assert_eq!(entries.len(), 2);
        for entry in &entries {
            assert_eq!(entry.trusted.as_deref(), Some("repo.team"));
            let line = format_line(entry);
            assert!(line.ends_with("\tok\ttrusted.repo.team\n"), "{line}");
            assert_eq!(parse_line(&line).as_ref(), Some(entry));
        }
        let by_key = Entry {
            trusted: Some(format!("key.{KEY_A}")),
            ..entries[0].clone()
        };
        assert_eq!(parse_line(&format_line(&by_key)), Some(by_key));
        for bad in [
            "trusted.repo.Bad",
            "trusted.key.RWQ",
            "trusted.other.x",
            "trusted.",
        ] {
            let line = format!("2025-12-22T10:40:00Z\tx\tstatus\t-\tok\t{bad}");
            assert_eq!(parse_line(&line), None, "{bad}");
        }
    }

    #[test]
    fn lines_read_back_and_hold_no_content() {
        for outcome in Outcome::ALL {
            for (pane, count) in [(None, None), (Some(7), Some(3)), (Some(0), None)] {
                let e = entry(outcome, pane, count);
                let line = format_line(&e);
                assert_eq!(parse_line(&line), Some(e), "{line}");
                assert_eq!(line.matches('\t').count(), 4 + usize::from(count.is_some()));
            }
        }
        assert_eq!(
            format_line(&entry(Outcome::Sent, Some(4), None)),
            "2025-12-22T10:40:00Z\tsend-selection\tpane.send\t4\tsent\n"
        );
        for bad in [
            "",
            "2025-12-22T10:40:00Z\tBad\tpane.send\t4\tsent",
            "2025-12-22T10:40:00Z\tx\tpane.write\t4\tsent",
            "2025-12-22T10:40:00Z\tx\tpane.send\tfour\tsent",
            "2025-12-22T10:40:00Z\tx\tpane.send\t4\tsent\t1\textra",
            "2025-13-22T10:40:00Z\tx\tpane.send\t4\tsent",
            "yesterday\tx\tpane.send\t4\tsent",
        ] {
            assert_eq!(parse_line(bad), None, "{bad}");
        }
        assert_eq!(parse_iso("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_iso("2000-03-01T12:00:00Z"), Some(951_912_000));
    }

    fn request(outcome: Outcome, net: NetInfo) -> Entry {
        Entry {
            time: 1_766_400_000,
            plugin: "alarm-feed".into(),
            right: Right::Network,
            pane: None,
            outcome,
            count: None,
            net: Some(net),
            repo: None,
            trusted: None,
        }
    }

    #[test]
    fn network_lines_name_the_server_status_and_size_only() {
        let done = request(
            Outcome::Ok,
            NetInfo {
                host: Some("alarms.example.com".into()),
                status: Some(200),
                bytes: 5321,
                token: true,
            },
        );
        let line = format_line(&done);
        assert_eq!(
            line,
            "2025-12-22T10:40:00Z\talarm-feed\tnetwork\t-\tok\t5321\talarms.example.com\t200\ttoken\n"
        );
        assert_eq!(parse_line(&line), Some(done));
        let refused = request(
            Outcome::Refused,
            NetInfo {
                host: None,
                status: None,
                bytes: 0,
                token: false,
            },
        );
        let line = format_line(&refused);
        assert_eq!(line.matches('\t').count(), 8);
        assert_eq!(parse_line(&line), Some(refused));
        let port = request(
            Outcome::Failed,
            NetInfo {
                host: Some("x.test:8443".into()),
                status: None,
                bytes: 0,
                token: false,
            },
        );
        assert_eq!(parse_line(&format_line(&port)), Some(port));
        // Old lines of the network right (a refusal without a request) still read.
        let old = "2025-12-22T10:40:00Z\talarm-feed\tnetwork\t-\trefused";
        assert_eq!(parse_line(old).map(|entry| entry.net), Some(None));
        for bad in [
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tx.test\t200",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tx.test\t200\ttoken\t1",
            "2025-12-22T10:40:00Z\ta\tstatus\t-\tok\t1\tx.test\t200\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\tmany\tx.test\t200\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tX.test\t200\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tx.test:443\t200\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\thttps://x.test/a\t200\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tx.test\t99\ttoken",
            "2025-12-22T10:40:00Z\ta\tnetwork\t-\tok\t1\tx.test\t200\tyes",
        ] {
            assert_eq!(parse_line(bad), None, "{bad}");
        }
    }

    #[test]
    fn repository_requests_read_back() {
        let shared = ActionLog::open(None).shared();
        let host = parse_host_entry("chrweiss123.github.io").unwrap();
        for what in RepoWhat::ALL {
            record_repo(
                &shared,
                "official",
                what,
                &host,
                Some(200),
                4321,
                Outcome::Ok,
            );
        }
        let port = parse_host_entry("localhost:8443").unwrap();
        record_repo(
            &shared,
            "company",
            RepoWhat::Index,
            &port,
            None,
            0,
            Outcome::Refused,
        );
        let log = shared.lock().unwrap();
        let entries: Vec<&Entry> = log.entries().collect();
        assert_eq!(entries.len(), 5);
        for entry in &entries {
            let line = format_line(entry);
            assert_eq!(parse_line(&line).as_ref(), Some(*entry), "{line}");
            assert_eq!(line.matches('\t').count(), 8);
        }
        assert!(format_line(entries[1]).ends_with(
            "\tofficial\tnetwork\t-\tok\t4321\tchrweiss123.github.io\t200\trepo.index\n"
        ));
        assert!(format_line(entries[4])
            .ends_with("\tcompany\tnetwork\t-\trefused\t0\tlocalhost:8443\t-\trepo.index\n"));
        assert_eq!(entries[3].repo, Some(RepoWhat::Plugin));
        assert!(!entries[3].net.as_ref().unwrap().token);
        // An unknown kind of repository request is not a line of this log.
        assert_eq!(
            parse_line(
                "2025-12-22T10:40:00Z\tofficial\tnetwork\t-\tok\t1\tx.test\t200\trepo.other"
            ),
            None
        );
    }

    #[test]
    fn the_log_survives_a_restart_and_can_be_cleared() {
        let dir = TempDir::new();
        let mut log = ActionLog::open(Some(dir.path()));
        log.push(entry(Outcome::Held, Some(1), None));
        log.push(entry(Outcome::Sent, Some(1), None));
        drop(log);
        let mut log = ActionLog::open(Some(dir.path()));
        let outcomes: Vec<_> = log.entries().map(|e| e.outcome).collect();
        assert_eq!(outcomes, vec![Outcome::Held, Outcome::Sent]);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join(FILE_NAME))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        log.clear();
        assert_eq!(log.entries().count(), 0);
        drop(log);
        assert_eq!(ActionLog::open(Some(dir.path())).entries().count(), 0);
    }

    #[test]
    fn a_reopened_log_keeps_its_newest_readable_entries() {
        let dir = TempDir::new();
        let mut log = ActionLog::open(Some(dir.path()));
        for i in 0..KEEP + 5 {
            log.push(entry(Outcome::Ok, Some(i as u64), None));
        }
        drop(log);
        // A line that was changed by hand (or cut off by a crash) is skipped.
        let path = dir.join(FILE_NAME);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("2025-12-22T10:40:00Z\tsend-selection\tpane.send\tseven\tsent\n");
        text.push_str("garbage without tabs\n");
        text.push_str(&format_line(&entry(Outcome::Held, Some(9_999), None)));
        std::fs::write(&path, text).unwrap();
        let log = ActionLog::open(Some(dir.path()));
        assert_eq!(log.entries().count(), KEEP);
        assert_eq!(log.entries().next().unwrap().pane, Some(6));
        let newest = log.entries().next_back().unwrap();
        assert_eq!((newest.outcome, newest.pane), (Outcome::Held, Some(9_999)));
    }

    #[test]
    fn a_poisoned_log_still_takes_entries() {
        let shared = ActionLog::open(None).shared();
        let other = shared.clone();
        let _ = std::thread::spawn(move || {
            let _guard = other.lock().unwrap();
            panic!("poison the lock");
        })
        .join();
        assert!(shared.is_poisoned());
        record(&shared, entry(Outcome::Refused, None, Some(2)));
        let log = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(log.entries().next().map(|e| e.count), Some(Some(2)));
    }

    #[test]
    fn memory_keeps_the_newest_entries() {
        let mut log = ActionLog::open(None);
        for i in 0..KEEP + 10 {
            log.push(entry(Outcome::Ok, Some(i as u64), None));
        }
        assert_eq!(log.entries().count(), KEEP);
        assert_eq!(log.entries().next().unwrap().pane, Some(10));
        let shared = ActionLog::open(None).shared();
        record(&shared, entry(Outcome::Refused, None, None));
        assert_eq!(shared.lock().unwrap().entries().count(), 1);
    }
}
