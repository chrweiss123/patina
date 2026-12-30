// SPDX-License-Identifier: GPL-3.0-or-later
//! The access log of the secrets socket: one line per request, never a value.
//!
//! `secrets-access.log` in Patina's state folder (`~/.local/state/patina/`, folder 700, file
//! 600, never through a link), 256 KiB per file, the current file and two older ones. A line
//! holds the time, the decision, the level that applied, the names asked for, the requester's
//! process id and program and the program that started it (informative, see `peer.rs`),
//! separated by tabs:
//!
//! ```text
//! 2026-12-30T01:02:03Z  allowed  confirm  DB_PASS,API_TOKEN  4242  /usr/bin/patina  /usr/bin/bash
//! ```

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::logging::Rotator;
use crate::modules::secrets::vault::Approval;

pub const FILE_NAME: &str = "secrets-access.log";
const MAX_FILES: usize = 3;
const MAX_FILE_BYTES: u64 = 256 * 1024;
/// Entries kept in memory for the Secrets page.
pub const KEEP: usize = 200;
/// Longest field (characters).
const MAX_FIELD: usize = 300;
/// Longest list of names (characters): all of a request's names (at most 16 of 255 bytes, with
/// the commas), so that a request cannot push a name out of its own log line.
const MAX_NAMES_FIELD: usize =
    super::proto::MAX_NAMES * (crate::modules::secrets::sources::MAX_REF + 1);

/// What became of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    /// Allowed, but the answer could not be sent (the requester was gone).
    NotDelivered,
    DeniedUser,
    DeniedBlocked,
    DeniedNoKey,
    DeniedTouch,
    NotFound,
    Locked,
    Timeout,
    Busy,
    /// Not understood (a malformed request, another version).
    Bad,
    /// The requester gave up before the answer.
    Cancelled,
}

impl Decision {
    pub const ALL: [Decision; 12] = [
        Decision::Allowed,
        Decision::NotDelivered,
        Decision::DeniedUser,
        Decision::DeniedBlocked,
        Decision::DeniedNoKey,
        Decision::DeniedTouch,
        Decision::NotFound,
        Decision::Locked,
        Decision::Timeout,
        Decision::Busy,
        Decision::Bad,
        Decision::Cancelled,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Decision::Allowed => "allowed",
            Decision::NotDelivered => "allowed-not-delivered",
            Decision::DeniedUser => "denied",
            Decision::DeniedBlocked => "blocked",
            Decision::DeniedNoKey => "denied-no-security-key",
            Decision::DeniedTouch => "denied-no-touch",
            Decision::NotFound => "not-found",
            Decision::Locked => "locked",
            Decision::Timeout => "timeout",
            Decision::Busy => "busy",
            Decision::Bad => "bad-request",
            Decision::Cancelled => "cancelled",
        }
    }

    pub fn from_id(id: &str) -> Option<Decision> {
        Decision::ALL.into_iter().find(|d| d.id() == id)
    }
}

/// One line of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Seconds since the Unix epoch.
    pub time: u64,
    pub decision: Decision,
    /// The level that applied (`None`: not known, as for a malformed request).
    pub level: Option<Approval>,
    /// The names asked for, separated by commas (empty if none could be read).
    pub names: String,
    pub pid: u32,
    /// The requester's program, `?` if unknown.
    pub exe: String,
    /// The program that started it, `?` if unknown.
    pub parent: String,
}

