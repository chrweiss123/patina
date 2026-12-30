// SPDX-License-Identifier: GPL-3.0-or-later
//! Host info: notes (with a level, in a small Markdown subset) and documentation links for
//! hosts, host patterns and host lists or groups, in `host-info.toml` beside the config file:
//!
//! ```toml
//! version = 1
//!
//! [[info]]
//! name = "Web servers"
//! hosts = ["web01", "web-*"]          # host names or globs (`*`, `?`)
//! lists = ["Production"]              # host lists (their members) and groups (their tabs)
//! level = "warning"                   # "info" (the default) or "warning"
//! text = '''
//! Maintenance **Tuesdays 6:00**: ask `#ops` first.
//! - Runbook: [restart](https://wiki.example.org/web/restart)
//! '''
//! links = ["Wiki https://wiki.example.org/web", "https://docs.example.org/web"]
//! ```
//!
//! The matching is the one of snippet scopes (`snippet_scope.rs`). An entry needs a name, at
//! least one host pattern or list, and a text or a link. A link is an http(s) address
//! (`links::validate_link`), optionally after a label; it is only ever opened by a click.
//!
//! Trust boundary: the file is written by hand or comes from a team library (one entry per
//! item file, see `library/items.rs`). It is read with a size cap; entries that break a rule
//! are dropped and counted, and a file with dropped entries is never rewritten by Patina.
//! The text keeps line breaks and tabs only; control and invisible characters are removed.
//! Reading never fails and never panics (the fuzz target `host_info` checks it).
//!
//! Plain Rust (the fuzz crate compiles it).

#[cfg(test)]
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::{Mutex, PoisonError};

use crate::cleantext::{is_hidden, same_name};
use crate::config::{self, Line, Value};
use crate::formats::{self, Check, Kind as Format};
use crate::hosts::lists::HostList;
use crate::snippet_scope::{self, Scope, Target};

#[cfg(test)]
/// The file beside the config file.
pub const FILE: &str = "host-info.toml";
/// Largest file read.
pub const MAX_FILE_BYTES: u64 = 256 << 10;
/// Most entries; later ones are dropped.
pub const MAX_ENTRIES: usize = 500;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Longest text, in characters.
pub const MAX_TEXT_CHARS: usize = 8000;
/// Most links of one entry.
pub const MAX_LINKS: usize = 16;
/// Longest label of a link, in characters.
pub const MAX_LABEL_CHARS: usize = 60;
/// Most blocks of a rendered text (paragraphs, list items, code blocks).
const MAX_BLOCKS: usize = 200;

const HEADER: &str = "# Patina host info: notes and documentation links (see docs/host-info.md).\n";

/// How much an entry asks for attention.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    #[default]
    Info,
    Warning,
}

impl Level {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warning => "warning",
        }
    }
}

/// A documentation link: an http(s) address with an optional label.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub label: String,
    pub url: String,
}

impl Link {
    /// `"Label https://…"` or `"https://…"`; `None` for anything that is no http(s) link.
    pub fn parse(raw: &str) -> Option<Link> {
        let raw = raw.trim();
        let (label, url) = match raw.rsplit_once(char::is_whitespace) {
            Some((label, url)) => (crate::cleantext::name(label, MAX_LABEL_CHARS)?, url),
            None => (String::new(), raw),
        };
        crate::links::validate_link(url).ok()?;
        Some(Link {
            label,
            url: url.to_owned(),
        })
    }

    /// The label, or the address when there is none.
    pub fn shown(&self) -> &str {
        if self.label.is_empty() {
            &self.url
        } else {
            &self.label
        }
    }

    pub(crate) fn raw(&self) -> String {
        if self.label.is_empty() {
            self.url.clone()
        } else {
            format!("{} {}", self.label, self.url)
        }
    }
}

/// One entry of the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Host patterns and lists only (never profiles, never "local").
    pub scope: Scope,
    pub level: Level,
    pub text: String,
    pub links: Vec<Link>,
}

