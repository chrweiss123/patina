// SPDX-License-Identifier: GPL-3.0-or-later
//! The file format "Patina evidence log 1": UTF-8 text, one record per line.
//!
//! ```text
//! # Patina evidence log 1
//! # Started: 2026-12-25T09:59:58.000Z
//! # Pane: web-1
//! # Host: db-live-1.example.com
//! # User: root
//! # Patina: 0.13.0
//! 2026-12-25T10:00:01.123Z $ ls -la /etc
//! 2026-12-25T10:00:01.130Z | total 120
//! 2026-12-25T10:00:01.300Z = 0 177
//! 2026-12-25T10:00:09.500Z @ host db-live-2
//! 2026-12-25T10:00:15.000Z ! input at a password prompt not recorded
//! # Ended: 2026-12-25T10:01:00.000Z
//! ```
//!
//! A record is `<stamp> <kind>[ <text>]`; the stamp is UTC with milliseconds (24 characters).
//! Kinds: `$` command (first line), `>` further line of the same command, `|` output line,
//! `+` continuation of a very long output line, `=` end (`<exit|-> <milliseconds|->`),
//! `@` context (`host`, `user` or `pane` and the value), `!` note. Texts never hold control
//! characters other than tab, nor characters that reorder text. The writer is strict; the
//! reader is lenient, and also reads the plain logs of "Record output" (before 0.13).

use super::Context;

/// The first line of every evidence log.
pub const MAGIC: &str = "# Patina evidence log 1";
/// The note written once per switch to a full-screen program.
pub const NOTE_FULL_SCREEN: &str = "full-screen program: output not recorded";
/// The note written where the input after a password prompt was left out.
pub const NOTE_SECRET: &str = "input at a password prompt not recorded";
/// The note written when the recording ended on its own; the reason follows.
pub const NOTE_STOPPED: &str = "stopped early: ";

/// Milliseconds since the epoch (UTC).
pub type Millis = u64;

/// `2026-12-25T10:00:01.123Z`: the UTC stamp of a record.
pub fn stamp(ms: Millis) -> String {
    let (year, month, day, hour, minute, second) = crate::clock::civil(ms / 1000);
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{:03}Z",
        ms % 1000
    )
}

/// What an `@` record names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextKey {
    Host,
    User,
    Pane,
}

impl ContextKey {
    /// The word in the file.
    pub fn word(self) -> &'static str {
        match self {
            ContextKey::Host => "host",
            ContextKey::User => "user",
            ContextKey::Pane => "pane",
        }
    }
}

/// One record of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// A command started; its text may hold line breaks (written as `$` and `>` lines).
    Command { at: Millis, text: String },
    /// A line of output.
    Output { at: Millis, text: String },
    /// More of the previous output line (it was longer than the line limit).
    More { at: Millis, text: String },
    /// The command ended: exit code and duration, where known.
    End {
        at: Millis,
        exit: Option<i32>,
        millis: Option<u64>,
    },
    /// The host, user or pane changed.
    Context {
        at: Millis,
        key: ContextKey,
        value: String,
    },
    /// Something the reader should know (fixed English texts).
    Note { at: Millis, text: String },
}

impl Record {
    /// When the record happened.
    pub fn at(&self) -> Millis {
        match self {
            Record::Command { at, .. }
            | Record::Output { at, .. }
            | Record::More { at, .. }
            | Record::End { at, .. }
            | Record::Context { at, .. }
            | Record::Note { at, .. } => *at,
        }
    }
}

/// The lines at the top of a log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub started: Option<Millis>,
    pub pane: Option<String>,
    pub host: Option<String>,
    pub user: Option<String>,
    pub patina: Option<String>,
}

impl Header {
    /// A header for a recording that starts now (`started`) in `context`, by this Patina.
    pub fn new(started: Millis, context: &Context) -> Header {
        Header {
            started: Some(started),
            pane: context.pane.clone(),
            host: context.host.clone(),
            user: context.user.clone(),
            patina: Some(env!("CARGO_PKG_VERSION").to_owned()),
        }
    }

    /// The context the header names.
    pub fn context(&self) -> Context {
        Context {
            pane: self.pane.clone(),
            host: self.host.clone(),
            user: self.user.clone(),
        }
        .cleaned()
    }
}

