// SPDX-License-Identifier: GPL-3.0-or-later
//! The timeline (SOC tools): the command blocks of all panes and the evidence logs that run
//! for them, as one list sorted by time, with filters, the link to the open case file and an
//! export as Markdown, CSV or JSON.
//!
//! This module is pure data and logic; `timeline_app.rs` collects what it works on (the blocks
//! of the panes, the running logs read in the background) and `timeline_card.rs` shows it.
//!
//! * [`merge`]: blocks and log records become [`Event`]s, a command that a pane's block and
//!   its running log both know is listed once (the block, marked as logged), sorted by time
//!   (then by where), at most [`MAX_EVENTS`] (the newest).
//! * [`Filter`]: by pane, host, kind and text (case-insensitive).
//! * [`in_case`] / [`draft`]: whether an event is in the case file already, and the entry it
//!   becomes there.
//! * [`render`]: the export, redacted with the evidence log's rules (one redactor for the
//!   whole export, the hosts and users the events name as known names). CSV cells that a
//!   spreadsheet would read as a formula get a leading `'`.
//!
//! Every text that comes from a pane or a log (a program can set a pane title, a log can be
//! edited) is one plain line here, at most [`MAX_TEXT_CHARS`] characters; output is never kept
//! in an event (it is read again when an event goes into the case file).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::i18n::{fill, tr_in, Lang};
use crate::modules::case::evidence::export::shown_value;
use crate::modules::case::evidence::format::{
    self, ContextKey, Log, LogKind, Millis, Part, Record,
};
use crate::modules::case::evidence::redact::{self, Category, Redactor};
use crate::modules::case::evidence::{self as evidence, Context};
use crate::modules::case::file::{self as case, Case, Draft, Kind as CaseKind};

/// Most events kept (the newest).
pub const MAX_EVENTS: usize = 20_000;
/// Longest text of an event (a command, a note, a name), in characters.
pub const MAX_TEXT_CHARS: usize = 2000;
/// A log's command and a pane's block are the same command when they start this close.
pub const SAME_COMMAND_MS: u64 = 3000;
/// The value of `format` in the JSON export.
pub const JSON_FORMAT: &str = "patina-timeline-1";

/// What an event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A command block of a pane.
    Command,
    /// A command that only an evidence log still knows (its block has left the pane).
    Logged,
    /// A note of an evidence log (a password prompt, a full-screen program, a runbook step).
    Note,
    /// The host or user changed (an evidence log's context record).
    Context,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Command, Kind::Logged, Kind::Note, Kind::Context];

    /// The word in the exports and the filter.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::Logged => "logged",
            Kind::Note => "note",
            Kind::Context => "context",
        }
    }

    /// English label (the translation key).
    pub fn label(self) -> &'static str {
        match self {
            Kind::Command => "Command",
            Kind::Logged => "Logged command",
            Kind::Note => "Log note",
            Kind::Context => "Host or user",
        }
    }
}

/// Where an event comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Block `block` of pane `pane`.
    Block { pane: u64, block: u64 },
    /// Part `part` (see `format::parts`) or record `record` of log `log` (index into the logs
    /// given to [`merge`]).
    Log {
        log: usize,
        part: Option<usize>,
        record: usize,
    },
}

/// One line of the timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// When it happened (a command: when it started), UTC.
    pub at: Millis,
    pub kind: Kind,
    /// Where, as the list names it ("Window 2 · 1: web · db-1"; one line).
    pub label: String,
    /// The pane's own name as the case file keeps it (see `evidence_app::pane_context`).
    pub pane: String,
    pub host: String,
    pub user: String,
    /// The command, the note or the new host or user (one line).
    pub text: String,
    pub exit: Option<i32>,
    pub millis: Option<u64>,
    pub source: Source,
    /// A command block that the pane's running evidence log has too.
    pub logged: bool,
}

/// What a pane's blocks are, as the app reads them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneBlocks {
    pub pane: u64,
    pub label: String,
    pub context: Context,
    pub blocks: Vec<BlockFacts>,
}