impl Record {
    pub fn line(&self) -> String {
        let field_max = |text: &str, max: usize| {
            let text = crate::cleantext::one_line_max(text, max);
            if text.is_empty() {
                "?".to_owned()
            } else {
                text
            }
        };
        let field = |text: &str| field_max(text, MAX_FIELD);
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            crate::logging::iso_time(self.time),
            self.decision.id(),
            self.level.map_or("-", Approval::id),
            field_max(&self.names, MAX_NAMES_FIELD),
            self.pid,
            field(&self.exe),
            field(&self.parent),
        )
    }

    /// A line read back (`None` if it is not one of ours).
    pub fn parse(line: &str) -> Option<Record> {
        let mut fields = line.trim_end_matches('\n').split('\t');
        let time = parse_iso(fields.next()?)?;
        let decision = Decision::from_id(fields.next()?)?;
        let level = match fields.next()? {
            "-" => None,
            id => Some(Approval::from_id(id)?),
        };
        let names = fields.next()?.to_owned();
        let pid = fields.next()?.parse().ok()?;
        let exe = fields.next()?.to_owned();
        let parent = fields.next()?.to_owned();
        if fields.next().is_some() {
            return None;
        }
        Some(Record {
            time,
            decision,
            level,
            names,
            pid,
            exe,
            parent,
        })
    }
}

/// `2026-12-30T01:02:03Z` back to Unix seconds.
fn parse_iso(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
    {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<u64> {
        let part = text.get(range)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    if h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let (y, m) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe).checked_sub(719_468)?;
    Some(days * 86_400 + h * 3600 + mi * 60 + s)
}

/// The log: its file (if there is a state folder) and the newest entries in memory.
#[derive(Default)]
pub struct AccessLog {
    file: Option<Rotator>,
    entries: VecDeque<Record>,
}

impl AccessLog {
    /// Opens the log in `state_dir` and reads back its newest entries; without a folder the
    /// log lives in memory only.
    pub fn open(state_dir: Option<&Path>) -> AccessLog {
        let file = state_dir
            .and_then(|dir| Rotator::open_named(dir, FILE_NAME, MAX_FILES, MAX_FILE_BYTES).ok());
        let mut entries = VecDeque::new();
        if let Some(file) = &file {
            for record in file
                .read_recent(MAX_FILE_BYTES)
                .iter()
                .filter_map(|line| Record::parse(line))
            {
                if entries.len() == KEEP {
                    entries.pop_front();
                }
                entries.push_back(record);
            }
        }
        AccessLog { file, entries }
    }

    pub fn push(&mut self, record: Record) {
        if let Some(file) = &mut self.file {
            if let Err(err) = file.write_line(&record.line()) {
                log::warn!(
                    "secrets: the access log could not be written ({:?})",
                    err.kind()
                );
            }
        }
        if self.entries.len() == KEEP {
            self.entries.pop_front();
        }
        self.entries.push_back(record);
    }

    /// Newest last.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Record> {
        self.entries.iter()
    }

    /// Removes the entries and the files.
    pub fn clear(&mut self) {
        self.entries.clear();
        if let Some(file) = &mut self.file {
            if let Err(err) = file.clear() {
                log::warn!(
                    "secrets: the access log could not be cleared ({:?})",
                    err.kind()
                );
            }
        }
    }
}

/// The log of this Patina (opened on first use in the state folder; memory only in tests).
fn shared() -> &'static Mutex<AccessLog> {
    static LOG: OnceLock<Mutex<AccessLog>> = OnceLock::new();
    LOG.get_or_init(|| Mutex::new(AccessLog::open(crate::logging::state_dir().as_deref())))
}

/// Adds a record to the log of this Patina.
pub fn record(record: Record) {
    shared()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(record);
}

/// The newest records, newest first, at most `max` (for the Secrets page).
pub fn recent(max: usize) -> Vec<Record> {
    shared()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entries()
        .rev()
        .take(max)
        .cloned()
        .collect()
}