/// Text as it may stand in a record: no control characters except tab, nothing that reorders
/// text, no line breaks.
pub fn clean_text(text: &str) -> String {
    text.chars()
        .filter(|c| *c == '\t' || !(c.is_control() || crate::cleantext::is_bidi_control(*c)))
        .collect()
}

/// [`MAGIC`] and the header's key lines (missing values are left out).
pub fn header_text(header: &Header) -> String {
    let mut out = String::from(MAGIC);
    out.push('\n');
    let mut key = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            out += "# ";
            out += name;
            out += ": ";
            out += &value;
            out.push('\n');
        }
    };
    key("Started", header.started.map(stamp));
    let clean = |value: &Option<String>| value.as_deref().and_then(super::clean_value);
    key("Pane", clean(&header.pane));
    key("Host", clean(&header.host));
    key("User", clean(&header.user));
    key("Patina", clean(&header.patina));
    out
}

/// One line of a record.
fn line(out: &mut String, at: Millis, kind: char, text: &str) {
    *out += &stamp(at);
    out.push(' ');
    out.push(kind);
    let text = clean_text(text);
    if !text.is_empty() {
        out.push(' ');
        *out += &text;
    }
    out.push('\n');
}

/// Appends the line (or lines) of `record` to `out`, each with its line end.
pub fn write_record(record: &Record, out: &mut String) {
    match record {
        Record::Command { at, text } => {
            for (index, part) in text.split('\n').enumerate() {
                line(out, *at, if index == 0 { '$' } else { '>' }, part);
            }
        }
        Record::Output { at, text } => line(out, *at, '|', text),
        Record::More { at, text } => line(out, *at, '+', text),
        Record::End { at, exit, millis } => {
            let exit = exit.map_or_else(|| "-".to_owned(), |code| code.to_string());
            let millis = millis.map_or_else(|| "-".to_owned(), |ms| ms.to_string());
            line(out, *at, '=', &format!("{exit} {millis}"));
        }
        Record::Context { at, key, value } => line(
            out,
            *at,
            '@',
            &format!("{} {}", key.word(), crate::cleantext::one_line(value)),
        ),
        Record::Note { at, text } => line(out, *at, '!', text),
    }
}

/// `# Ended: <stamp>` with its line end.
pub fn footer_text(ended: Millis) -> String {
    format!("# Ended: {}\n", stamp(ended))
}

/// The first line of a log written by Patina before 0.13 ("Record output": plain text).
pub const LEGACY_MAGIC: &str = "# Patina output log";
/// Longest record text the reader keeps (a longer one is cut).
pub const MAX_RECORD_TEXT: usize = 16 << 10;

/// Which format a log file has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    /// "Patina evidence log 1" (from 0.13 on).
    Evidence,
    /// The plain text of "Record output" (before 0.13): lines without times.
    Legacy,
}

/// A log as read: its header, records and end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Log {
    pub kind: LogKind,
    pub header: Header,
    pub records: Vec<Record>,
    pub ended: Option<Millis>,
    /// Lines that are no record (an older or damaged file).
    pub skipped: usize,
    /// Only the start of the file was read (it is too big).
    pub cut: bool,
}

/// `2026-12-25T10:00:01.123Z` back to milliseconds: exactly that shape, a valid date.
pub fn parse_stamp(text: &str) -> Option<Millis> {
    if text.len() != 24 || !fits_shape(text, b"0000-00-00T00:00:00.000Z") {
        return None;
    }
    let seconds = civil_seconds(text)?;
    Some(seconds * 1000 + number(&text[20..23]))
}

/// `2026-12-25T10:59:58+01:00` (the times of the older logs) in milliseconds (UTC); also
/// `2026-12-25T09:59:58Z` (UTC, the times of Patina 0.6 and 0.7).
fn parse_offset_stamp(text: &str) -> Option<Millis> {
    if text.len() == 20 && fits_shape(text, b"0000-00-00T00:00:00Z") {
        return Some(civil_seconds(text)? * 1000);
    }
    if text.len() != 25 || !fits_shape(text, b"0000-00-00T00:00:00+00:00") {
        return None;
    }
    let sign = text.as_bytes()[19];
    if sign != b'+' && sign != b'-' {
        return None;
    }
    let local = civil_seconds(text)?;
    let offset = number(&text[20..22]) * 3600 + number(&text[23..25]) * 60;
    let utc = if sign == b'+' {
        local.checked_sub(offset)?
    } else {
        local + offset
    };
    Some(utc * 1000)
}

