// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI request log: one line per request (time in UTC, provider, model, classification level,
//! what for, bytes sent and received, the result), never anything of what was sent or answered.
//!
//! `$XDG_STATE_HOME/patina/ai-requests.log` (and `.1`), 256 KiB each, mode 600 in a folder of
//! mode 700, never through a symbolic link (see `logging::Rotator`). The newest [`KEEP`] entries
//! are kept in memory too, for the palette's "AI request log"; they are read back after a start.
//! Without a state folder (tests, no home) the log lives in memory only.

use std::collections::VecDeque;
use std::path::Path;

use crate::logging::Rotator;

pub const FILE_NAME: &str = "ai-requests.log";
const MAX_FILES: usize = 2;
const MAX_FILE_BYTES: u64 = 256 << 10;
/// Entries kept in memory.
pub const KEEP: usize = 500;
/// Longest provider name or model written, in characters.
const MAX_FIELD_CHARS: usize = 60;

/// One request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Unix seconds.
    pub at: u64,
    pub provider: String,
    pub model: String,
    /// The classification level of what was sent; "-" while there are no levels.
    pub level: String,
    /// `chat`, `models`, `docs`, `agent` or `embed` (see `gate::Purpose::id`).
    pub purpose: String,
    pub sent: u64,
    pub received: u64,
    /// `ok`, `refused`, `cancelled` or why it failed (see `client::AiError::id`).
    pub outcome: String,
}

/// A field as written: one line, no tabs or hidden characters, short, "-" when empty.
fn field(text: &str) -> String {
    let text = crate::cleantext::one_line_max(text, MAX_FIELD_CHARS).replace('\t', " ");
    if text.is_empty() {
        "-".to_owned()
    } else {
        text
    }
}

/// The line in the file (tab-separated).
pub fn format_line(entry: &Entry) -> String {
    [
        crate::logging::iso_time(entry.at),
        field(&entry.provider),
        field(&entry.model),
        field(&entry.level),
        field(&entry.purpose),
        entry.sent.to_string(),
        entry.received.to_string(),
        field(&entry.outcome),
    ]
    .join("\t")
}

/// A line of the file read back (`None`: not one of ours).
pub fn parse_line(line: &str) -> Option<Entry> {
    let parts: Vec<&str> = line.split('\t').collect();
    let [time, provider, model, level, purpose, sent, received, outcome] = parts[..] else {
        return None;
    };
    Some(Entry {
        at: parse_time(time)?,
        provider: field(provider),
        model: field(model),
        level: field(level),
        purpose: field(purpose),
        sent: sent.parse().ok()?,
        received: received.parse().ok()?,
        outcome: field(outcome),
    })
}

/// `2026-12-27T10:00:00Z` back to Unix seconds.
fn parse_time(text: &str) -> Option<u64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let mut date = date.split('-').map(|part| part.parse::<i64>().ok());
    let (y, m, d) = (date.next()??, date.next()??, date.next()??);
    let mut time = time.split(':').map(|part| part.parse::<u64>().ok());
    let (h, mi, s) = (time.next()??, time.next()??, time.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days)
        .ok()
        .map(|days| days * 86_400 + h * 3600 + mi * 60 + s)
}

/// The line shown in the palette's log view.
pub fn line_text(entry: &Entry) -> String {
    format!(
        "{} · {} · {} · {} · {} · ↑{} ↓{} · {}",
        crate::compare::utc_time(entry.at),
        entry.provider,
        entry.model,
        entry.level,
        entry.purpose,
        entry.sent,
        entry.received,
        entry.outcome
    )
}

/// The log: the file (if there is a state folder) and the newest entries in memory.
#[derive(Default)]
pub struct RequestLog {
    file: Option<Rotator>,
    entries: VecDeque<Entry>,
}

impl std::fmt::Debug for RequestLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestLog")
            .field("file", &self.file.is_some())
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl RequestLog {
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

    pub fn push(&mut self, entry: Entry) {
        if let Some(file) = &mut self.file {
            if let Err(err) = file.write_line(&(format_line(&entry) + "\n")) {
                log::warn!("the AI request log could not be written: {:?}", err.kind());
            }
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
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn entry(provider: &str) -> Entry {
        Entry {
            at: 1_798_369_200,
            provider: provider.into(),
            model: "llama3:8b".into(),
            level: "-".into(),
            purpose: "chat".into(),
            sent: 1234,
            received: 56,
            outcome: "ok".into(),
        }
    }

    #[test]
    fn lines_read_back_and_odd_names_are_cleaned() {
        let line = format_line(&entry("Here"));
        assert_eq!(
            line,
            "2026-12-27T11:00:00Z\tHere\tllama3:8b\t-\tchat\t1234\t56\tok"
        );
        assert_eq!(parse_line(&line), Some(entry("Here")));
        let odd = format_line(&entry("a\tb\nc\u{202e}"));
        assert_eq!(odd.matches('\t').count(), 7);
        assert_eq!(parse_line(&odd).unwrap().provider, "a b c");
        assert_eq!(parse_line("nonsense"), None);
        assert_eq!(
            parse_line("2026-13-01T00:00:00Z\ta\tb\tc\td\t1\t2\tok"),
            None
        );
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
    }

    #[test]
    fn the_log_is_private_bounded_and_survives_a_restart() {
        let dir = crate::test_dir::TempDir::new();
        let state = dir.join("state");
        let mut log = RequestLog::open(Some(&state));
        for n in 0..3 {
            log.push(entry(&format!("P{n}")));
        }
        let path = state.join(FILE_NAME);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(&state).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let again = RequestLog::open(Some(&state));
        assert_eq!(again.entries().count(), 3);
        let mut memory = RequestLog::open(None);
        for _ in 0..KEEP + 5 {
            memory.push(entry("x"));
        }
        assert_eq!(memory.entries().count(), KEEP);
    }
}