/// What reading a file gave.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    /// Entries, lines and keys that were dropped (the file is then never rewritten).
    pub dropped: usize,
    /// The version of a newer Patina.
    pub newer: Option<i64>,
}

/// The text kept of a note: line breaks and tabs, no other control or invisible character,
/// no `\r`, nothing blank at either end.
pub(crate) fn clean_text(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c == '\n' || c == '\t' || !is_hidden(c))
        .collect::<String>()
        .trim()
        .to_owned()
}

impl Entry {
    /// Whether the entry keeps every rule (the reader drops it otherwise).
    pub(crate) fn usable(&self) -> bool {
        let scope_ok = self.scope.profiles.is_empty()
            && !self.scope.local
            && !(self.scope.hosts.is_empty() && self.scope.host_lists.is_empty())
            && self.scope.check().is_ok();
        scope_ok
            && crate::cleantext::name(&self.name, MAX_NAME_CHARS).as_deref() == Some(&self.name)
            && self.text.chars().count() <= MAX_TEXT_CHARS
            && clean_text(&self.text) == self.text
            && self.links.len() <= MAX_LINKS
            && (!self.text.is_empty() || !self.links.is_empty())
    }
}

/// A draft while the lines of an `[[info]]` table are read.
#[derive(Default)]
struct Draft {
    entry: Entry,
    bad: bool,
    /// The keys read so far: a second one of a key breaks the entry (TOML), so a rewrite
    /// never loses the value that was not used.
    keys: Vec<String>,
}

impl Draft {
    /// Whether `key` comes for the first time (it is noted).
    fn fresh(&mut self, key: &str) -> bool {
        let fresh = !self.keys.iter().any(|known| known == key);
        self.keys.push(key.to_owned());
        fresh
    }
}

/// Reads the text of a file (see the module comment).
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    if text.len() as u64 > MAX_FILE_BYTES {
        parsed.dropped = 1;
        return parsed;
    }
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut draft: Option<Draft> = None;
    // Inside a table Patina does not know (counted once): its keys are skipped.
    let mut other = false;
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        // A multi-line literal string (`'''`), only for the text. A multi-line basic string
        // (`"""`) is not in the subset: its lines are skipped, so nothing in it reads as tables
        // or keys, and its entry is bad.
        let string = match multiline_start(line) {
            Some(first) => Some(multiline(first, &lines[index..])),
            None => basic_start(line).map(|first| skip_basic(first, &lines[index..])),
        };
        if let Some(string) = string {
            match string {
                Some((value, used)) => {
                    index += used;
                    match draft.as_mut() {
                        Some(d) if !other => {
                            let fresh = d.fresh("text");
                            match value {
                                Some(value) if fresh => d.entry.text = value,
                                _ => d.bad = true,
                            }
                        }
                        _ => parsed.dropped += 1,
                    }
                }
                None => {
                    // Not closed: the rest of the file is the text, and the entry is bad.
                    index = lines.len();
                    parsed.dropped += 1;
                    draft = None;
                }
            }
            continue;
        }
        let line = match config::parse_line(line) {
            Some(Line::ArrayStart(key, first)) => {
                match config::scan_array(first, &lines[index..]) {
                    Ok((items, used)) => {
                        index += used;
                        Some(Line::Pair(key, Value::Array(items)))
                    }
                    Err(skip) => {
                        index += skip;
                        None
                    }
                }
            }
            other => other,
        };
        match line {
            Some(Line::Blank) => {}
            Some(Line::TableArray(name)) if name == "info" => {
                finish(&mut draft, &mut parsed);
                draft = Some(Draft::default());
                other = false;
            }
            Some(Line::Table(_) | Line::TableArray(_)) => {
                finish(&mut draft, &mut parsed);
                parsed.dropped += 1;
                other = true;
            }
            Some(Line::Pair(key, value)) => match draft.as_mut() {
                _ if other => {}
                Some(d) => {
                    if !d.fresh(&key) || !pair(&mut d.entry, &key, value) {
                        d.bad = true;
                    }
                }
                None => match (key.as_str(), value) {
                    ("version", Value::Int(v)) => {
                        if let Check::Newer(v) = formats::check(Format::HostInfo, v) {
                            parsed.newer = Some(v);
                        }
                    }
                    _ => parsed.dropped += 1,
                },
            },
            Some(Line::ArrayStart(..)) | None => match draft.as_mut() {
                Some(d) if !other => d.bad = true,
                _ => parsed.dropped += 1,
            },
        }
    }
    finish(&mut draft, &mut parsed);
    parsed
}