/// Whether `text` has the shape of `shape`: `0` stands for a digit, `+` for `+` or `-`.
fn fits_shape(text: &str, shape: &[u8]) -> bool {
    text.len() == shape.len()
        && text.bytes().zip(shape).all(|(byte, want)| match want {
            b'0' => byte.is_ascii_digit(),
            b'+' => byte == b'+' || byte == b'-',
            other => byte == *other,
        })
}

/// The digits of `text` as a number (the caller checked they are digits).
fn number(text: &str) -> u64 {
    text.bytes()
        .fold(0, |acc, b| acc * 10 + u64::from(b.wrapping_sub(b'0')))
}

/// Seconds since the epoch of the `YYYY-MM-DDTHH:MM:SS` at the start of `text`; `None` for a
/// date or time that does not exist.
fn civil_seconds(text: &str) -> Option<u64> {
    let (year, month, day) = (
        number(&text[0..4]),
        number(&text[5..7]),
        number(&text[8..10]),
    );
    let (hour, minute, second) = (
        number(&text[11..13]),
        number(&text[14..16]),
        number(&text[17..19]),
    );
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if day == 0 || day > days || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    crate::clock::unix_from_civil(year, month, day, hour, minute, second)
}

/// The text of a record as the reader keeps it: cleaned as the writer cleans it (a file
/// changed by hand may hold anything), at most [`MAX_RECORD_TEXT`] bytes.
fn kept(text: &str) -> String {
    crate::cleantext::cut_bytes(&clean_text(text), MAX_RECORD_TEXT).to_owned()
}

/// One record line (`<stamp> <kind>[ <text>]`), or `None` if it is none. A `>` line comes
/// back as a command line to be joined to the one before.
fn parse_record(line: &str) -> Option<(Record, bool)> {
    let stamp = line.get(..24)?;
    let at = parse_stamp(stamp)?;
    let rest = line.get(24..)?.strip_prefix(' ')?;
    let mut chars = rest.chars();
    let kind = chars.next()?;
    let text = chars.as_str();
    let text = match text.strip_prefix(' ') {
        Some(text) => text,
        None if text.is_empty() => "",
        None => return None,
    };
    let record = match kind {
        '$' => Record::Command {
            at,
            text: kept(text),
        },
        '>' => {
            return Some((
                Record::Command {
                    at,
                    text: kept(text),
                },
                true,
            ))
        }
        '|' => Record::Output {
            at,
            text: kept(text),
        },
        '+' => Record::More {
            at,
            text: kept(text),
        },
        '!' => Record::Note {
            at,
            text: kept(text),
        },
        '=' => {
            let (exit, millis) = text.split_once(' ')?;
            let exit = match exit {
                "-" => None,
                code => Some(code.parse().ok()?),
            };
            let millis = match millis {
                "-" => None,
                ms => Some(ms.parse().ok()?),
            };
            Record::End { at, exit, millis }
        }
        '@' => {
            let (word, value) = text.split_once(' ')?;
            let key = match word {
                "host" => ContextKey::Host,
                "user" => ContextKey::User,
                "pane" => ContextKey::Pane,
                _ => return None,
            };
            // Cleaned as the framer cleans a context value; an empty one is no record.
            let value = super::clean_value(value)?;
            Record::Context { at, key, value }
        }
        _ => return None,
    };
    Some((record, false))
}

