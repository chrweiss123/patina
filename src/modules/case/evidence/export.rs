// SPDX-License-Identifier: GPL-3.0-or-later
//! The export of an evidence log (or of chosen commands of it) as Markdown or plain text,
//! redacted as chosen, and "Copy block as evidence" for one command block of a pane.
//! Everything here works on copies in memory.
//!
//! The words of the export are in the language chosen for it (the UI's at the time); the
//! texts of the log stay as they are. The log file itself is never changed.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use super::format::{self, ContextKey, Log, LogKind, Millis, Part, Record};
use super::redact::{self, Category, Options, Redactor};
use super::Context;
use crate::i18n::{fill, tr_in, Lang};

/// Largest export put on the clipboard (a larger one can be saved to a file).
pub const MAX_CLIPBOARD: usize = 10 << 20;
/// Lines of the preview.
pub const PREVIEW_LINES: usize = 500;
/// Characters of a command in the list of parts to choose.
pub const COMMAND_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Text,
}

impl Format {
    /// The file extension of a saved export.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Text => "txt",
        }
    }
}

/// How to export.
#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: Format,
    /// Every command and output line gets its time.
    pub line_times: bool,
    pub redact: Options,
}

/// What the export says about itself.
#[derive(Clone, Copy, Debug)]
pub struct Meta {
    pub version: &'static str,
    pub language: Lang,
}

impl Meta {
    /// This Patina, in `language`.
    pub fn now(language: Lang) -> Meta {
        Meta {
            version: env!("CARGO_PKG_VERSION"),
            language,
        }
    }
}

/// A text as shown, and where its placeholders stand in it (byte ranges), so a view can
/// mark what was redacted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marked {
    pub text: String,
    pub marks: Vec<Range<usize>>,
}

impl Marked {
    /// `text` with the places of its placeholders.
    pub fn new(text: String) -> Marked {
        // Line by line, as the redaction works (and the search stays short).
        let mut marks = Vec::new();
        let mut start = 0;
        for line in text.split('\n') {
            marks.extend(
                redact::placeholders(line)
                    .into_iter()
                    .map(|mark| start + mark.start..start + mark.end),
            );
            start += line.len() + 1;
        }
        Marked { text, marks }
    }
}

/// An export: the text, and how many places were redacted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub counts: BTreeMap<Category, usize>,
    /// The log was cut (too big to read whole).
    pub cut: bool,
    /// The preview: the first [`PREVIEW_LINES`] lines of `text`, with its placeholders.
    pub preview: Marked,
    /// The preview is shorter than the text.
    pub more: bool,
    /// The command of each part (index into `format::parts`; empty for output without a
    /// command) on one line of at most [`COMMAND_CHARS`] characters, redacted by the same
    /// redaction as the text: an exported command reads exactly as in the export.
    pub commands: Vec<Marked>,
    /// Own patterns that cannot be used (they do not compile) and were skipped, when own
    /// patterns are ticked; set by the caller, which knows the settings.
    pub skipped_patterns: usize,
}

impl Rendered {
    /// All redacted places.
    pub fn redacted(&self) -> usize {
        self.counts.values().sum()
    }
}

/// `2026-12-25T10:00:01Z`: a time of the export's header and headings (UTC, seconds).
fn second_stamp(ms: Millis) -> String {
    let full = format::stamp(ms);
    format!("{}Z", &full[..19])
}

/// `10:00:01.123`: the time in front of a line (`line_times`).
fn line_time(ms: Millis) -> String {
    format::stamp(ms)[11..23].to_owned()
}

/// `0.2 s`, `12 s`, `3 min 5 s`.
fn duration(millis: u64, lang: Lang) -> String {
    if millis < 10_000 {
        let tenths = millis.div_ceil(100);
        let text = format!("{}.{} s", tenths / 10, tenths % 10);
        return if lang == Lang::De {
            text.replace('.', ",")
        } else {
            text
        };
    }
    let seconds = millis / 1000;
    if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min {} s", seconds / 60, seconds % 60)
    }
}

/// The redaction of one export (one numbering for all its lines).
struct Redaction {
    redactor: Redactor,
}

impl Redaction {
    fn line(&mut self, text: &str) -> String {
        self.redactor.line(text)
    }
}

/// The list of what was redacted: "IP addresses, tokens and passwords (7 places)".
pub(crate) fn redacted_line(counts: &BTreeMap<Category, usize>, lang: Lang) -> String {
    let total: usize = counts.values().sum();
    if total == 0 {
        return tr_in(lang, "Redacted: nothing").to_owned();
    }
    let labels: Vec<&str> = counts
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(category, _)| tr_in(lang, category.label()))
        .collect();
    let template = if total == 1 {
        tr_in(lang, "Redacted: {list} (1 place)")
    } else {
        tr_in(lang, "Redacted: {list} ({count} places)")
    };
    fill(
        template,
        &[("list", &labels.join(", ")), ("count", &total.to_string())],
    )
}