/// One block of a pane whose command started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockFacts {
    pub block: u64,
    pub started: Millis,
    pub millis: Option<u64>,
    pub exit: Option<i32>,
    pub command: String,
}

/// A running evidence log and the pane it is for.
#[derive(Clone, Debug)]
pub struct PaneLog {
    pub pane: Option<u64>,
    pub label: String,
    pub log: Arc<Log>,
}

/// A text as an event keeps it.
fn line(text: &str) -> String {
    crate::cleantext::one_line_max(text, MAX_TEXT_CHARS)
}

fn value(text: Option<&str>) -> String {
    text.and_then(evidence::clean_value).unwrap_or_default()
}

/// The events of `panes` and `logs`, sorted by time and where, at most [`MAX_EVENTS`] (the
/// newest).
pub fn merge(panes: &[PaneBlocks], logs: &[PaneLog]) -> Vec<Event> {
    let mut events = Vec::new();
    for pane in panes {
        let context = pane.context.clone().cleaned();
        for block in &pane.blocks {
            events.push(Event {
                at: block.started,
                kind: Kind::Command,
                label: line(&pane.label),
                pane: value(context.pane.as_deref()),
                host: value(context.host.as_deref()),
                user: value(context.user.as_deref()),
                text: line(&block.command),
                exit: block.exit,
                millis: block.millis,
                source: Source::Block {
                    pane: pane.pane,
                    block: block.block,
                },
                logged: false,
            });
        }
    }
    for (index, pane_log) in logs.iter().enumerate() {
        log_events(index, pane_log, &mut events);
    }
    // Commands of a log that the pane's own block list knows are listed once.
    let mut kept = Vec::with_capacity(events.len());
    let (blocks, others): (Vec<Event>, Vec<Event>) = events
        .into_iter()
        .partition(|event| matches!(event.source, Source::Block { .. }));
    let mut blocks = blocks;
    for event in others {
        if event.kind == Kind::Logged {
            if let Source::Log { log, .. } = event.source {
                let pane = logs.get(log).and_then(|log| log.pane);
                let same = blocks.iter_mut().find(|block| {
                    matches!(block.source, Source::Block { pane: id, .. } if Some(id) == pane)
                        && !block.logged
                        && block.text == event.text
                        && block.at.abs_diff(event.at) <= SAME_COMMAND_MS
                });
                if let Some(block) = same {
                    block.logged = true;
                    continue;
                }
            }
        }
        kept.push(event);
    }
    kept.extend(blocks);
    kept.sort_by(|a, b| {
        a.at.cmp(&b.at)
            .then_with(|| a.label.cmp(&b.label))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.text.cmp(&b.text))
    });
    let extra = kept.len().saturating_sub(MAX_EVENTS);
    kept.drain(..extra);
    kept
}

/// The events of one log: its commands, notes and context changes (a log without times, of
/// "Record output" before 0.13, has none).
fn log_events(index: usize, pane_log: &PaneLog, events: &mut Vec<Event>) {
    let log = &pane_log.log;
    if log.kind != LogKind::Evidence {
        return;
    }
    let header = log.header.context();
    let label = line(&pane_log.label);
    let pane = value(header.pane.as_deref());
    let mut host = value(header.host.as_deref());
    let mut user = value(header.user.as_deref());
    // The part of each record, for the source of a command.
    let parts = format::parts(log);
    let mut part_of = vec![None; log.records.len()];
    for (number, part) in parts.iter().enumerate() {
        if let Part::Block { records, .. } = part {
            if let Some(slot) = part_of.get_mut(records.start) {
                *slot = Some(number);
            }
        }
    }
    for (record_index, record) in log.records.iter().enumerate() {
        let (kind, text, exit, millis) = match record {
            Record::Command { text, .. } => {
                let (exit, millis) = part_of
                    .get(record_index)
                    .copied()
                    .flatten()
                    .and_then(|number| parts.get(number))
                    .map_or((None, None), |part| match part {
                        Part::Block { exit, millis, .. } => (*exit, *millis),
                        Part::Loose { .. } => (None, None),
                    });
                (Kind::Logged, text.replace('\n', " "), exit, millis)
            }
            Record::Note { text, .. } => (Kind::Note, text.clone(), None, None),
            Record::Context {
                key, value: new, ..
            } => {
                let new = value(Some(new));
                match key {
                    ContextKey::Host => host.clone_from(&new),
                    ContextKey::User => user.clone_from(&new),
                    ContextKey::Pane => continue,
                }
                (Kind::Context, format!("{}: {new}", key.word()), None, None)
            }
            _ => continue,
        };
        events.push(Event {
            at: record.at(),
            kind,
            label: label.clone(),
            pane: pane.clone(),
            host: host.clone(),
            user: user.clone(),
            text: line(&text),
            exit,
            millis,
            source: Source::Log {
                log: index,
                part: part_of.get(record_index).copied().flatten(),
                record: record_index,
            },
            logged: false,
        });
    }
}

