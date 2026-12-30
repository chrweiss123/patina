// SPDX-License-Identifier: GPL-3.0-or-later
//! The evidence logs in the folder: the list (header and end of each file), reading one, and
//! the search through them. Runs in the background (the card "Evidence logs").
//!
//! Only regular files with the names Patina gives its logs are read (never a link or another
//! file), each through a handle opened without following links; reads are bounded.

use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::format::{self, Header, LogKind, Millis};

/// Bytes read from the start of a file for the list.
pub const MAX_HEAD: u64 = 4096;
/// Bytes read from the end of a file for the list.
pub const MAX_TAIL: u64 = 4096;
/// Bytes of one log that are read to open or export it (the rest is left out, `Log::cut`).
pub const MAX_READ: u64 = 64 << 20;
/// Bytes one search reads at most, over all logs.
pub const MAX_SCAN: u64 = 1 << 30;
/// Folder entries looked at.
pub const MAX_ENTRIES: usize = 100_000;
/// Logs listed at most (the newest).
pub const MAX_LISTED: usize = 2000;
/// Longest line shown for a search hit, in characters.
pub const MAX_HIT_CHARS: usize = 160;

/// One log in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub path: PathBuf,
    pub kind: LogKind,
    pub header: Header,
    /// When it ended (its last line), if it says.
    pub ended: Option<Millis>,
    pub size: u64,
    /// Last written, in milliseconds since the epoch.
    pub modified: Millis,
    /// It is being written right now.
    pub running: bool,
}

impl Summary {
    /// When it started: the header's time, else when it was written.
    pub fn started(&self) -> Millis {
        self.header.started.unwrap_or(self.modified)
    }

    /// When it ended: its end, else when it was last written.
    pub fn until(&self) -> Millis {
        self.ended.unwrap_or(self.modified).max(self.started())
    }
}

/// The folder must be a real folder of this user that others cannot write to (it is not
/// changed here). A missing folder has no logs.
pub(crate) fn check_folder(folder: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let meta = match std::fs::symlink_metadata(folder) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    let problem = if meta.file_type().is_symlink() {
        Some(crate::recorder::FolderError::Link)
    } else if !meta.is_dir() {
        Some(crate::recorder::FolderError::NotFolder)
    } else if meta.uid() != crate::shellint::effective_uid() {
        Some(crate::recorder::FolderError::NotOwned)
    } else if meta.mode() & 0o022 != 0 {
        Some(crate::recorder::FolderError::Open)
    } else {
        None
    };
    match problem {
        Some(problem) => Err(io::Error::other(problem)),
        None => Ok(true),
    }
}

/// Opens a log for reading: no link is followed, it must be a regular file, and a FIFO in its
/// place does not block.
pub fn open_log(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("not a regular file"));
    }
    Ok(file)
}

/// The logs in `folder`, newest first (at most [`MAX_LISTED`]); `running`: the files being
/// written now.
pub fn list(folder: &Path, running: &[PathBuf]) -> io::Result<Vec<Summary>> {
    if !check_folder(folder)? {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder)?.take(MAX_ENTRIES) {
        let Ok(entry) = entry else { continue };
        if !entry
            .file_name()
            .to_str()
            .is_some_and(crate::recorder::is_recording_name)
        {
            continue;
        }
        // `DirEntry::file_type` does not follow a link.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Ok(summary) = summarize(&path, running.contains(&path)) {
            found.push(summary);
        }
    }
    found.sort_by(|a, b| {
        b.started()
            .cmp(&a.started())
            .then_with(|| b.path.cmp(&a.path))
    });
    found.truncate(MAX_LISTED);
    Ok(found)
}

/// The summary of one log: its header from the first bytes, its end from the last ones.
fn summarize(path: &Path, running: bool) -> io::Result<Summary> {
    let mut file = open_log(path)?;
    let meta = file.metadata()?;
    let size = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis() as Millis);
    let mut head = Vec::new();
    (&mut file).take(MAX_HEAD).read_to_end(&mut head)?;
    let head = String::from_utf8_lossy(&head);
    let (kind, header) =
        format::parse_header(&head).ok_or_else(|| io::Error::other("not a log of Patina"))?;
    let ended = if size > MAX_TAIL {
        file.seek(SeekFrom::Start(size - MAX_TAIL))?;
        let mut tail = Vec::new();
        file.take(MAX_TAIL).read_to_end(&mut tail)?;
        format::last_stamp(&String::from_utf8_lossy(&tail))
    } else {
        format::last_stamp(&head)
    };
    Ok(Summary {
        path: path.to_owned(),
        kind,
        header,
        ended,
        size,
        modified,
        running,
    })
}