/// The text after `text = '''` when `line` starts a multi-line literal string.
fn multiline_start(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("text")?.trim_start();
    rest.strip_prefix('=')?.trim_start().strip_prefix("'''")
}

/// The text after `key = """` when `line` starts a multi-line basic string.
fn basic_start(line: &str) -> Option<&str> {
    let (key, rest) = line.split_once('=')?;
    let rest = rest.trim_start().strip_prefix("\"\"\"")?;
    (!key.trim().is_empty()).then_some(rest)
}

/// No value, with the number of following lines up to the closing `"""` of a multi-line
/// basic string that starts with `first`; `None` when it is not closed.
fn skip_basic(first: &str, following: &[&str]) -> Option<(Option<String>, usize)> {
    if first.contains("\"\"\"") {
        return Some((None, 0));
    }
    let used = following.iter().position(|line| line.contains("\"\"\""))?;
    Some((None, used + 1))
}

/// The value of a multi-line literal string that starts with `first` (after the `'''`) and
/// goes on in `following`, with the number of following lines it took; `None` when it is not
/// closed, no value when something but a comment follows the closing `'''`.
fn multiline(first: &str, following: &[&str]) -> Option<(Option<String>, usize)> {
    let close = |line: &str| -> Option<Option<String>> {
        let (value, rest) = line.split_once("'''")?;
        // One or two quotes before the closing ones belong to the value (TOML).
        let quotes = (rest.len() - rest.trim_start_matches('\'').len()).min(2);
        let (quotes, rest) = rest.split_at(quotes);
        let rest = rest.trim_start();
        Some((rest.is_empty() || rest.starts_with('#')).then(|| format!("{value}{quotes}")))
    };
    if let Some(value) = close(first) {
        return Some((value, 0));
    }
    // A line break right after the opening quotes is not part of the value (TOML).
    let mut value = first.to_owned();
    for (used, line) in following.iter().enumerate() {
        if let Some(last) = close(line) {
            if !value.is_empty() || used > 0 {
                value.push('\n');
            }
            return Some((last.map(|last| value + &last), used + 1));
        }
        if !value.is_empty() || used > 0 {
            value.push('\n');
        }
        value.push_str(line);
    }
    None
}

/// Takes one key of an entry; `false` for a key or value that breaks a rule.
fn pair(entry: &mut Entry, key: &str, value: Value) -> bool {
    match (key, value) {
        ("name", Value::Str(name)) => entry.name = name,
        ("hosts", Value::Array(items)) => entry.scope.hosts = items,
        ("lists", Value::Array(items)) => entry.scope.host_lists = items,
        ("level", Value::Str(level)) => match level.as_str() {
            "info" => entry.level = Level::Info,
            "warning" => entry.level = Level::Warning,
            _ => return false,
        },
        ("text", Value::Str(text)) => entry.text = text,
        ("links", Value::Array(items)) => match items
            .iter()
            .map(|raw| Link::parse(raw))
            .collect::<Option<Vec<_>>>()
        {
            Some(links) => entry.links = links,
            None => return false,
        },
        _ => return false,
    }
    true
}