/// One line of the body: the text, with its time in front when asked for.
fn body_line(out: &mut String, at: Option<Millis>, text: &str, options: &ExportOptions) {
    if let (true, Some(at)) = (options.line_times, at) {
        match options.format {
            Format::Markdown => {
                *out += &line_time(at);
                out.push(' ');
            }
            Format::Text => {
                out.push('[');
                *out += &format::stamp(at);
                *out += "] ";
            }
        }
    }
    *out += text;
    out.push('\n');
}

/// The body of a part (the lines inside its fence), and the context changes before it.
fn part_body(
    log: &Log,
    part: &Part,
    options: &ExportOptions,
    redaction: &mut Redaction,
    lang: Lang,
) -> (Vec<String>, String, Option<String>) {
    let mut context = Vec::new();
    let mut body = String::new();
    // The part's command as exported (its lines redacted one by one).
    let mut command = None;
    let times = log.kind == LogKind::Evidence;
    let records = &log.records[part.records()];
    let mut index = 0;
    while let Some(record) = records.get(index) {
        index += 1;
        let at = times.then(|| record.at());
        match record {
            Record::Command { text, .. } => {
                let mut lines = Vec::new();
                for (index, line) in text.split('\n').enumerate() {
                    let prefix = if index == 0 { "$ " } else { "> " };
                    let redacted = redaction.line(line);
                    body_line(&mut body, at, &format!("{prefix}{redacted}"), options);
                    lines.push(redacted);
                }
                command.get_or_insert(lines.join("\n"));
            }
            Record::Output { text, .. } => {
                // A very long line with its rest (`More`) is redacted as one line, so a
                // secret that the cut splits is found whole.
                let mut whole = text.clone();
                while let Some(Record::More { text: more, .. }) = records.get(index) {
                    whole += more;
                    index += 1;
                }
                let line = redaction.line(&whole);
                body_line(&mut body, at, &line, options);
            }
            Record::More { text, .. } => {
                // The rest of a very long line whose start is not here: joined back without a
                // line break.
                if body.ends_with('\n') {
                    body.pop();
                }
                body += &redaction.line(text);
                body.push('\n');
            }
            Record::Note { text, .. } => {
                body_line(&mut body, at, &format!("[{text}]"), options);
            }
            Record::Context { key, value, .. } => {
                let value = shown_value(options.format, redaction.line(value));
                let line = match key {
                    ContextKey::Host => {
                        fill(tr_in(lang, "Host from here: {host}"), &[("host", &value)])
                    }
                    ContextKey::User => {
                        fill(tr_in(lang, "User from here: {user}"), &[("user", &value)])
                    }
                    ContextKey::Pane => continue,
                };
                context.push(line);
            }
            Record::End { .. } => {}
        }
    }
    (context, body, command)
}

/// The heading of a part: `1 · 2026-12-25T10:00:01Z · exit 0 · 0.2 s`, or
/// `Output · 2026-12-25T10:00:09Z`.
fn part_heading(log: &Log, part: &Part, number: usize, lang: Lang) -> String {
    let times = log.kind == LogKind::Evidence;
    match part {
        Part::Block {
            at, exit, millis, ..
        } => {
            let mut heading = number.to_string();
            if times {
                heading += " · ";
                heading += &second_stamp(*at);
            }
            if let Some(code) = exit {
                heading += " · ";
                heading += &fill(tr_in(lang, "exit {code}"), &[("code", &code.to_string())]);
            }
            if let Some(ms) = millis {
                heading += " · ";
                heading += &duration(*ms, lang);
            }
            heading
        }
        Part::Loose { records, .. } => {
            let mut heading = tr_in(lang, "Output").to_owned();
            if let (true, Some(record)) = (times, log.records.get(records.start)) {
                heading += " · ";
                heading += &second_stamp(record.at());
            }
            heading
        }
    }
}

/// The period of the chosen parts (or of the whole log).
fn period(log: &Log, parts: &[&Part]) -> Option<(Millis, Millis)> {
    if log.kind == LogKind::Legacy {
        let start = log.header.started?;
        return Some((start, log.ended.unwrap_or(start).max(start)));
    }
    let mut times = parts
        .iter()
        .flat_map(|part| log.records[part.records()].iter().map(Record::at));
    let first = times.next()?;
    let (low, high) = times.fold((first, first), |(low, high), at| {
        (low.min(at), high.max(at))
    });
    Some((low, high))
}

/// The export of `log`: the parts at `chosen` (indices into `format::parts`; empty: all).
pub fn render(log: &Log, chosen: &[usize], options: &ExportOptions, meta: &Meta) -> Rendered {
    render_until(log, Some(chosen), options, meta, &AtomicBool::new(false)).unwrap_or_default()
}