/// Reads a log (leniently: lines that are no record are counted in `skipped`). A file that
/// starts with [`LEGACY_MAGIC`] is an older log: its lines become output without times.
pub fn parse(text: &str) -> Log {
    let mut lines = text.lines();
    let first = lines.clone().next().unwrap_or("");
    if first == LEGACY_MAGIC {
        return parse_legacy(text);
    }
    let mut log = Log {
        kind: LogKind::Evidence,
        header: Header::default(),
        records: Vec::new(),
        ended: None,
        skipped: 0,
        cut: false,
    };
    if first == MAGIC {
        lines.next();
    }
    let mut in_header = true;
    for line in lines {
        if let Some(ended) = line.strip_prefix("# Ended: ") {
            log.ended = parse_stamp(ended);
            continue;
        }
        if in_header && line.starts_with("# ") {
            parse_header_line(line, &mut log.header);
            continue;
        }
        in_header = false;
        match parse_record(line) {
            Some((Record::Command { text: more, .. }, true)) => match log.records.last_mut() {
                Some(Record::Command { text, .. }) if text.len() < MAX_RECORD_TEXT => {
                    text.push('\n');
                    *text += &more;
                }
                _ => log.skipped += 1,
            },
            Some((record, _)) => log.records.push(record),
            None if line.is_empty() => {}
            None => log.skipped += 1,
        }
    }
    log
}

/// `# Key: value` of an evidence log's header.
fn parse_header_line(line: &str, header: &mut Header) {
    let Some((key, value)) = line[2..].split_once(": ") else {
        return;
    };
    let value = super::clean_value(value);
    match key {
        "Started" => header.started = value.as_deref().and_then(parse_stamp),
        "Pane" => header.pane = value,
        "Host" => header.host = value,
        "User" => header.user = value,
        "Patina" => header.patina = value,
        _ => {}
    }
}

/// An older log: its header (`# Pane:`, `# Host:`, `# Started:` with an offset, `# Patina x`),
/// then plain output lines, then `# Recording ended <time>`.
fn parse_legacy(text: &str) -> Log {
    let mut log = Log {
        kind: LogKind::Legacy,
        header: Header::default(),
        records: Vec::new(),
        ended: None,
        skipped: 0,
        cut: false,
    };
    let mut lines = text.lines().skip(1).peekable();
    while let Some(line) = lines.next_if(|line| line.starts_with("# ")) {
        let rest = &line[2..];
        if let Some(version) = rest.strip_prefix("Patina ") {
            log.header.patina = super::clean_value(version);
        } else if let Some((key, value)) = rest.split_once(": ") {
            let value = super::clean_value(value);
            match key {
                "Pane" => log.header.pane = value.filter(|name| name != "(unnamed)"),
                "Host" => log.header.host = value,
                "Started" => log.header.started = value.as_deref().and_then(parse_offset_stamp),
                _ => {}
            }
        }
    }
    // The empty line after the header.
    let _ = lines.next_if(|line| line.is_empty());
    let at = log.header.started.unwrap_or(0);
    for line in lines {
        if let Some(ended) = line.strip_prefix("# Recording ended ") {
            log.ended = parse_offset_stamp(ended);
            continue;
        }
        if let Some(reason) = line.strip_prefix("# Recording stopped early: ") {
            log.records.push(Record::Note {
                at,
                text: kept(&(NOTE_STOPPED.to_owned() + reason)),
            });
            continue;
        }
        log.records.push(Record::Output {
            at,
            text: kept(line),
        });
    }
    log
}

/// The header of a log from its first bytes (the list reads at most a few KiB); `None` if
/// it is no log of Patina.
pub fn parse_header(head: &str) -> Option<(LogKind, Header)> {
    let first = head.lines().next()?;
    if first == LEGACY_MAGIC {
        let log = parse_legacy(head);
        return Some((LogKind::Legacy, log.header));
    }
    if first != MAGIC {
        return None;
    }
    let mut header = Header::default();
    for line in head
        .lines()
        .skip(1)
        .take_while(|line| line.starts_with("# "))
    {
        parse_header_line(line, &mut header);
    }
    Some((LogKind::Evidence, header))
}

/// When a log ended, from its last bytes: its `# Ended:` (or `# Recording ended`) line, else
/// the stamp of its last record.
pub fn last_stamp(tail: &str) -> Option<Millis> {
    tail.lines().rev().find_map(|line| {
        if let Some(ended) = line.strip_prefix("# Ended: ") {
            return parse_stamp(ended);
        }
        if let Some(ended) = line.strip_prefix("# Recording ended ") {
            return parse_offset_stamp(ended);
        }
        line.get(..24).and_then(parse_stamp)
    })
}