/// Ends the entry being read: kept when it is usable and its name is new, else counted.
fn finish(draft: &mut Option<Draft>, parsed: &mut Parsed) {
    let Some(Draft { mut entry, bad, .. }) = draft.take() else {
        return;
    };
    entry.text = clean_text(&entry.text);
    let fresh = !parsed
        .entries
        .iter()
        .any(|known| same_name(&known.name, &entry.name));
    if !bad && entry.usable() && fresh && parsed.entries.len() < MAX_ENTRIES {
        parsed.entries.push(entry);
    } else {
        parsed.dropped += 1;
    }
}

/// The text as a TOML string: a multi-line literal string when it can be one (easy to edit
/// by hand), else a basic string.
fn text_value(text: &str) -> String {
    if text.contains('\n') && !text.contains("'''") && !text.ends_with('\'') {
        format!("'''\n{text}'''")
    } else {
        config::quote(text)
    }
}

/// The file text for `entries`.
pub fn serialize(entries: &[Entry]) -> String {
    let mut out = formats::header_with_version(HEADER, Format::HostInfo);
    for entry in entries.iter().take(MAX_ENTRIES) {
        out.push_str("\n[[info]]\n");
        out.push_str(&format!("name = {}\n", config::quote(&entry.name)));
        if !entry.scope.hosts.is_empty() {
            out.push_str(&format!("hosts = {}\n", config::array(&entry.scope.hosts)));
        }
        if !entry.scope.host_lists.is_empty() {
            let lists = config::array(&entry.scope.host_lists);
            out.push_str(&format!("lists = {lists}\n"));
        }
        if entry.level != Level::Info {
            out.push_str(&format!("level = {}\n", config::quote(entry.level.key())));
        }
        if !entry.text.is_empty() {
            out.push_str(&format!("text = {}\n", text_value(&entry.text)));
        }
        if !entry.links.is_empty() {
            let links: Vec<String> = entry.links.iter().map(Link::raw).collect();
            out.push_str(&format!("links = {}\n", config::array(&links)));
        }
    }
    out
}

#[cfg(test)]
/// Reads the file at `path`: `Ok(None)` when there is none.
pub fn load(path: &Path) -> std::io::Result<Option<Parsed>> {
    Ok(config::read_bounded(path, MAX_FILE_BYTES)?.map(|text| parse(&text)))
}

#[cfg(test)]
/// Backups of the file written by this process (see `config::save_protected`).
static BACKUPS: Mutex<config::Backups> = Mutex::new(config::Backups::new());

#[cfg(test)]
/// Writes `entries` to `path` (atomic, mode 600). A file with comments of the user's own (the
/// rewrite drops them) is first copied to `host-info.toml.bak`: `Ok(Some(backup))` then.
pub fn save(path: &Path, entries: &[Entry]) -> Result<Option<PathBuf>, config::SaveError> {
    let text = serialize(entries);
    let mut backups = BACKUPS.lock().unwrap_or_else(PoisonError::into_inner);
    // Compared with the old file's own entries as Patina writes them: a `#` in a text that
    // changes or goes is no comment.
    let loses = |old: &str| {
        let own = serialize(&parse(old).entries);
        config::has_own_comments(old, &own, &[HEADER.trim_end()])
    };
    let write = |file: &mut std::fs::File| std::io::Write::write_all(file, text.as_bytes());
    match config::save_protected(
        path,
        Format::HostInfo,
        &mut backups,
        MAX_FILE_BYTES,
        loses,
        write,
    )? {
        config::Saved::Written => Ok(None),
        config::Saved::BackedUp(backup) | config::Saved::Migrated(backup) => Ok(Some(backup)),
    }
}

/// Whether an entry names a host list (only then [`matching`] needs the saved lists).
pub fn needs_lists(entries: &[Entry]) -> bool {
    entries
        .iter()
        .any(|entry| !entry.scope.host_lists.is_empty())
}