/// As [`render`], but it stops (`None`) once `cancel` is set: a newer rendering replaced it.
/// `chosen` `None`: no part (only the header, and the commands of all parts for the list).
pub fn render_until(
    log: &Log,
    chosen: Option<&[usize]>,
    options: &ExportOptions,
    meta: &Meta,
    cancel: &AtomicBool,
) -> Option<Rendered> {
    let lang = meta.language;
    let all = format::parts(log);
    let whole = chosen.is_some_and(<[usize]>::is_empty);
    let indices: Vec<usize> = match chosen {
        None => Vec::new(),
        Some([]) => (0..all.len()).collect(),
        Some(chosen) => chosen
            .iter()
            .copied()
            .filter(|index| *index < all.len())
            .collect(),
    };
    let parts: Vec<&Part> = indices.iter().map(|index| &all[*index]).collect();
    // The redacted command of each part: those exported as they stand in the export.
    let mut exported: Vec<Option<String>> = vec![None; all.len()];
    // Commands are numbered in the whole log (the output between them is not).
    let mut numbers = Vec::with_capacity(all.len());
    let mut commands = 0;
    for part in &all {
        if matches!(part, Part::Block { .. }) {
            commands += 1;
        }
        numbers.push(commands);
    }
    // The names the log itself gives are found wherever they stand.
    let mut redact = options.redact.clone();
    let (hosts, users) = format::hosts_and_users(log);
    redact.known_hosts.extend(hosts);
    redact.known_users.extend(users);
    let mut redaction = Redaction {
        redactor: Redactor::new(redact),
    };
    // The header first: its names get the first numbers.
    let mut text = export_header(log, &parts, whole, &mut redaction, meta, options.format);
    let mut body = String::new();
    for (index, part) in indices.iter().zip(&parts) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let number = numbers[*index];
        let heading = part_heading(log, part, number, lang);
        let (context, lines, command) = part_body(log, part, options, &mut redaction, lang);
        if let Some(command) = command {
            exported[*index] = Some(command);
        }
        match options.format {
            Format::Markdown => {
                body += "\n## ";
                body += &heading;
                body += "\n\n";
                for line in &context {
                    body += "- ";
                    body += line;
                    body.push('\n');
                }
                if !lines.is_empty() {
                    if !context.is_empty() {
                        body.push('\n');
                    }
                    let hint = if matches!(part, Part::Block { .. }) {
                        "console"
                    } else {
                        ""
                    };
                    body += &crate::copyfmt::markdown_block(&lines, hint);
                    body.push('\n');
                }
            }
            Format::Text => {
                body += "\n== ";
                body += &heading;
                body += " ==\n";
                for line in &context {
                    body += line;
                    body.push('\n');
                }
                body += &lines;
            }
        }
    }
    let counts = redaction.redactor.counts().clone();
    if options.format == Format::Markdown {
        text += "- ";
    }
    text += &redacted_line(&counts, lang);
    text.push('\n');
    text += &body;
    // The commands not exported, by the same redaction (after the export, so they take no
    // number from it and its counts stay those of the text).
    let commands = all
        .iter()
        .zip(exported)
        .map(|(part, command)| {
            let command = match (part, command) {
                (_, Some(command)) => command,
                (Part::Block { command, .. }, None) => command
                    .split('\n')
                    .map(|line| redaction.line(line))
                    .collect::<Vec<_>>()
                    .join("\n"),
                (Part::Loose { .. }, None) => String::new(),
            };
            Marked::new(crate::cleantext::one_line_max(&command, COMMAND_CHARS))
        })
        .collect();
    let (shown, more) = preview(&text, PREVIEW_LINES);
    let preview = Marked::new(shown.to_owned());
    Some(Rendered {
        text,
        counts,
        cut: log.cut,
        preview,
        more,
        commands,
        skipped_patterns: 0,
    })
}

/// The hosts and users of the chosen parts: those in force where each of them starts (the
/// log's header and the context records before it) and those named inside them, each once,
/// in order.
fn chosen_hosts_and_users(log: &Log, parts: &[&Part]) -> (Vec<String>, Vec<String>) {
    let mut starts = vec![false; log.records.len()];
    let mut inside = vec![false; log.records.len()];
    for part in parts {
        let records = part.records();
        if let Some(start) = starts.get_mut(records.start) {
            *start = true;
        }
        for index in records {
            if let Some(chosen) = inside.get_mut(index) {
                *chosen = true;
            }
        }
    }
    let mut hosts: Vec<String> = Vec::new();
    let mut users: Vec<String> = Vec::new();
    let add = |list: &mut Vec<String>, value: Option<&str>| {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return;
        };
        if !list.iter().any(|known| known == value) {
            list.push(value.to_owned());
        }
    };
    let mut host = log.header.host.clone();
    let mut user = log.header.user.clone();
    for (index, record) in log.records.iter().enumerate() {
        if starts[index] {
            add(&mut hosts, host.as_deref());
            add(&mut users, user.as_deref());
        }
        if let Record::Context { key, value, .. } = record {
            match key {
                ContextKey::Host => host = Some(value.clone()),
                ContextKey::User => user = Some(value.clone()),
                ContextKey::Pane => continue,
            }
            if inside[index] {
                match key {
                    ContextKey::Host => add(&mut hosts, Some(value.as_str())),
                    _ => add(&mut users, Some(value.as_str())),
                }
            }
        }
    }
    (hosts, users)
}