/// Empties the log of this Patina (for the Secrets page).
pub fn clear() {
    shared().lock().unwrap_or_else(|e| e.into_inner()).clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    fn sample(time: u64, decision: Decision) -> Record {
        Record {
            time,
            decision,
            level: Some(Approval::Confirm),
            names: "DB_PASS,API_TOKEN".into(),
            pid: 4242,
            exe: "/usr/bin/patina".into(),
            parent: "/usr/bin/bash".into(),
        }
    }

    #[test]
    fn records_read_back() {
        for decision in Decision::ALL {
            let record = sample(1_798_592_523, decision);
            assert_eq!(Record::parse(&record.line()), Some(record));
        }
        let record = Record {
            level: None,
            ..sample(0, Decision::Bad)
        };
        assert_eq!(Record::parse(&record.line()), Some(record));
        assert_eq!(
            sample(1_798_592_523, Decision::Allowed).line(),
            "2026-12-30T01:02:03Z\tallowed\tconfirm\tDB_PASS,API_TOKEN\t4242\t/usr/bin/patina\t/usr/bin/bash\n"
        );
        assert_eq!(Record::parse("garbage"), None);
        assert_eq!(
            Record::parse("2026-12-30T01:02:03Z\tallowed\tconfirm\ta\t1\tb\tc\td"),
            None
        );
        assert_eq!(
            Record::parse("2026-13-30T01:02:03Z\tallowed\tconfirm\ta\t1\tb\tc"),
            None
        );
        assert_eq!(
            Record::parse("2026-12-30T01:02:03Z\tmaybe\tconfirm\ta\t1\tb\tc"),
            None
        );
    }

    #[test]
    fn program_names_cannot_forge_lines_or_fields() {
        let record = Record {
            exe: "/tmp/evil\tallowed\nfake line".into(),
            parent: String::new(),
            names: String::new(),
            ..sample(5, Decision::DeniedUser)
        };
        let line = record.line();
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(line.matches('\t').count(), 6);
        let back = Record::parse(&line).unwrap();
        assert_eq!(back.exe, "/tmp/evil allowed fake line");
        assert_eq!(back.parent, "?");
        assert_eq!(back.decision, Decision::DeniedUser);
    }

    #[test]
    fn the_log_is_private_bounded_and_read_back() {
        let state = TempDir::new();
        let mut log = AccessLog::open(Some(&state));
        for i in 0..12_000 {
            log.push(sample(i, Decision::Allowed));
        }
        assert_eq!(log.entries().count(), KEEP);
        let file = state.join(FILE_NAME);
        let meta = std::fs::metadata(&file).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert!(meta.len() <= MAX_FILE_BYTES);
        assert!(state.join(format!("{FILE_NAME}.2")).exists());
        assert!(!state.join(format!("{FILE_NAME}.3")).exists());
        for index in 1..MAX_FILES {
            let meta = std::fs::metadata(state.join(format!("{FILE_NAME}.{index}"))).unwrap();
            assert_eq!(meta.mode() & 0o777, 0o600);
        }
        drop(log);
        let log = AccessLog::open(Some(&state));
        assert_eq!(log.entries().count(), KEEP);
        assert_eq!(log.entries().last().unwrap().time, 11_999);
        let mut log = log;
        log.clear();
        assert_eq!(log.entries().count(), 0);
        assert!(!state.join(format!("{FILE_NAME}.1")).exists());
    }

    #[test]
    fn the_shared_log_keeps_records_for_the_secrets_page() {
        // Memory only in tests (no state folder).
        clear();
        record(sample(1, Decision::DeniedUser));
        record(sample(2, Decision::Allowed));
        let recent = recent(10);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].time, 2, "newest first");
        assert_eq!(super::recent(1).len(), 1);
        clear();
        assert!(super::recent(10).is_empty());
    }

    #[test]
    fn a_link_in_place_of_the_log_is_not_followed() {
        let state = TempDir::new();
        let target = state.join("elsewhere");
        std::fs::write(&target, "").unwrap();
        std::os::unix::fs::symlink(&target, state.join(FILE_NAME)).unwrap();
        let mut log = AccessLog::open(Some(&state));
        log.push(sample(1, Decision::Allowed));
        assert_eq!(std::fs::read(&target).unwrap(), b"");
        assert_eq!(log.entries().count(), 1, "kept in memory");
    }
}