/// Reads a log (at most [`MAX_READ`] bytes: a longer one is cut at its last whole line).
pub fn read_log(path: &Path) -> io::Result<format::Log> {
    read_log_capped(path, MAX_READ)
}

fn read_log_capped(path: &Path, max: u64) -> io::Result<format::Log> {
    let file = open_log(path)?;
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    let cut = bytes.len() as u64 > max;
    if cut {
        bytes.truncate(max as usize);
        let end = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at + 1);
        bytes.truncate(end);
    }
    let mut log = format::parse(&String::from_utf8_lossy(&bytes));
    log.cut = cut;
    Ok(log)
}

/// What a search looks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// Text in commands, output and notes (case ignored).
    pub text: String,
    /// Part of a host, user or pane name the log names (case ignored).
    pub host: String,
    pub from: Option<Millis>,
    pub to: Option<Millis>,
}

impl Query {
    /// Nothing to look for in the files (the period works on the list alone).
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.host.trim().is_empty()
    }
}

/// A log the search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// Lines with the text (0 when only the host was asked for).
    pub hits: usize,
    /// The first line with the text, shortened.
    pub first: Option<String>,
}

/// The result of a search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Searched {
    pub found: Vec<Found>,
    /// It stopped after [`MAX_SCAN`] bytes.
    pub limit_reached: bool,
}

/// Whether the log's time (start to end) overlaps the period (either end open).
pub fn in_period(summary: &Summary, from: Option<Millis>, to: Option<Millis>) -> bool {
    from.is_none_or(|from| summary.until() >= from) && to.is_none_or(|to| summary.started() <= to)
}

/// Searches `logs` for `query` (the period is checked on the summaries); stops when
/// `cancel` is set or after [`MAX_SCAN`] bytes.
pub fn search(logs: &[Summary], query: &Query, cancel: &AtomicBool) -> Searched {
    search_capped(logs, query, cancel, MAX_SCAN)
}

fn search_capped(logs: &[Summary], query: &Query, cancel: &AtomicBool, max: u64) -> Searched {
    let text = query.text.trim().to_lowercase();
    let host = query.host.trim().to_lowercase();
    let mut result = Searched::default();
    let mut budget = max;
    for summary in logs {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if !in_period(summary, query.from, query.to) {
            continue;
        }
        let header_names = [
            &summary.header.host,
            &summary.header.user,
            &summary.header.pane,
        ]
        .into_iter()
        .flatten()
        .any(|name| name.to_lowercase().contains(&host));
        if text.is_empty() && host.is_empty() {
            result.found.push(Found {
                path: summary.path.clone(),
                hits: 0,
                first: None,
            });
            continue;
        }
        if text.is_empty() && header_names {
            result.found.push(Found {
                path: summary.path.clone(),
                hits: 0,
                first: None,
            });
            continue;
        }
        let Ok(file) = open_log(&summary.path) else {
            continue;
        };
        let mut reader = BufReader::new(file.take(budget));
        let mut host_seen = host.is_empty() || header_names;
        let mut hits = 0;
        let mut first = None;
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(read) => budget = budget.saturating_sub(read as u64),
            }
            let text_line = String::from_utf8_lossy(&line);
            let text_line = text_line.trim_end_matches(['\n', '\r']);
            if text_line.starts_with('#') {
                continue;
            }
            let content = record_text(summary.kind, text_line);
            if !host_seen {
                if let Some(value) = content.strip_prefix("@ ") {
                    host_seen = value.to_lowercase().contains(&host);
                }
            }
            if !text.is_empty() && content.to_lowercase().contains(&text) {
                hits += 1;
                if first.is_none() {
                    first = Some(crate::cleantext::ellipsize(content, MAX_HIT_CHARS).0);
                }
            }
            if cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        if budget == 0 {
            result.limit_reached = true;
        }
        if host_seen && (text.is_empty() || hits > 0) {
            result.found.push(Found {
                path: summary.path.clone(),
                hits,
                first,
            });
        }
        if budget == 0 {
            break;
        }
    }
    result
}

/// The part of a line the search looks at: the kind and text of a record (an older log's
/// lines are all text).
fn record_text(kind: LogKind, line: &str) -> &str {
    match kind {
        LogKind::Legacy => line,
        LogKind::Evidence => match line.get(24..) {
            Some(rest) if format::parse_stamp(&line[..24]).is_some() => rest.trim_start(),
            _ => line,
        },
    }
}