/// The lines at the top: what, where, when, by which Patina (the redaction line follows).
fn export_header(
    log: &Log,
    parts: &[&Part],
    whole: bool,
    redaction: &mut Redaction,
    meta: &Meta,
    format: Format,
) -> String {
    let lang = meta.language;
    let mut out = String::new();
    match format {
        Format::Markdown => {
            out += "# ";
            out += tr_in(lang, "Evidence");
            out += "\n\n";
        }
        Format::Text => {
            out += tr_in(lang, "Evidence");
            out += "\n\n";
        }
    }
    let bullet = if format == Format::Markdown { "- " } else { "" };
    let mut line = |label: String| {
        out += bullet;
        out += &label;
        out.push('\n');
    };
    // Only the names of what is exported (all names are still redacted wherever they stand).
    let (hosts, users) = if whole {
        format::hosts_and_users(log)
    } else {
        chosen_hosts_and_users(log, parts)
    };
    let hosts: Vec<String> = hosts
        .iter()
        .map(|host| shown_value(format, redaction.line(host)))
        .collect();
    let users: Vec<String> = users
        .iter()
        .map(|user| shown_value(format, redaction.line(user)))
        .collect();
    match hosts.len() {
        0 => {}
        1 => line(fill(tr_in(lang, "Host: {host}"), &[("host", &hosts[0])])),
        _ => line(fill(
            tr_in(lang, "Hosts: {list}"),
            &[("list", &hosts.join(", "))],
        )),
    }
    match users.len() {
        0 => {}
        1 => line(fill(tr_in(lang, "User: {user}"), &[("user", &users[0])])),
        _ => line(fill(
            tr_in(lang, "Users: {list}"),
            &[("list", &users.join(", "))],
        )),
    }
    if let Some(pane) = &log.header.pane {
        let pane = shown_value(format, redaction.line(pane));
        line(fill(tr_in(lang, "Pane: {name}"), &[("name", &pane)]));
    }
    if let Some((from, to)) = period(log, parts) {
        let range = format!("{} – {}", second_stamp(from), second_stamp(to));
        line(fill(
            tr_in(lang, "Period (UTC): {period}"),
            &[("period", &range)],
        ));
    }
    match log.header.patina.as_deref() {
        Some(recorded) if recorded != meta.version => {
            let recorded = shown_value(format, recorded.to_owned());
            line(fill(
                tr_in(lang, "Recorded with Patina {version}"),
                &[("version", &recorded)],
            ));
            line(fill(
                tr_in(lang, "Exported with Patina {version}"),
                &[("version", meta.version)],
            ));
        }
        _ => line(format!("Patina: {}", meta.version)),
    }
    out
}

/// A header or context value (already redacted) as the export shows it. In Markdown its
/// special characters get a backslash, so a name from a host (a pane title can be set by any
/// program) cannot add a link, an image or emphasis outside the fenced blocks. Placeholders
/// stay as they are (a view marks them); a `(` right after one is escaped, so no link follows.
pub(crate) fn shown_value(format: Format, text: String) -> String {
    if format != Format::Markdown {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for token in redact::placeholders(&text) {
        out += &crate::copyfmt::escape_markdown(&text[at..token.start]);
        out += &text[token.clone()];
        at = token.end;
        if text[at..].starts_with('(') {
            out.push('\\');
        }
    }
    out += &crate::copyfmt::escape_markdown(&text[at..]);
    out
}

/// One command block of a pane, for "Copy block as evidence".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockEvidence {
    pub context: Context,
    pub started: Option<Millis>,
    pub millis: Option<u64>,
    pub exit: Option<i32>,
    pub command: String,
    pub output: String,
}

/// A command block as evidence (Markdown): a short header, then the command and its output.
pub fn block_evidence(block: &BlockEvidence, options: &ExportOptions, meta: &Meta) -> Rendered {
    let mut log = Log {
        kind: LogKind::Evidence,
        header: format::Header {
            started: block.started,
            pane: block.context.pane.clone(),
            host: block.context.host.clone(),
            user: block.context.user.clone(),
            patina: Some(meta.version.to_owned()),
        },
        records: Vec::new(),
        ended: None,
        skipped: 0,
        cut: false,
    };
    let at = block.started.unwrap_or(0);
    log.records.push(Record::Command {
        at,
        text: block.command.clone(),
    });
    for line in block.output.lines() {
        log.records.push(Record::Output {
            at,
            text: format::clean_text(line),
        });
    }
    log.records.push(Record::End {
        at: at + block.millis.unwrap_or(0),
        exit: block.exit,
        millis: block.millis,
    });
    if block.started.is_none() {
        log.kind = LogKind::Legacy;
    }
    let options = ExportOptions {
        format: Format::Markdown,
        line_times: false,
        redact: options.redact.clone(),
    };
    render(&log, &[], &options, meta)
}