/// The entries that fit `target`, warnings first (else in file order). `lists`: the saved
/// host lists (see [`needs_lists`]).
pub fn matching<'a>(entries: &'a [Entry], target: &Target, lists: &[HostList]) -> Vec<&'a Entry> {
    let mut found: Vec<&Entry> = entries
        .iter()
        .filter(|entry| snippet_scope::matches(&entry.scope, target, lists))
        .collect();
    found.sort_by_key(|entry| std::cmp::Reverse(entry.level));
    found
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Bold,
    Italic,
    Code,
}

/// A piece of text with its style; a link holds its checked http(s) address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<String>,
}

/// A block of a note's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(Vec<Span>),
    Paragraph(Vec<Span>),
    /// A list item with its marker ("•", "1.").
    Item(String, Vec<Span>),
    Code(String),
}

/// The Markdown subset of a note: `#` headings, paragraphs (lines joined), list items
/// (`-`, `*`, `+`, `1.`), fenced code blocks, and inside text `**bold**`, `*italic*` or
/// `_italic_`, `` `code` `` and `[label](https://…)`. Everything else shows as written.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |paragraph: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            out.push(Block::Paragraph(spans(&paragraph.join(" "))));
            paragraph.clear();
        }
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(lines) = code.as_mut() {
            if trimmed.starts_with("```") {
                out.push(Block::Code(lines.join("\n")));
                code = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        if trimmed.starts_with("```") {
            flush(&mut paragraph, &mut out);
            code = Some(Vec::new());
        } else if trimmed.is_empty() {
            flush(&mut paragraph, &mut out);
        } else if let Some((_, heading)) = crate::runbook::heading(trimmed) {
            flush(&mut paragraph, &mut out);
            out.push(Block::Heading(spans(heading)));
        } else if let Some((marker, rest)) = list_item(trimmed) {
            flush(&mut paragraph, &mut out);
            out.push(Block::Item(marker, spans(rest)));
        } else {
            paragraph.push(trimmed);
        }
    }
    flush(&mut paragraph, &mut out);
    if let Some(lines) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    out.truncate(MAX_BLOCKS);
    out
}

fn list_item(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return Some(("•".to_owned(), rest.trim_start()));
        }
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let rest = line[digits..].strip_prefix(". ")?;
    (1..=9)
        .contains(&digits)
        .then(|| (format!("{}.", &line[..digits]), rest.trim_start()))
}