/// A day typed into the period fields: `YYYY-MM-DD` (from its start, or to its end with
/// `end_of_day`) or `YYYY-MM-DD HH:MM`, in UTC.
pub fn parse_day(text: &str, end_of_day: bool) -> Option<Millis> {
    let text = text.trim();
    let (day, time) = match text.split_once(' ') {
        Some((day, time)) => (day, Some(time.trim())),
        None => (text, None),
    };
    let (hour, minute, second, millis) = match time {
        None if end_of_day => ("23", "59", "59", "999"),
        None => ("00", "00", "00", "000"),
        Some(time) => {
            let (hour, minute) = time.split_once(':')?;
            if hour.len() != 2 || minute.len() != 2 {
                return None;
            }
            (
                hour,
                minute,
                if end_of_day { "59" } else { "00" },
                if end_of_day { "999" } else { "000" },
            )
        }
    };
    format::parse_stamp(&format!("{day}T{hour}:{minute}:{second}.{millis}Z"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::modules::case::evidence::format::{Header, Log, Record};
    use crate::test_dir::TempDir;

    /// 2026-12-25T10:00:01.123Z
    const AT: Millis = 1_798_192_801_123;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn evidence(started: Millis, pane: &str, host: &str, records: Vec<Record>) -> String {
        format::serialize(&Log {
            kind: LogKind::Evidence,
            header: Header {
                started: Some(started),
                pane: Some(pane.into()),
                host: Some(host.into()),
                user: None,
                patina: Some("0.13.0".into()),
            },
            records,
            ended: Some(started + 60_000),
            skipped: 0,
            cut: false,
        })
    }

    const LEGACY: &str = "# Patina output log\n# Pane: build\n# Started: 2026-12-23T05:26:40+01:00\n# Patina 0.12.0\n\nmake all\n# Recording ended 2026-12-23T05:30:00+01:00\n";

    struct Folder {
        _dir: TempDir,
        path: PathBuf,
        web: PathBuf,
        db: PathBuf,
        build: PathBuf,
    }

    fn folder() -> Folder {
        let dir = TempDir::sub("logs");
        let path = dir.path().to_owned();
        let web = write(
            &path,
            "web-1-20261225-100001.log",
            &evidence(
                AT,
                "web-1",
                "db-live-1",
                vec![
                    Record::Command {
                        at: AT + 1,
                        text: "ls".into(),
                    },
                    Record::Output {
                        at: AT + 2,
                        text: "SECRET-file".into(),
                    },
                    Record::Output {
                        at: AT + 3,
                        text: "secret-other".into(),
                    },
                ],
            ),
        );
        let db = write(
            &path,
            "db-20261224-100001.log",
            &evidence(
                AT - 86_400_000,
                "db",
                "jump-1",
                vec![Record::Context {
                    at: AT - 86_000_000,
                    key: format::ContextKey::Host,
                    value: "db-live-2".into(),
                }],
            ),
        );
        let build = write(&path, "build-20261223-042640.log", LEGACY);
        // Not listed: another name, a link, a file that is no log of Patina, a folder.
        write(&path, "notes.txt", LEGACY);
        std::os::unix::fs::symlink(&web, path.join("link-20261226-100000.log")).unwrap();
        write(&path, "other-20261222-100000.log", "hello\n");
        std::fs::create_dir(path.join("dir-20261221-100000.log")).unwrap();
        Folder {
            _dir: dir,
            path,
            web,
            db,
            build,
        }
    }

    #[test]
    fn the_list_holds_the_logs_of_patina_newest_first() {
        let folder = folder();
        let logs = list(&folder.path, std::slice::from_ref(&folder.web)).unwrap();
        let paths: Vec<&Path> = logs.iter().map(|log| log.path.as_path()).collect();
        assert_eq!(
            paths,
            [
                folder.web.as_path(),
                folder.db.as_path(),
                folder.build.as_path()
            ]
        );
        assert!(logs[0].running && !logs[1].running);
        assert_eq!(logs[0].kind, LogKind::Evidence);
        assert_eq!(logs[0].header.host.as_deref(), Some("db-live-1"));
        assert_eq!(logs[0].ended, Some(AT + 60_000));
        assert_eq!((logs[0].started(), logs[0].until()), (AT, AT + 60_000));
        assert_eq!(logs[2].kind, LogKind::Legacy);
        assert_eq!(logs[2].header.pane.as_deref(), Some("build"));
        assert_eq!(
            logs[2].ended,
            format::parse_stamp("2026-12-23T04:30:00.000Z")
        );
        // A missing folder has no logs; a folder others can write to or a link is refused.
        assert!(list(&folder.path.join("missing"), &[]).unwrap().is_empty());
        let link = folder.path.with_extension("link");
        std::os::unix::fs::symlink(&folder.path, &link).unwrap();
        assert!(list(&link, &[]).is_err());
        std::fs::remove_file(&link).unwrap();
        std::fs::set_permissions(&folder.path, std::fs::Permissions::from_mode(0o770)).unwrap();
        let err = list(&folder.path, &[]).unwrap_err();
        assert_eq!(
            crate::recorder::reason_of(&err),
            "other users can write to the recording folder"
        );
        std::fs::set_permissions(&folder.path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn the_end_of_a_long_log_is_read_from_its_last_bytes() {
        let folder = folder();
        let records = (0..400)
            .map(|index| Record::Output {
                at: AT + index,
                text: format!("line {index}"),
            })
            .collect();
        let mut text = evidence(AT, "long", "h", records);
        // Still running: no end line, the last record's time counts.
        text = text.replace("# Ended: 2026-12-25T10:01:01.123Z\n", "");
        assert!(text.len() as u64 > MAX_TAIL);
        let path = write(&folder.path, "long-20261225-100001.log", &text);
        let summary = summarize(&path, false).unwrap();
        assert_eq!(summary.ended, Some(AT + 399));
        assert_eq!(summary.size, text.len() as u64);
    }

    #[test]
    fn a_log_is_read_whole_or_up_to_the_limit_and_never_through_a_link() {
        let folder = folder();
        let log = read_log(&folder.web).unwrap();
        assert_eq!(log.records.len(), 3);
        assert!(!log.cut);
        let size = std::fs::metadata(&folder.web).unwrap().len();
        let log = read_log_capped(&folder.web, size - 45).unwrap();
        assert!(log.cut);
        assert_eq!(log.records.len(), 2, "{log:?}");
        assert!(read_log(&folder.path.join("link-20261226-100000.log")).is_err());
        assert!(read_log(&folder.path.join("dir-20261221-100000.log")).is_err());
        let legacy = read_log(&folder.build).unwrap();
        assert_eq!(legacy.kind, LogKind::Legacy);
    }

    fn query(text: &str, host: &str) -> Query {
        Query {
            text: text.into(),
            host: host.into(),
            from: None,
            to: None,
        }
    }

    #[test]
    fn the_search_finds_text_and_hosts_in_the_logs() {
        let folder = folder();
        let logs = list(&folder.path, &[]).unwrap();
        let go = AtomicBool::new(false);
        let found = search(&logs, &query(" secret ", ""), &go);
        assert!(!found.limit_reached);
        assert_eq!(found.found.len(), 1);
        assert_eq!(found.found[0].path, folder.web);
        assert_eq!(found.found[0].hits, 2);
        assert_eq!(found.found[0].first.as_deref(), Some("| SECRET-file"));
        // Hosts: of the header (host, pane), or of a context record.
        let paths = |found: Searched| -> Vec<PathBuf> {
            found.found.into_iter().map(|found| found.path).collect()
        };
        assert_eq!(
            paths(search(&logs, &query("", "DB-LIVE-1"), &go)),
            std::slice::from_ref(&folder.web)
        );
        assert_eq!(
            paths(search(&logs, &query("", "live-2"), &go)),
            std::slice::from_ref(&folder.db)
        );
        assert_eq!(
            paths(search(&logs, &query("", "build"), &go)),
            std::slice::from_ref(&folder.build)
        );
        assert_eq!(
            paths(search(&logs, &query("make", ""), &go)),
            std::slice::from_ref(&folder.build)
        );
        assert!(paths(search(&logs, &query("secret", "jump"), &go)).is_empty());
        // Only the period's logs.
        let mut later = query("", "live");
        later.from = Some(AT + 120_000);
        assert!(paths(search(&logs, &later, &go)).is_empty());
        let mut earlier = query("", "live");
        earlier.to = Some(AT - 1);
        assert_eq!(
            paths(search(&logs, &earlier, &go)),
            std::slice::from_ref(&folder.db)
        );
        // Stopped, or out of bytes.
        assert!(search(&logs, &query("e", ""), &AtomicBool::new(true))
            .found
            .is_empty());
        let capped = search_capped(&logs, &query("zzz", ""), &go, 100);
        assert!(capped.limit_reached);
        assert!(query("  ", " ").is_empty() && !query("a", "").is_empty());
    }

    #[test]
    fn days_are_typed_in_utc() {
        assert_eq!(
            parse_day("2026-12-25", false),
            format::parse_stamp("2026-12-25T00:00:00.000Z")
        );
        assert_eq!(
            parse_day(" 2026-12-25 ", true),
            format::parse_stamp("2026-12-25T23:59:59.999Z")
        );
        assert_eq!(
            parse_day("2026-12-25 10:30", false),
            format::parse_stamp("2026-12-25T10:30:00.000Z")
        );
        assert_eq!(
            parse_day("2026-12-25 10:30", true),
            format::parse_stamp("2026-12-25T10:30:59.999Z")
        );
        for bad in [
            "",
            "2026-13-01",
            "25.12.2026",
            "2026-12-25 1:30",
            "2026-12-25 25:00",
        ] {
            assert_eq!(parse_day(bad, false), None, "{bad}");
        }
    }
}