/// What the list shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only this label (`None`: every pane).
    pub pane: Option<String>,
    /// Only this host (`None`: every host).
    pub host: Option<String>,
    /// Only these kinds (empty: every kind).
    pub kinds: BTreeSet<Kind>,
    /// Only events whose text, label, host or user holds this (case-insensitive; blank: all).
    pub text: String,
}

impl Filter {
    pub fn matches(&self, event: &Event) -> bool {
        if self.pane.as_ref().is_some_and(|pane| *pane != event.label)
            || self.host.as_ref().is_some_and(|host| *host != event.host)
            || (!self.kinds.is_empty() && !self.kinds.contains(&event.kind))
        {
            return false;
        }
        let needle = self.text.trim().to_lowercase();
        needle.is_empty()
            || [&event.text, &event.label, &event.host, &event.user]
                .iter()
                .any(|field| field.to_lowercase().contains(&needle))
    }

    /// The indices of the events it lets through.
    pub fn apply(&self, events: &[Event]) -> Vec<usize> {
        events
            .iter()
            .enumerate()
            .filter(|(_, event)| self.matches(event))
            .map(|(index, _)| index)
            .collect()
    }
}

/// The distinct labels and hosts of `events`, sorted (for the filter's choices).
pub fn labels_and_hosts(events: &[Event]) -> (Vec<String>, Vec<String>) {
    let labels: BTreeSet<&str> = events.iter().map(|event| event.label.as_str()).collect();
    let hosts: BTreeSet<&str> = events
        .iter()
        .map(|event| event.host.as_str())
        .filter(|host| !host.is_empty())
        .collect();
    (
        labels.into_iter().map(str::to_owned).collect(),
        hosts.into_iter().map(str::to_owned).collect(),
    )
}

/// The kind of case entry an event becomes, and its title and text there (without output).
fn case_shape(event: &Event) -> (CaseKind, String, String) {
    match event.kind {
        Kind::Command | Kind::Logged => (CaseKind::Block, event.text.clone(), String::new()),
        Kind::Note | Kind::Context => (CaseKind::Note, String::new(), event.text.clone()),
    }
}

/// The case entry for `event`; `output` is a command's output (read by the caller from the
/// pane or the log), cut to what a case entry keeps.
pub fn draft(event: &Event, output: String) -> Draft {
    let (kind, title, text) = case_shape(event);
    Draft {
        kind: Some(kind),
        when: Some(event.at),
        pane: event.pane.clone(),
        host: event.host.clone(),
        user: event.user.clone(),
        title,
        text: if kind == CaseKind::Block {
            output
        } else {
            text
        },
        exit: event.exit,
    }
}

/// What makes a case entry the same as an event: kind, time, pane, title and (a note) text.
type CaseKey = (CaseKind, Option<Millis>, String, String, String);

fn event_key(event: &Event) -> CaseKey {
    let (kind, title, text) = case_shape(event);
    let title = crate::cleantext::cut_bytes(&crate::cleantext::one_line(&title), case::MAX_TITLE)
        .to_owned();
    let text = if kind == CaseKind::Block {
        String::new()
    } else {
        case::clean_text(&text).0
    };
    (
        kind,
        Some(event.at),
        case::stored_value(&event.pane),
        title,
        text,
    )
}