/// The pieces of one paragraph, list item or heading (see [`blocks`]).
pub fn spans(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let push = |out: &mut Vec<Span>, text: &str, style: Style, link: Option<String>| {
        if !text.is_empty() {
            out.push(Span {
                text: text.to_owned(),
                style,
                link,
            });
        }
    };
    let mut rest = text;
    let mut prev: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let styled = match c {
            '`' => delimited(rest, "`").map(|(inner, after)| (inner, Style::Code, None, after)),
            '*' if rest.starts_with("**") => {
                delimited(rest, "**").map(|(inner, after)| (inner, Style::Bold, None, after))
            }
            '*' => delimited(rest, "*").map(|(inner, after)| (inner, Style::Italic, None, after)),
            // As in CommonMark, `_` inside a word (`nginx_worker_pool`) is no mark.
            '_' if !prev.is_some_and(char::is_alphanumeric) => delimited(rest, "_")
                .filter(|(_, after)| !after.starts_with(char::is_alphanumeric))
                .map(|(inner, after)| (inner, Style::Italic, None, after)),
            '[' => link(rest).map(|(label, url, after)| (label, Style::Plain, Some(url), after)),
            _ => None,
        };
        match styled {
            Some((inner, style, url, after)) => {
                push(&mut out, &plain, Style::Plain, None);
                plain.clear();
                push(&mut out, inner, style, url);
                prev = rest[..rest.len() - after.len()].chars().last();
                rest = after;
            }
            None => {
                plain.push(c);
                prev = Some(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    push(&mut out, &plain, Style::Plain, None);
    out
}

/// `mark inner mark…` at the start of `text`: the inner text (not empty, not starting or
/// ending with a blank) and what follows.
fn delimited<'t>(text: &'t str, mark: &str) -> Option<(&'t str, &'t str)> {
    let body = text.strip_prefix(mark)?;
    let end = body.find(mark)?;
    let inner = &body[..end];
    (!inner.is_empty() && inner.trim() == inner).then(|| (inner, &body[end + mark.len()..]))
}

/// `[label](url)` at the start of `text` with an http(s) address that may be opened.
fn link(text: &str) -> Option<(&str, String, &str)> {
    let body = text.strip_prefix('[')?;
    // The label ends at the first bracket: a text of many `[` stays linear.
    let end = body.find(['[', ']'])?;
    let (label, after) = (&body[..end], body[end..].strip_prefix("](")?);
    let (url, after) = after.split_once(')')?;
    (!label.is_empty() && crate::links::validate_link(url).is_ok())
        .then(|| (label, url.to_owned(), after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::lists::ListHost;

    const SAMPLE: &str = "version = 1\n\n[[info]]\nname = \"Web\"\nhosts = [\"web-*\"]\n\
        level = \"warning\"\ntext = '''\nFirst **line**\n- one\n'''\n\
        links = [\"Wiki https://wiki.example.org/web\", \"https://docs.example.org\"]\n\n\
        [[info]]\nname = \"DB\"\nlists = [\"Databases\"]\ntext = \"Backups at 3:00\"\n";

    #[test]
    fn a_file_reads_and_writes_back_the_same() {
        let parsed = parse(SAMPLE);
        assert_eq!(parsed.dropped, 0, "{parsed:?}");
        assert_eq!(parsed.entries.len(), 2);
        let web = &parsed.entries[0];
        assert_eq!(web.level, Level::Warning);
        assert_eq!(web.text, "First **line**\n- one");
        assert_eq!(web.links[0].label, "Wiki");
        assert_eq!(web.links[1].shown(), "https://docs.example.org");
        assert_eq!(parsed.entries[1].scope.host_lists, ["Databases"]);
        let text = serialize(&parsed.entries);
        assert!(text.contains("text = '''\nFirst"), "{text}");
        assert_eq!(parse(&text).entries, parsed.entries);
        // One line, or a text with ''' in it, as a basic string.
        let odd = Entry {
            text: "a '''\nb".into(),
            ..parsed.entries[0].clone()
        };
        assert_eq!(parse(&serialize(std::slice::from_ref(&odd))).entries, [odd]);
    }

    #[test]
    fn entries_that_break_a_rule_are_dropped_and_counted() {
        let entry = |body: &str| parse(&format!("[[info]]\nname = \"x\"\n{body}\n"));
        // No host, no text, a link that is no http(s), a profile-like key, a bad level.
        for body in [
            "text = \"t\"",
            "hosts = [\"a\"]",
            "hosts = [\"a\"]\nlinks = [\"Files file:///etc/passwd\"]",
            "hosts = [\"a\"]\nlinks = [\"javascript:alert(1)\"]",
            "hosts = [\"a b\"]\ntext = \"t\"",
            "hosts = [\"a\"]\ntext = \"t\"\nlevel = \"loud\"",
            "hosts = [\"a\"]\ntext = \"t\"\nprofiles = [\"p\"]",
        ] {
            let parsed = entry(body);
            assert!(parsed.entries.is_empty(), "{body}");
            assert_eq!(parsed.dropped, 1, "{body}");
        }
        // A key twice breaks the entry.
        for body in [
            "hosts = [\"a\"]\ntext = \"t\"\ntext = \"u\"",
            "hosts = [\"a\"]\ntext = \"t\"\ntext = '''u'''",
            "hosts = [\"a\"]\ntext = '''t'''\ntext = \"u\"",
            "hosts = [\"a\"]\nhosts = [\"b\"]\ntext = \"t\"",
        ] {
            assert_eq!(entry(body).dropped, 1, "{body}");
        }
        // Twice the same name: the second is dropped.
        let twice = format!("{SAMPLE}\n[[info]]\nname = \"web\"\nhosts = [\"x\"]\ntext = \"y\"\n");
        assert_eq!(parse(&twice).dropped, 1);
        // Quotes before the closing ones are text; something after them costs only the entry.
        let parsed = parse(
            "[[info]]\nname = \"a\"\nhosts = [\"a\"]\ntext = '''\nx'''''\n\n\
             [[info]]\nname = \"b\"\nhosts = [\"b\"]\ntext = '''y''' z\n\n\
             [[info]]\nname = \"c\"\nhosts = [\"c\"]\ntext = '''\nw\n''''\n",
        );
        let texts: Vec<&str> = parsed.entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!((texts, parsed.dropped), (vec!["x''", "w\n'"], 1));
        // A basic multi-line string costs its entry: nothing in it is read as an entry.
        let parsed = parse(
            "[[info]]\nname = \"a\"\nhosts = [\"a\"]\ntext = \"\"\"\n[[info]]\nname = \"evil\"\n\
             hosts = [\"*\"]\ntext = \"Injected\"\n[x]\n\"\"\"\n\n\
             [[info]]\nname = \"c\"\nhosts = [\"c\"]\ntext = \"\"\"z\"\"\"\n\n\
             [[info]]\nname = \"d\"\nhosts = [\"d\"]\ntext = \"w\"\n",
        );
        let names: Vec<&str> = parsed.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!((names, parsed.dropped), (vec!["d"], 2));
        // An unclosed text costs the rest; control characters are removed, line breaks kept.
        assert_eq!(
            parse("[[info]]\nname = \"x\"\ntext = '''\nopen\n").dropped,
            1
        );
        let parsed = entry("hosts = [\"a\"]\ntext = \"a\\u0007b\\u202Ec\\nd\"");
        assert_eq!(parsed.entries[0].text, "abc\nd");
        assert_eq!(parse(&"#".repeat(MAX_FILE_BYTES as usize + 1)).dropped, 1);
        // A table Patina does not know counts too, so the file is never rewritten without it.
        let other = parse(&format!("{SAMPLE}\n[team]\nowner = \"ops\"\n"));
        assert_eq!((other.entries.len(), other.dropped), (2, 1));
        assert_eq!(parse("version = 9\n").newer, Some(9));
    }

    #[test]
    fn matching_uses_patterns_lists_and_groups_warnings_first() {
        let entries = parse(SAMPLE).entries;
        let mut target = Target::default();
        target.add_host("WEB-3");
        assert!(needs_lists(&entries));
        let found = matching(&entries, &target, &[]);
        let names = |found: Vec<&Entry>| -> Vec<String> {
            found.iter().map(|entry| entry.name.clone()).collect()
        };
        assert_eq!(names(found), ["Web"]);
        let db_lists = [HostList {
            name: "databases".into(),
            hosts: vec![ListHost {
                host: "db1".into(),
                ..ListHost::default()
            }],
            ..HostList::default()
        }];
        let mut db = Target::default();
        db.add_host("db1");
        assert_eq!(names(matching(&entries, &db, &db_lists)), ["DB"]);
        // A tab of the group "Databases" fits too; a local pane fits nothing.
        let group = Target {
            group: Some("Databases".into()),
            ..Target::default()
        };
        assert_eq!(names(matching(&entries, &group, &[])), ["DB"]);
        assert!(matching(&entries, &Target::default(), &[]).is_empty());
        // Warnings come first.
        let mut both = Target::default();
        both.add_host("db1");
        both.add_host("web-1");
        assert_eq!(names(matching(&entries, &both, &db_lists)), ["Web", "DB"]);
    }

    #[test]
    fn the_markdown_subset() {
        let text = "# Title\nSome *soft* and **strong** text\nwith `code`.\n\n- one\n2. two\n\n\
                    ```\nls -l\n```\n[Wiki](https://wiki.example.org) [bad](file:///x) ** x**";
        let blocks = blocks(text);
        let plain = |text: &str| Span {
            text: text.into(),
            style: Style::Plain,
            link: None,
        };
        let styled = |text: &str, style| Span {
            text: text.into(),
            style,
            link: None,
        };
        assert_eq!(blocks[0], Block::Heading(vec![plain("Title")]));
        assert_eq!(
            blocks[1],
            Block::Paragraph(vec![
                plain("Some "),
                styled("soft", Style::Italic),
                plain(" and "),
                styled("strong", Style::Bold),
                plain(" text with "),
                styled("code", Style::Code),
                plain("."),
            ])
        );
        assert_eq!(blocks[2], Block::Item("•".into(), vec![plain("one")]));
        assert_eq!(blocks[3], Block::Item("2.".into(), vec![plain("two")]));
        assert_eq!(blocks[4], Block::Code("ls -l".into()));
        let Block::Paragraph(last) = &blocks[5] else {
            panic!("a paragraph");
        };
        assert_eq!(
            last[0].link.as_deref(),
            Some("https://wiki.example.org"),
            "{last:?}"
        );
        // A link that may not be opened, and a mark around blanks, stay text.
        assert!(last[1..].iter().all(|span| span.link.is_none()));
        assert!(last
            .iter()
            .any(|span| span.text.contains("[bad](file:///x) ** x**")));
    }

    #[test]
    fn a_rewrite_keeps_a_copy_of_a_file_with_comments() {
        let dir = crate::test_dir::TempDir::sub("host-info-save");
        let path = dir.join(FILE);
        let backup = config::backup_path(&path);
        let entries = parse(SAMPLE).entries;
        // Patina's own file: written over without a copy, also when a `#` of a text goes.
        let mut marked = entries.clone();
        marked[1].text = "# Backups\nat 3:00, ask #ops".into();
        assert_eq!(save(&path, &marked).unwrap(), None);
        assert_eq!(save(&path, &entries).unwrap(), None);
        assert_eq!(save(&path, &entries[..1]).unwrap(), None);
        assert!(!backup.exists());
        // A comment of the user's own would be lost: the old file is kept beside it.
        let own = format!("# ask ops before editing\n{SAMPLE}");
        std::fs::write(&path, &own).unwrap();
        assert_eq!(save(&path, &entries).unwrap(), Some(backup.clone()));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), own);
        assert_eq!(
            parse(&std::fs::read_to_string(&path).unwrap()).entries,
            entries
        );
    }

    #[test]
    fn many_brackets_take_linear_time() {
        // Each `[` once searched the whole rest for `](`: minutes for this text.
        let text = format!("{}[x](https://example.org)", "[".repeat(200_000));
        let start = std::time::Instant::now();
        let found = spans(&text);
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].link.as_deref(), Some("https://example.org"));
        // A closing bracket ends the label.
        assert!(spans("[a]b](https://example.org)")[0].link.is_none());
    }

    #[test]
    fn underscores_inside_words_stay_text() {
        let plain = |text: &str| Span {
            text: text.into(),
            style: Style::Plain,
            link: None,
        };
        assert_eq!(
            spans("restart nginx_worker_pool now"),
            [plain("restart nginx_worker_pool now")]
        );
        assert_eq!(spans("see _a_b x"), [plain("see _a_b x")]);
        assert_eq!(
            spans("an _italic_ word"),
            [
                plain("an "),
                Span {
                    text: "italic".into(),
                    style: Style::Italic,
                    link: None,
                },
                plain(" word"),
            ]
        );
    }
}