/// The first `lines` lines of `text` (the preview).
pub fn preview(text: &str, lines: usize) -> (&str, bool) {
    match text.match_indices('\n').nth(lines.saturating_sub(1)) {
        Some((at, _)) if at + 1 < text.len() => (&text[..=at], true),
        _ => (text, false),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::modules::case::evidence::format::{Header, NOTE_SECRET};

    /// 2026-12-25T10:00:01.123Z
    const AT: Millis = 1_798_192_801_123;

    fn log() -> Log {
        Log {
            kind: LogKind::Evidence,
            header: Header {
                started: Some(AT - 3_123),
                pane: Some("web-1".into()),
                host: Some("db-live-1.example.com".into()),
                user: Some("alice".into()),
                patina: Some(env!("CARGO_PKG_VERSION").into()),
            },
            records: vec![
                Record::Command {
                    at: AT,
                    text: "ping -c1 10.0.0.7".into(),
                },
                Record::Output {
                    at: AT + 7,
                    text: "64 bytes from 10.0.0.7: icmp_seq=1".into(),
                },
                Record::Note {
                    at: AT + 8,
                    text: NOTE_SECRET.into(),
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
                Record::Output {
                    at: AT + 9_000,
                    text: "Welcome to db-live-2".into(),
                },
            ],
            ended: Some(AT + 60_000),
            skipped: 0,
            cut: false,
        }
    }

    fn options(format: Format, line_times: bool, categories: &[Category]) -> ExportOptions {
        ExportOptions {
            format,
            line_times,
            redact: Options {
                categories: categories.iter().copied().collect::<BTreeSet<_>>(),
                ..Options::default()
            },
        }
    }

    fn meta() -> Meta {
        Meta::now(Lang::En)
    }

    #[test]
    fn a_markdown_export_names_where_and_when_and_fences_each_command() {
        let rendered = render(&log(), &[], &options(Format::Markdown, false, &[]), &meta());
        let version = env!("CARGO_PKG_VERSION");
        let expected = format!(
            "# Evidence\n\n- Hosts: db-live-1.example.com, db-live-2\n- User: alice\n- Pane: web-1\n- Period (UTC): 2026-12-25T10:00:01Z – 2026-12-25T10:00:10Z\n- Patina: {version}\n- Redacted: nothing\n\n## 1 · 2026-12-25T10:00:01Z · exit 0 · 0.2 s\n\n```console\n$ ping -c1 10.0.0.7\n64 bytes from 10.0.0.7: icmp_seq=1\n[input at a password prompt not recorded]\n```\n\n## Output · 2026-12-25T10:00:01Z\n\n- Host from here: db-live-2\n\n```\nWelcome to db-live-2\n```\n"
        );
        assert_eq!(rendered.text, expected);
        assert_eq!(rendered.redacted(), 0);
        assert!(!rendered.cut);
        // Only the chosen part, still with its number.
        let rendered = render(
            &log(),
            &[1],
            &options(Format::Markdown, false, &[]),
            &meta(),
        );
        assert!(rendered
            .text
            .contains("2026-12-25T10:00:01Z – 2026-12-25T10:00:10Z"));
        assert!(!rendered.text.contains("ping"));
        let rendered = render(
            &log(),
            &[0],
            &options(Format::Markdown, false, &[]),
            &meta(),
        );
        assert!(rendered.text.contains("## 1 · "));
        assert!(rendered
            .text
            .contains("2026-12-25T10:00:01Z – 2026-12-25T10:00:01Z"));
    }

    #[test]
    fn a_text_export_with_times_redacts_consistently() {
        let rendered = render(
            &log(),
            &[],
            &options(Format::Text, true, &[Category::Ip, Category::Host]),
            &meta(),
        );
        let text = &rendered.text;
        assert!(
            text.starts_with("Evidence\n\nHosts: [HOST-1], [HOST-2]\nUser: alice\n"),
            "{text}"
        );
        assert!(
            text.contains("\n== 1 · 2026-12-25T10:00:01Z · exit 0 · 0.2 s ==\n"),
            "{text}"
        );
        assert!(
            text.contains("[2026-12-25T10:00:01.123Z] $ ping -c1 [IP-1]\n"),
            "{text}"
        );
        assert!(
            text.contains("[2026-12-25T10:00:01.130Z] 64 bytes from [IP-1]: icmp_seq=1\n"),
            "{text}"
        );
        assert!(text.contains("Host from here: [HOST-2]\n"), "{text}");
        assert!(
            text.contains("[2026-12-25T10:00:10.123Z] Welcome to [HOST-2]\n"),
            "{text}"
        );
        assert!(
            !text.contains("10.0.0.7") && !text.contains("db-live"),
            "{text}"
        );
        assert_eq!(rendered.counts.get(&Category::Ip), Some(&2));
        assert_eq!(rendered.counts.get(&Category::Host), Some(&4));
        assert!(
            text.contains("Redacted: IP addresses, Host names (6 places)\n"),
            "{text}"
        );
        // The Markdown times are short and inside the fence.
        let rendered = render(&log(), &[0], &options(Format::Markdown, true, &[]), &meta());
        assert!(
            rendered.text.contains("```console\n10:00:01.123 $ ping"),
            "{}",
            rendered.text
        );
    }

    #[test]
    fn one_redacted_place_is_named_in_the_singular() {
        let one = BTreeMap::from([(Category::Secret, 1)]);
        assert_eq!(
            redacted_line(&one, Lang::En),
            "Redacted: Tokens and passwords (1 place)"
        );
        assert_eq!(
            redacted_line(&one, Lang::De),
            "Geschwärzt: Tokens und Passwörter (1 Stelle)"
        );
        let three = BTreeMap::from([(Category::Ip, 2), (Category::Secret, 1)]);
        assert_eq!(
            redacted_line(&three, Lang::En),
            "Redacted: IP addresses, Tokens and passwords (3 places)"
        );
    }

    #[test]
    fn the_export_speaks_the_chosen_language_and_names_both_versions() {
        let mut old = log();
        old.header.patina = Some("0.9.1".into());
        let rendered = render(
            &old,
            &[],
            &options(Format::Markdown, false, &[Category::Ip]),
            &Meta::now(Lang::De),
        );
        let text = &rendered.text;
        assert!(
            text.starts_with(&format!("# {}\n", tr_in(Lang::De, "Evidence"))),
            "{text}"
        );
        assert_ne!(tr_in(Lang::De, "Evidence"), "Evidence");
        assert!(text.contains(&fill(
            tr_in(Lang::De, "Recorded with Patina {version}"),
            &[("version", "0.9.1")]
        )));
        assert!(text.contains(&fill(
            tr_in(Lang::De, "Exported with Patina {version}"),
            &[("version", env!("CARGO_PKG_VERSION"))]
        )));
        assert!(text.contains("0,2 s"), "{text}");
        for key in [
            "Redacted: nothing",
            "Redacted: {list} ({count} places)",
            "Redacted: {list} (1 place)",
            "Host from here: {host}",
            "User from here: {user}",
            "exit {code}",
            "Output",
            "Host: {host}",
            "Hosts: {list}",
            "User: {user}",
            "Users: {list}",
            "Pane: {name}",
            "Period (UTC): {period}",
        ] {
            assert!(crate::i18n::tests::has_german(key), "{key}");
        }
    }

    #[test]
    fn markdown_header_values_cannot_inject_links_or_images() {
        let title = "![x](https://t.example/p.png)";
        let link = "[a](https://e.example)";
        let mut log = log();
        log.header.pane = Some(title.into());
        log.records.push(Record::Context {
            at: AT + 9_500,
            key: ContextKey::User,
            value: link.into(),
        });
        log.records.push(Record::Output {
            at: AT + 9_600,
            text: "ok".into(),
        });
        let markdown = render(&log, &[], &options(Format::Markdown, false, &[]), &meta()).text;
        assert!(!markdown.contains("![x]("), "{markdown}");
        assert!(!markdown.contains("[a]("), "{markdown}");
        assert!(
            markdown.contains("- Pane: !\\[x\\](https://t.example/p.png)\n"),
            "{markdown}"
        );
        assert!(
            markdown.contains("- User from here: \\[a\\](https://e.example)\n"),
            "{markdown}"
        );
        // Plain text stays as it was recorded.
        let text = render(&log, &[], &options(Format::Text, false, &[]), &meta()).text;
        assert!(text.contains(&format!("Pane: {title}\n")), "{text}");
        assert!(
            text.contains(&format!("User from here: {link}\n")),
            "{text}"
        );
        // A placeholder stays as it is (the preview marks it), and no link can follow it.
        let mut hosts = log.clone();
        hosts.header.pane = Some("db-live-9.example.com(https://e.example)".into());
        let redacted = render(
            &hosts,
            &[],
            &options(Format::Markdown, false, &[Category::Host]),
            &meta(),
        );
        let pane = redacted
            .text
            .lines()
            .find_map(|line| line.strip_prefix("- Pane: "))
            .expect("a pane line");
        assert!(
            pane.starts_with("[HOST-") && pane.ends_with("]\\(https://e.example)"),
            "{pane}"
        );
        assert!(redacted.preview.text.contains(pane));
        assert!(redacted
            .preview
            .marks
            .iter()
            .any(|mark| pane.starts_with(&redacted.preview.text[mark.clone()])));
        // A copied block has the same header.
        let block = BlockEvidence {
            context: Context {
                pane: Some(title.into()),
                host: Some(link.into()),
                user: None,
            },
            started: Some(AT),
            millis: Some(1),
            exit: Some(0),
            command: "true".into(),
            output: String::new(),
        };
        let copied = block_evidence(&block, &options(Format::Text, false, &[]), &meta()).text;
        assert!(!copied.contains("![x]("), "{copied}");
        assert!(!copied.contains("[a]("), "{copied}");
    }

    #[test]
    fn older_logs_and_single_blocks_export_without_invented_times() {
        let old = format::parse(
            "# Patina output log\n# Pane: build\n# Started: 2026-12-23T05:26:40+01:00\n# Patina 0.12.0\n\nmake\n# Recording ended 2026-12-23T05:30:00+01:00\n",
        );
        let rendered = render(&old, &[], &options(Format::Text, true, &[]), &meta());
        assert!(
            rendered
                .text
                .contains("Period (UTC): 2026-12-23T04:26:40Z – 2026-12-23T04:30:00Z\n"),
            "{}",
            rendered.text
        );
        assert!(
            rendered.text.contains("\n== Output ==\nmake\n"),
            "{}",
            rendered.text
        );
        let block = BlockEvidence {
            context: Context {
                pane: Some("web-1".into()),
                host: Some("db-1".into()),
                user: Some("root".into()),
            },
            started: Some(AT),
            millis: Some(12_500),
            exit: Some(2),
            command: "cat /etc/app.conf".into(),
            output: "password=hunter2\nport=80\n".into(),
        };
        let rendered = block_evidence(
            &block,
            &options(Format::Text, true, &[Category::Secret]),
            &meta(),
        );
        let text = &rendered.text;
        assert!(text.starts_with("# Evidence\n"), "{text}");
        assert!(
            text.contains("## 1 · 2026-12-25T10:00:01Z · exit 2 · 12 s\n"),
            "{text}"
        );
        assert!(
            text.contains("```console\n$ cat /etc/app.conf\npassword=[SECRET]\nport=80\n```"),
            "{text}"
        );
        assert_eq!(rendered.redacted(), 1);
        // Without a start time: no times at all.
        let rendered = block_evidence(
            &BlockEvidence {
                started: None,
                ..block
            },
            &options(Format::Markdown, false, &[]),
            &meta(),
        );
        assert!(
            rendered.text.contains("## 1 · exit 2 · 12 s\n"),
            "{}",
            rendered.text
        );
        assert!(!rendered.text.contains("Period"), "{}", rendered.text);
        assert_eq!(duration(185_000, Lang::En), "3 min 5 s");
    }

    #[test]
    fn chosen_parts_name_only_their_own_hosts_and_users() {
        let rendered = render(&log(), &[0], &options(Format::Text, false, &[]), &meta());
        let text = &rendered.text;
        assert!(text.contains("\nHost: db-live-1.example.com\n"), "{text}");
        assert!(!text.contains("db-live-2"), "{text}");
        // The part with the change names both: where it starts, and where it goes.
        let rendered = render(&log(), &[1], &options(Format::Text, false, &[]), &meta());
        assert!(
            rendered
                .text
                .contains("Hosts: db-live-1.example.com, db-live-2\n"),
            "{}",
            rendered.text
        );
        // Redaction still knows every name of the log.
        let rendered = render(
            &log(),
            &[0],
            &options(Format::Text, false, &[Category::Host]),
            &meta(),
        );
        assert!(!rendered.text.contains("db-live"), "{}", rendered.text);
    }

    #[test]
    fn a_secret_split_over_a_long_line_and_its_rest_is_redacted() {
        let mut log = log();
        log.records = vec![
            Record::Output {
                at: AT,
                text: format!("{} password=", "x".repeat(40)),
            },
            Record::More {
                at: AT,
                text: "hunter2-rest of the line".into(),
            },
        ];
        let rendered = render(
            &log,
            &[],
            &options(Format::Text, false, &[Category::Secret]),
            &meta(),
        );
        assert!(!rendered.text.contains("hunter2"), "{}", rendered.text);
        assert!(
            rendered.text.contains(" password=[SECRET] of the line\n"),
            "{}",
            rendered.text
        );
    }

    #[test]
    fn a_cancelled_rendering_stops() {
        let options = options(Format::Text, false, &[]);
        let cancel = AtomicBool::new(true);
        assert_eq!(
            render_until(&log(), Some(&[]), &options, &meta(), &cancel),
            None
        );
        cancel.store(false, Ordering::Relaxed);
        assert_eq!(
            render_until(&log(), Some(&[]), &options, &meta(), &cancel),
            Some(render(&log(), &[], &options, &meta()))
        );
    }

    /// A log with a token, a password, a user and a host in its commands and output.
    fn secret_log() -> Log {
        let mut log = log();
        log.records = vec![
            Record::Command {
                at: AT,
                text: format!("export API_TOKEN=ghp_{}", "a".repeat(36)),
            },
            Record::End {
                at: AT + 1,
                exit: Some(0),
                millis: Some(1),
            },
            Record::Command {
                at: AT + 2,
                text: "mysql -u bob -phunter2 -h db-live-1.example.com".into(),
            },
            Record::Output {
                at: AT + 3,
                text: "bob@db-live-1.example.com connected".into(),
            },
            Record::End {
                at: AT + 4,
                exit: Some(0),
                millis: Some(2),
            },
            Record::Command {
                at: AT + 5,
                text: "ssh alice@db-live-1.example.com\necho password=swordfish".into(),
            },
            Record::End {
                at: AT + 6,
                exit: Some(1),
                millis: Some(1),
            },
        ];
        log
    }

    /// The command lines of an export (text format), as the list of parts would show them.
    fn exported_commands(text: &str) -> Vec<String> {
        let mut commands: Vec<String> = Vec::new();
        for line in text.lines() {
            if let Some(command) = line.strip_prefix("$ ") {
                commands.push(command.to_owned());
            } else if let (Some(rest), Some(last)) = (line.strip_prefix("> "), commands.last_mut())
            {
                *last += " ";
                *last += rest;
            }
        }
        commands
    }

    const ORIGINALS: [&str; 5] = ["ghp_aaaa", "hunter2", "swordfish", "db-live-1", "alice"];

    #[test]
    fn the_list_of_parts_and_the_preview_show_exactly_what_is_exported() {
        let log = secret_log();
        let cases: [(&[Category], &[&str]); 5] = [
            (&[], &[]),
            (&[Category::Secret], &["ghp_aaaa", "hunter2", "swordfish"]),
            (&[Category::Host], &["db-live-1"]),
            (&[Category::User], &["alice"]),
            (
                &[Category::Secret, Category::Host, Category::User],
                &ORIGINALS,
            ),
        ];
        for (categories, hidden) in cases {
            let options = options(Format::Text, false, categories);
            let rendered = render(&log, &[], &options, &meta());
            // The list shows each command exactly as the export has it.
            let shown: Vec<String> = rendered
                .commands
                .iter()
                .map(|command| command.text.clone())
                .collect();
            assert_eq!(
                shown,
                exported_commands(&rendered.text),
                "{categories:?}\n{}",
                rendered.text
            );
            // The preview is the start of the export, its placeholders marked.
            assert!(rendered.text.starts_with(&rendered.preview.text));
            assert!(!rendered.more);
            for marked in std::iter::once(&rendered.preview).chain(&rendered.commands) {
                for mark in &marked.marks {
                    assert!(redact::is_token(&marked.text[mark.clone()]), "{marked:?}");
                }
                let placeholders = marked.text.matches("[SECRET]").count()
                    + marked.text.matches("[HOST-").count()
                    + marked.text.matches("[USER-").count();
                assert_eq!(marked.marks.len(), placeholders, "{marked:?}");
            }
            // No original of a ticked category anywhere; those not ticked stay.
            for original in ORIGINALS {
                let gone = hidden.contains(&original);
                for (place, text) in std::iter::once(("preview", &rendered.preview.text))
                    .chain(std::iter::once(("export", &rendered.text)))
                    .chain(shown.iter().map(|command| ("list", command)))
                {
                    if gone {
                        assert!(!text.contains(original), "{categories:?} {place}: {text}");
                    }
                }
                if !gone {
                    assert!(rendered.text.contains(original), "{categories:?}");
                    assert!(shown.iter().any(|command| command.contains(original)));
                }
            }
        }
    }

    #[test]
    fn commands_not_exported_are_redacted_too() {
        let log = secret_log();
        let options = options(Format::Markdown, false, &[Category::Secret, Category::Host]);
        // Only the second command; and no part at all.
        for chosen in [Some(&[1][..]), None] {
            let rendered = render_until(&log, chosen, &options, &meta(), &AtomicBool::new(false))
                .expect("not cancelled");
            assert_eq!(rendered.commands.len(), 3);
            for command in &rendered.commands {
                for original in ["ghp_aaaa", "hunter2", "swordfish", "db-live-1"] {
                    assert!(!command.text.contains(original), "{command:?}");
                }
                assert!(!command.marks.is_empty(), "{command:?}");
            }
            if chosen.is_some() {
                // The exported one reads as in the export.
                assert!(rendered
                    .text
                    .contains(&format!("$ {}\n", rendered.commands[1].text)));
                // The counts are the export's: the commands not exported add nothing.
                assert_eq!(
                    rendered.counts,
                    render(&log, &[1], &options, &meta()).counts
                );
            } else {
                assert!(!rendered.text.contains("$ "));
            }
        }
    }

    #[test]
    fn placeholders_are_marked_where_they_stand() {
        let marked = Marked::new("a [SECRET] b\n[HOST-1] and [USER-12]".into());
        let marks: Vec<&str> = marked
            .marks
            .iter()
            .map(|mark| &marked.text[mark.clone()])
            .collect();
        assert_eq!(marks, ["[SECRET]", "[HOST-1]", "[USER-12]"]);
        assert!(Marked::new("plain [text]".into()).marks.is_empty());
    }

    #[test]
    fn the_preview_is_the_start_of_the_text() {
        assert_eq!(preview("a\nb\nc\n", 2), ("a\nb\n", true));
        assert_eq!(preview("a\nb\n", 2), ("a\nb\n", false));
        assert_eq!(preview("a\nb", 5), ("a\nb", false));
        assert_eq!(Format::Markdown.extension(), "md");
        assert_eq!(Format::Text.extension(), "txt");
    }
}