fn entry_key(entry: &case::Entry) -> CaseKey {
    let text = if entry.kind == CaseKind::Block {
        String::new()
    } else {
        entry.text.clone()
    };
    (
        entry.kind,
        entry.when,
        entry.pane.clone(),
        entry.title.clone(),
        text,
    )
}

/// Whether `case` has `event` already: an entry of the same kind, time and title (a block's
/// command) or text (a note), from the same pane.
#[cfg(test)]
pub fn in_case(case: &Case, event: &Event) -> bool {
    let key = event_key(event);
    case.entries.iter().any(|entry| entry_key(entry) == key)
}

/// [`in_case`] for every event (one pass over the case).
pub fn in_case_all(case: &Case, events: &[Event]) -> Vec<bool> {
    let keys: std::collections::HashSet<CaseKey> = case.entries.iter().map(entry_key).collect();
    events
        .iter()
        .map(|event| keys.contains(&event_key(event)))
        .collect()
}

/// Why a typed export path cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathError {
    Empty,
    /// Not absolute and not under `~/`.
    NotAbsolute,
    /// A control character, a name starting with a dot, too long.
    Invalid,
    /// It does not end in the format's extension.
    Extension,
}

impl PathError {
    /// English text (the translation key).
    pub fn message(self) -> &'static str {
        match self {
            PathError::Empty => "Type the path of the file.",
            PathError::NotAbsolute => "The path must start with / or ~/.",
            PathError::Invalid => "The path cannot be used.",
            PathError::Extension => "The file name must end in the extension of the format.",
        }
    }
}

/// The file a typed path names for `format`: absolute or under `~/`, ending in the format's
/// extension, a name that does not start with a dot.
pub fn export_path(
    typed: &str,
    home: Option<&std::path::Path>,
    format: Format,
) -> Result<std::path::PathBuf, PathError> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(PathError::Empty);
    }
    if typed.len() > crate::modules::ai::docs::MAX_PATH || typed.chars().any(char::is_control) {
        return Err(PathError::Invalid);
    }
    let path = match (typed.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        (Some(_), None) => return Err(PathError::NotAbsolute),
        (None, _) if typed.starts_with('/') => std::path::PathBuf::from(typed),
        (None, _) => return Err(PathError::NotAbsolute),
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if name.is_empty() || name.starts_with('.') {
        return Err(PathError::Invalid);
    }
    if !name
        .to_ascii_lowercase()
        .ends_with(&format!(".{}", format.extension()))
    {
        return Err(PathError::Extension);
    }
    Ok(path)
}

/// The output of a logged command: its output lines, cut to `max` bytes (`true`: cut).
pub fn log_output(log: &Log, part: usize, max: usize) -> (String, bool) {
    let Some(part) = format::parts(log).into_iter().nth(part) else {
        return (String::new(), false);
    };
    let mut out = String::new();
    for record in &log.records[part.records()] {
        match record {
            Record::Output { text, .. } => {
                if !out.is_empty() {
                    out.push('\n');
                }
                out += text;
            }
            Record::More { text, .. } => out += text,
            _ => {}
        }
        if out.len() > max {
            return (crate::cleantext::cut_bytes(&out, max).to_owned(), true);
        }
    }
    (out, false)
}

// ---------------------------------------------------------------------------
// Times
// ---------------------------------------------------------------------------

/// `2026-12-25 10:00:01.123 UTC`.
pub fn utc_text(ms: Millis) -> String {
    format!(
        "{} UTC",
        crate::clock::fmt_date_time(ms / 1000, Some((ms % 1000) as u16), 0)
    )
}

/// `2026-12-25 11:00:01.123 +01`: local time with the offset `offset` (seconds east).
pub fn local_text(ms: Millis, offset: i32) -> String {
    format!(
        "{} {}",
        crate::clock::fmt_date_time(ms / 1000, Some((ms % 1000) as u16), offset),
        crate::clock::offset_caption(offset)
    )
}