/// The log as written (evidence logs; header, records and end): for the tests and the fuzz
/// targets (the writer writes record by record).
#[cfg(any(test, fuzzing))]
pub fn serialize(log: &Log) -> String {
    let mut out = header_text(&log.header);
    for record in &log.records {
        write_record(record, &mut out);
    }
    if let Some(ended) = log.ended {
        out += &footer_text(ended);
    }
    out
}

/// A piece of a log as the export offers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A command: from its `$` to its `=` (or to the next command or the end).
    Block {
        records: std::ops::Range<usize>,
        at: Millis,
        command: String,
        exit: Option<i32>,
        millis: Option<u64>,
    },
    /// Output between commands (or of a log without shell integration).
    Loose {
        records: std::ops::Range<usize>,
        lines: usize,
    },
}

impl Part {
    /// The records of the part (indices into `Log::records`).
    pub fn records(&self) -> std::ops::Range<usize> {
        match self {
            Part::Block { records, .. } | Part::Loose { records, .. } => records.clone(),
        }
    }
}

/// The commands and the output between them; context records and notes belong to the part
/// they are in.
pub fn parts(log: &Log) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut loose_start: Option<usize> = None;
    let mut index = 0;
    let records = &log.records;
    let close_loose = |parts: &mut Vec<Part>, start: Option<usize>, end: usize| {
        if let Some(start) = start {
            let lines = records[start..end]
                .iter()
                .filter(|record| matches!(record, Record::Output { .. }))
                .count();
            parts.push(Part::Loose {
                records: start..end,
                lines,
            });
        }
    };
    while index < records.len() {
        if let Record::Command { at, text } = &records[index] {
            close_loose(&mut parts, loose_start.take(), index);
            let start = index;
            index += 1;
            let (mut exit, mut millis) = (None, None);
            while index < records.len() {
                match &records[index] {
                    Record::Command { .. } => break,
                    Record::End {
                        exit: code,
                        millis: ms,
                        ..
                    } => {
                        exit = *code;
                        millis = *ms;
                        index += 1;
                        break;
                    }
                    _ => index += 1,
                }
            }
            parts.push(Part::Block {
                records: start..index,
                at: *at,
                command: text.clone(),
                exit,
                millis,
            });
        } else {
            if loose_start.is_none() {
                loose_start = Some(index);
            }
            index += 1;
        }
    }
    close_loose(&mut parts, loose_start, records.len());
    parts
}