/// `11:00:01 +01 · 10:00:01 UTC`: the time of a row of the list.
pub fn row_time(ms: Millis, offset: i32) -> String {
    let unix = ms / 1000;
    format!(
        "{} {} · {} UTC",
        crate::clock::fmt_hms(unix, offset),
        crate::clock::offset_caption(offset),
        crate::clock::fmt_hms(unix, 0)
    )
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// The formats of the export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Csv,
    Json,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Markdown, Format::Csv, Format::Json];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Markdown => "Markdown",
            Format::Csv => "CSV",
            Format::Json => "JSON",
        }
    }
}

/// An export: the text and how many places were redacted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub counts: BTreeMap<Category, usize>,
}

/// What the export says about itself.
#[derive(Clone, Copy, Debug)]
pub struct Meta {
    pub version: &'static str,
    pub language: Lang,
    pub now: Millis,
}

/// The redacted values of an event.
struct Shown {
    label: String,
    pane: String,
    host: String,
    user: String,
    text: String,
}

/// The export of `events` (in their order); `chosen` marks the ones in the case file;
/// `offset` gives the local offset (seconds east) at a Unix time.
pub fn render(
    events: &[&Event],
    in_case: &[bool],
    format: Format,
    mut options: redact::Options,
    meta: &Meta,
    offset: &dyn Fn(u64) -> i32,
) -> Rendered {
    for event in events {
        if !event.host.is_empty() && !options.known_hosts.contains(&event.host) {
            options.known_hosts.push(event.host.clone());
        }
        if !event.user.is_empty() && !options.known_users.contains(&event.user) {
            options.known_users.push(event.user.clone());
        }
    }
    let mut redactor = Redactor::new(options);
    let shown: Vec<Shown> = events
        .iter()
        .map(|event| Shown {
            label: redactor.line(&event.label),
            pane: redactor.line(&event.pane),
            host: redactor.line(&event.host),
            user: redactor.line(&event.user),
            text: redactor.line(&event.text),
        })
        .collect();
    let counts = redactor.counts().clone();
    let rows = events
        .iter()
        .zip(&shown)
        .enumerate()
        .map(|(index, (event, shown))| (*event, shown, in_case.get(index).copied() == Some(true)));
    let text = match format {
        Format::Markdown => markdown(rows, &counts, meta, offset),
        Format::Csv => csv(rows, offset),
        Format::Json => json(rows, &counts, meta, offset),
    };
    Rendered { text, counts }
}

/// `0.2 s`, `12 s`, `3 min 5 s`.
fn duration(millis: u64) -> String {
    if millis < 10_000 {
        let tenths = millis.div_ceil(100);
        format!("{}.{} s", tenths / 10, tenths % 10)
    } else if millis < 60_000 {
        format!("{} s", millis / 1000)
    } else {
        format!("{} min {} s", millis / 60_000, (millis / 1000) % 60)
    }
}