/// The hosts and users a log names (its header and its context records), each once, in order.
pub fn hosts_and_users(log: &Log) -> (Vec<String>, Vec<String>) {
    let mut hosts: Vec<String> = Vec::new();
    let mut users: Vec<String> = Vec::new();
    let add = |list: &mut Vec<String>, value: &str| {
        if !value.is_empty() && !list.iter().any(|known| known == value) {
            list.push(value.to_owned());
        }
    };
    if let Some(host) = &log.header.host {
        add(&mut hosts, host);
    }
    if let Some(user) = &log.header.user {
        add(&mut users, user);
    }
    for record in &log.records {
        if let Record::Context { key, value, .. } = record {
            match key {
                ContextKey::Host => add(&mut hosts, value),
                ContextKey::User => add(&mut users, value),
                ContextKey::Pane => {}
            }
        }
    }
    (hosts, users)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-25T10:00:01.123Z
    const AT: Millis = 1_798_192_801_123;

    fn written(record: Record) -> String {
        let mut out = String::new();
        write_record(&record, &mut out);
        out
    }

    #[test]
    fn stamps_are_utc_with_milliseconds() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(stamp(AT), "2026-12-25T10:00:01.123Z");
        // A leap day and the last millisecond of a day.
        let leap = crate::clock::unix_from_civil(2028, 2, 29, 23, 59, 59).unwrap();
        assert_eq!(stamp(leap * 1000 + 999), "2028-02-29T23:59:59.999Z");
        assert_eq!(stamp(AT).len(), 24);
    }

    #[test]
    fn every_record_kind_is_one_line_or_more() {
        assert_eq!(
            written(Record::Command {
                at: AT,
                text: "ls -la /etc".into()
            }),
            "2026-12-25T10:00:01.123Z $ ls -la /etc\n"
        );
        assert_eq!(
            written(Record::Command {
                at: AT,
                text: "for i in 1 2; do\necho $i; done".into()
            }),
            "2026-12-25T10:00:01.123Z $ for i in 1 2; do\n2026-12-25T10:00:01.123Z > echo $i; done\n"
        );
        assert_eq!(
            written(Record::Output {
                at: AT,
                text: "total 120".into()
            }),
            "2026-12-25T10:00:01.123Z | total 120\n"
        );
        // An empty text writes no trailing blank.
        assert_eq!(
            written(Record::Output {
                at: AT,
                text: String::new()
            }),
            "2026-12-25T10:00:01.123Z |\n"
        );
        assert_eq!(
            written(Record::More {
                at: AT,
                text: "rest".into()
            }),
            "2026-12-25T10:00:01.123Z + rest\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: Some(0),
                millis: Some(177)
            }),
            "2026-12-25T10:00:01.123Z = 0 177\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: None,
                millis: None
            }),
            "2026-12-25T10:00:01.123Z = - -\n"
        );
        assert_eq!(
            written(Record::End {
                at: AT,
                exit: Some(-1),
                millis: Some(5)
            }),
            "2026-12-25T10:00:01.123Z = -1 5\n"
        );
        assert_eq!(
            written(Record::Context {
                at: AT,
                key: ContextKey::Host,
                value: "db-live-2".into()
            }),
            "2026-12-25T10:00:01.123Z @ host db-live-2\n"
        );
        assert_eq!(
            written(Record::Note {
                at: AT,
                text: NOTE_SECRET.into()
            }),
            "2026-12-25T10:00:01.123Z ! input at a password prompt not recorded\n"
        );
    }

    #[test]
    fn texts_never_carry_controls_or_line_breaks() {
        let text = written(Record::Output {
            at: AT,
            text: "a\rb\u{1b}[31mc\td\u{202e}e\u{85}f".into(),
        });
        assert_eq!(text, "2026-12-25T10:00:01.123Z | ab[31mc\tdef\n");
        let text = written(Record::Context {
            at: AT,
            key: ContextKey::User,
            value: "ro\not".into(),
        });
        assert_eq!(text, "2026-12-25T10:00:01.123Z @ user ro ot\n");
        assert_eq!(text.lines().count(), 1);
    }

    #[test]
    fn the_header_names_what_is_known_and_the_footer_the_end() {
        let header = Header {
            started: Some(AT),
            pane: Some("web-1".into()),
            host: Some("db-live-1\n\u{202e}x".into()),
            user: None,
            patina: Some("0.13.0".into()),
        };
        assert_eq!(
            header_text(&header),
            "# Patina evidence log 1\n# Started: 2026-12-25T10:00:01.123Z\n# Pane: web-1\n# Host: db-live-1 x\n# Patina: 0.13.0\n"
        );
        assert_eq!(header_text(&Header::default()), "# Patina evidence log 1\n");
        assert_eq!(footer_text(AT), "# Ended: 2026-12-25T10:00:01.123Z\n");
        let context = Context {
            pane: Some("p".into()),
            host: Some("h".into()),
            user: Some("u".into()),
        };
        let header = Header::new(AT, &context);
        assert_eq!(header.context(), context);
        assert_eq!(header.patina.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert_eq!(
            Record::Note {
                at: 7,
                text: String::new()
            }
            .at(),
            7
        );
    }

    fn sample() -> Log {
        Log {
            kind: LogKind::Evidence,
            header: Header {
                started: Some(AT - 3_123),
                pane: Some("web-1".into()),
                host: Some("db-live-1".into()),
                user: Some("root".into()),
                patina: Some("0.13.0".into()),
            },
            records: vec![
                Record::Output {
                    at: AT - 1000,
                    text: "Welcome".into(),
                },
                Record::Command {
                    at: AT,
                    text: "for i in 1 2\ndo echo $i; done".into(),
                },
                Record::Output {
                    at: AT + 7,
                    text: "1".into(),
                },
                Record::More {
                    at: AT + 7,
                    text: "more".into(),
                },
                Record::End {
                    at: AT + 177,
                    exit: Some(0),
                    millis: Some(177),
                },
                Record::Context {
                    at: AT + 500,
                    key: ContextKey::Host,
                    value: "db-live-2".into(),
                },
                Record::Note {
                    at: AT + 600,
                    text: NOTE_SECRET.into(),
                },
                Record::Command {
                    at: AT + 700,
                    text: "sleep 9".into(),
                },
                Record::Context {
                    at: AT + 800,
                    key: ContextKey::User,
                    value: "admin".into(),
                },
            ],
            ended: Some(AT + 60_000),
            skipped: 0,
            cut: false,
        }
    }

    #[test]
    fn a_log_reads_back_as_written() {
        let log = sample();
        let text = serialize(&log);
        assert!(text.starts_with("# Patina evidence log 1\n# Started: 2026-12-25T09:59:58.000Z\n"));
        assert!(
            text.contains("2026-12-25T10:00:01.123Z > do echo $i; done\n"),
            "{text}"
        );
        assert_eq!(parse(&text), log);
        // Lines from elsewhere are counted, not taken; an empty line is nothing.
        let damaged = text.replace(
            "| 1\n",
            "| 1\nnot a record\n2026-13-01T00:00:00.000Z | x\n\n",
        );
        let read = parse(&damaged);
        assert_eq!(read.skipped, 2);
        assert_eq!(read.records, log.records);
        // A `>` line without a command before it is no record.
        assert_eq!(parse("2026-12-25T10:00:01.123Z > x\n").skipped, 1);
        assert_eq!(
            parse_header(&text),
            Some((LogKind::Evidence, log.header.clone()))
        );
        assert_eq!(parse_header("hello\n"), None);
        assert_eq!(last_stamp(&text), Some(AT + 60_000));
        let unended = text.replace("# Ended: 2026-12-25T10:01:01.123Z\n", "");
        assert_eq!(last_stamp(&unended), Some(AT + 800));
        assert_eq!(parse(&unended).ended, None);
    }

    #[test]
    fn only_valid_stamps_and_records_are_read() {
        assert_eq!(parse_stamp("2026-12-25T10:00:01.123Z"), Some(AT));
        assert_eq!(parse_stamp("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(
            parse_stamp("2024-02-29T23:59:59.999Z"),
            Some(1_709_251_199_999)
        );
        for bad in [
            "2026-02-29T00:00:00.000Z",
            "2026-12-25T24:00:00.000Z",
            "2026-12-25T10:60:00.000Z",
            "2026-00-25T10:00:00.000Z",
            "2026-12-25 10:00:01.123Z",
            "2026-12-25T10:00:01.123",
            "2026-12-25T10:00:01,123Z",
            "1969-12-31T23:59:59.000Z",
            "２026-12-25T10:00:01.12Z",
        ] {
            assert_eq!(parse_stamp(bad), None, "{bad}");
        }
        assert_eq!(
            parse_offset_stamp("2026-12-23T05:26:40+01:00"),
            parse_stamp("2026-12-23T04:26:40.000Z")
        );
        assert_eq!(
            parse_offset_stamp("2026-12-22T23:26:40-05:00"),
            parse_stamp("2026-12-23T04:26:40.000Z")
        );
        assert_eq!(parse_offset_stamp("2026-12-22T23:26:40*05:00"), None);
        // Patina 0.6 and 0.7 wrote UTC with `Z`.
        assert_eq!(
            parse_offset_stamp("2026-12-23T04:26:40Z"),
            parse_stamp("2026-12-23T04:26:40.000Z")
        );
        assert_eq!(parse_offset_stamp("2026-13-23T04:26:40Z"), None);
        assert_eq!(parse_offset_stamp("2026-12-23T04:26:40z"), None);
        assert_eq!(parse_offset_stamp("2026-12-23 04:26:40Z"), None);
        for bad in [
            "2026-12-25T10:00:01.123Z",
            "2026-12-25T10:00:01.123Z ",
            "2026-12-25T10:00:01.123Z ?",
            "2026-12-25T10:00:01.123Z |x",
            "2026-12-25T10:00:01.123Z = 0",
            "2026-12-25T10:00:01.123Z = x 1",
            "2026-12-25T10:00:01.123Z @ cwd /tmp",
            "2026-12-25T10:00:01.123Z @ host ",
            "2026-12-25T10:00:01.1é3Z | x",
        ] {
            assert_eq!(parse_record(bad), None, "{bad}");
        }
        assert_eq!(
            parse_record("2026-12-25T10:00:01.123Z |"),
            Some((
                Record::Output {
                    at: AT,
                    text: String::new()
                },
                false
            ))
        );
        // A very long text is cut on a character boundary.
        let long = format!("2026-12-25T10:00:01.123Z | {}", "é".repeat(MAX_RECORD_TEXT));
        match parse_record(&long) {
            Some((Record::Output { text, .. }, false)) => {
                assert!(text.len() <= MAX_RECORD_TEXT && text.len() > MAX_RECORD_TEXT - 2);
            }
            other => panic!("{other:?}"),
        }
        // A file changed by hand: texts are cleaned as the writer cleans them.
        assert_eq!(
            parse_record("2026-12-25T10:00:01.123Z | a\u{1b}[31mb\u{202e}c\td"),
            Some((
                Record::Output {
                    at: AT,
                    text: "a[31mbc\td".into()
                },
                false
            ))
        );
        assert_eq!(
            parse_record("2026-12-25T10:00:01.123Z @ host  db\u{7}-1 "),
            Some((
                Record::Context {
                    at: AT,
                    key: ContextKey::Host,
                    value: "db-1".into()
                },
                false
            ))
        );
        assert_eq!(parse_record("2026-12-25T10:00:01.123Z @ host \u{7}"), None);
    }

    #[test]
    fn older_logs_are_read_as_plain_output() {
        let text = "# Patina output log\n# Pane: (unnamed)\n# Host: web-01\n# Started: 2026-12-23T05:26:40+01:00\n# Patina 0.12.0\n\n$ ls\nfile \u{1b}[31mred\n# Recording stopped early: the disk is full\n# Recording ended 2026-12-23T05:30:00+01:00\n";
        let log = parse(text);
        let started = parse_stamp("2026-12-23T04:26:40.000Z");
        assert_eq!(log.kind, LogKind::Legacy);
        assert_eq!(
            log.header,
            Header {
                started,
                pane: None,
                host: Some("web-01".into()),
                user: None,
                patina: Some("0.12.0".into()),
            }
        );
        let at = started.unwrap_or_default();
        assert_eq!(
            log.records,
            vec![
                Record::Output {
                    at,
                    text: "$ ls".into()
                },
                Record::Output {
                    at,
                    text: "file [31mred".into()
                },
                Record::Note {
                    at,
                    text: "stopped early: the disk is full".into()
                },
            ]
        );
        assert_eq!(log.ended, parse_stamp("2026-12-23T04:30:00.000Z"));
        assert_eq!(
            parse_header(text),
            Some((LogKind::Legacy, log.header.clone()))
        );
        assert_eq!(last_stamp(text), log.ended);
    }

    #[test]
    fn a_log_splits_into_commands_and_the_output_between() {
        let log = sample();
        let parts = parts(&log);
        assert_eq!(
            parts,
            vec![
                Part::Loose {
                    records: 0..1,
                    lines: 1
                },
                Part::Block {
                    records: 1..5,
                    at: AT,
                    command: "for i in 1 2\ndo echo $i; done".into(),
                    exit: Some(0),
                    millis: Some(177),
                },
                Part::Loose {
                    records: 5..7,
                    lines: 0
                },
                Part::Block {
                    records: 7..9,
                    at: AT + 700,
                    command: "sleep 9".into(),
                    exit: None,
                    millis: None,
                },
            ]
        );
        assert_eq!(parts[1].records(), 1..5);
        assert_eq!(
            hosts_and_users(&log),
            (
                vec!["db-live-1".to_owned(), "db-live-2".to_owned()],
                vec!["root".to_owned(), "admin".to_owned()]
            )
        );
        assert!(self::parts(&parse("")).is_empty());
    }
}