fn markdown<'a>(
    rows: impl Iterator<Item = (&'a Event, &'a Shown, bool)>,
    counts: &BTreeMap<Category, usize>,
    meta: &Meta,
    offset: &dyn Fn(u64) -> i32,
) -> String {
    let lang = meta.language;
    let md = |text: &str| {
        shown_value(
            crate::modules::case::evidence::export::Format::Markdown,
            text.to_owned(),
        )
    };
    let mut body = String::new();
    let mut count = 0;
    for (event, shown, in_case) in rows {
        count += 1;
        let mut heading = format!(
            "{} ({}) · {}",
            utc_text(event.at),
            local_text(event.at, offset(event.at / 1000)),
            tr_in(lang, event.kind.label())
        );
        if let Some(code) = event.exit {
            heading += " · ";
            heading += &fill(tr_in(lang, "exit {code}"), &[("code", &code.to_string())]);
        }
        if let Some(ms) = event.millis {
            heading += " · ";
            heading += &duration(ms);
        }
        body += &format!("\n## {heading}\n\n");
        let mut facts = vec![md(&shown.label)];
        for (label, value) in [("Host", &shown.host), ("User", &shown.user)] {
            if !value.is_empty() {
                facts.push(format!("{}: {}", tr_in(lang, label), md(value)));
            }
        }
        if in_case {
            facts.push(tr_in(lang, "in the case file").to_owned());
        }
        body += &facts.join(" · ");
        body += "\n\n";
        let block = match event.kind {
            Kind::Command | Kind::Logged => {
                crate::copyfmt::markdown_block(&format!("$ {}", shown.text), "console")
            }
            Kind::Note | Kind::Context => crate::copyfmt::markdown_block(&shown.text, "text"),
        };
        body += &block;
        body += "\n";
    }
    let mut out = format!("# {}\n\n", tr_in(lang, "Timeline"));
    let second = |ms: Millis| format!("{}Z", &format::stamp(ms)[..19]);
    out += &format!("- {}: {}\n", tr_in(lang, "Exported"), second(meta.now));
    out += &format!("- Patina: {}\n", meta.version);
    out += &format!(
        "- {}\n",
        fill(
            tr_in(lang, "Events: {count}"),
            &[("count", &count.to_string())]
        )
    );
    out += &format!(
        "- {}\n",
        crate::modules::case::evidence::export::redacted_line(counts, lang)
    );
    out + &body
}

/// A CSV cell: always quoted, quotes doubled; a cell a spreadsheet would read as a formula
/// (`=`, `+`, `-`, `@`, tab, carriage return at the start) gets a leading `'`.
fn csv_cell(text: &str) -> String {
    let guarded = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_owned()
    };
    format!("\"{}\"", guarded.replace('"', "\"\""))
}

fn csv<'a>(
    rows: impl Iterator<Item = (&'a Event, &'a Shown, bool)>,
    offset: &dyn Fn(u64) -> i32,
) -> String {
    let mut out = String::from(
        "time_utc,time_local,kind,where,pane,host,user,text,exit,duration_ms,in_case\r\n",
    );
    for (event, shown, in_case) in rows {
        let cells = [
            format::stamp(event.at),
            local_text(event.at, offset(event.at / 1000)),
            event.kind.id().to_owned(),
            shown.label.clone(),
            shown.pane.clone(),
            shown.host.clone(),
            shown.user.clone(),
            shown.text.clone(),
            event.exit.map(|code| code.to_string()).unwrap_or_default(),
            event.millis.map(|ms| ms.to_string()).unwrap_or_default(),
            if in_case { "yes" } else { "no" }.to_owned(),
        ];
        let line: Vec<String> = cells.iter().map(|cell| csv_cell(cell)).collect();
        out += &line.join(",");
        out += "\r\n";
    }
    out
}

fn json<'a>(
    rows: impl Iterator<Item = (&'a Event, &'a Shown, bool)>,
    counts: &BTreeMap<Category, usize>,
    meta: &Meta,
    offset: &dyn Fn(u64) -> i32,
) -> String {
    let events: Vec<serde_json::Value> = rows
        .map(|(event, shown, in_case)| {
            serde_json::json!({
                "time_utc": format::stamp(event.at),
                "time_local": local_text(event.at, offset(event.at / 1000)),
                "kind": event.kind.id(),
                "where": shown.label,
                "pane": shown.pane,
                "host": shown.host,
                "user": shown.user,
                "text": shown.text,
                "exit": event.exit,
                "duration_ms": event.millis,
                "in_case": in_case,
            })
        })
        .collect();
    let redacted: serde_json::Map<String, serde_json::Value> = counts
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(category, count)| (category.id().to_owned(), serde_json::json!(count)))
        .collect();
    let value = serde_json::json!({
        "format": JSON_FORMAT,
        "exported": format::stamp(meta.now),
        "patina": meta.version,
        "redacted": redacted,
        "events": events,
    });
    serde_json::to_string_pretty(&value).unwrap_or_default() + "\n"
}

#[cfg(test)]
mod tests;
