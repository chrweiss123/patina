// SPDX-License-Identifier: GPL-3.0-or-later
//! Snippets: named pieces of text for the shell, inserted into a pane from the
//! command palette or the context menu.
//!
//! A snippet has a name, a text, an optional description and a flag "send Enter".
//! The text may hold placeholders `{{name}}`; before the snippet is inserted the
//! user is asked for a value for each distinct placeholder (see `snippet_card.rs`).
//!
//! This module is pure data and logic: the model and its limits, the placeholder
//! scanner, the cleaning of typed values, the final text, and the file
//! `snippets.toml` (the same small TOML subset as `config.toml`, array of tables
//! `[[snippet]]`). The app sends the text through the same path as pasted text
//! (broadcast, the live host guard, bracketed paste), the settings page edits the
//! list.
//!
//! Security: a placeholder value is inserted verbatim, but it can never carry a
//! line break or another control character (they are removed when the value is
//! typed and again when the text is built), so a value cannot add a second command
//! to the text the user wrote. Snippets are stored in plain text: no secrets in them.
//! Broken files never crash Patina; entries that cannot be used are dropped with one
//! notice. Nothing but counts and kinds is ever logged.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::cleantext::same_name;
use crate::config::{self, Line, Value};
use crate::formats::{self, Kind as Format};
use crate::i18n::{fill, tr};

/// Most snippets kept from the file.
pub const MAX_SNIPPETS: usize = 200;
/// Largest snippets file that is read (and written): 200 snippets of 8 KB each, with their escapes, need more than
/// the 1 MiB of the config file.
pub const MAX_FILE_BYTES: u64 = 2 << 20;
/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Longest description, in characters.
pub const MAX_DESCRIPTION_CHARS: usize = 120;
/// Longest text, in bytes.
pub const MAX_TEXT_BYTES: usize = 8 * 1024;
/// Most distinct placeholders in one text (the input card has one field for each).
pub const MAX_PLACEHOLDERS: usize = 12;
/// Longest placeholder name, in characters.
pub const MAX_PLACEHOLDER_CHARS: usize = 31;
/// Longest placeholder value, in characters.
pub const MAX_VALUE_CHARS: usize = 512;
/// Characters of the preview line.
pub const PREVIEW_CHARS: usize = 120;

/// The text of a new snippet: it shows how a placeholder works.
const STARTER_TEXT: &str = "echo \"Hello, {{name}}\"";

/// One snippet as stored in `snippets.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snippet {
    /// Unique (case-insensitive), 1..=60 characters, no control or bidirectional characters.
    pub name: String,
    /// One line, at most 120 characters; may be empty.
    pub description: String,
    /// 1..=8 KiB; line breaks and tabs, no other control characters; `\n` as line break.
    pub text: String,
    /// Press Enter after the text.
    pub enter: bool,
    /// Where it is offered (see `snippet_scope.rs`); empty: everywhere.
    pub scope: crate::snippet_scope::Scope,
}

/// All snippets, in the order the user keeps them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snippets {
    pub list: Vec<Snippet>,
}

impl Snippets {
    pub fn get(&self, name: &str) -> Option<&Snippet> {
        self.list.iter().find(|snippet| snippet.name == name)
    }

    /// The snippet called `name`: exactly, else ignoring case (names are unique that way), as a
    /// name typed elsewhere (a rule's snippet) may differ in case.
    pub fn named(&self, name: &str) -> Option<&Snippet> {
        self.get(name).or_else(|| {
            self.list
                .iter()
                .find(|snippet| same_name(&snippet.name, name))
        })
    }

    /// Whether `name` is taken by a snippet other than the one at `except`.
    pub fn name_taken(&self, name: &str, except: Option<usize>) -> bool {
        self.list
            .iter()
            .enumerate()
            .any(|(index, snippet)| Some(index) != except && same_name(&snippet.name, name))
    }

    /// A free name starting with `base`: `base`, `base 2`, `base 3`, ...
    pub fn free_name(&self, base: &str) -> String {
        let base = sanitize_name(base).unwrap_or_else(|| "Snippet".to_owned());
        crate::cleantext::free_name(&base, MAX_NAME_CHARS, |name| self.name_taken(name, None))
    }

    /// Adds a new snippet with the starter text; returns its index (`None`: the list is full).
    pub fn add_new(&mut self) -> Option<usize> {
        if self.list.len() >= MAX_SNIPPETS {
            return None;
        }
        let name = self.free_name(tr("New snippet"));
        self.list.push(Snippet {
            name,
            description: String::new(),
            text: STARTER_TEXT.to_owned(),
            enter: false,
            scope: Default::default(),
        });
        Some(self.list.len() - 1)
    }

    /// Adds a copy of the snippet at `index` under a free name right behind it; returns its index.
    pub fn duplicate(&mut self, index: usize) -> Option<usize> {
        if self.list.len() >= MAX_SNIPPETS {
            return None;
        }
        let mut copy = self.list.get(index)?.clone();
        copy.name = self.free_name(&format!("{} {}", copy.name, tr("copy")));
        self.list.insert(index + 1, copy);
        Some(index + 1)
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.list.len() {
            return false;
        }
        self.list.remove(index);
        true
    }

    /// Renames the snippet at `index`. `Err` says why not.
    pub fn rename(&mut self, index: usize, raw: &str) -> Result<(), NameProblem> {
        let name = sanitize_name(raw).ok_or(NameProblem::Empty)?;
        if self.name_taken(&name, Some(index)) {
            return Err(NameProblem::Taken);
        }
        if let Some(snippet) = self.list.get_mut(index) {
            snippet.name = name;
        }
        Ok(())
    }

    /// Moves the snippet at `index` one place up (`delta < 0`) or down; returns its new index.
    pub fn shift(&mut self, index: usize, delta: isize) -> Option<usize> {
        let target = index
            .checked_add_signed(delta)
            .filter(|target| *target < self.list.len() && index < self.list.len())?;
        self.list.swap(index, target);
        Some(target)
    }

    /// Brings values from the UI into their limits (the file reader does the full check).
    pub fn limited(&mut self) {
        self.list.truncate(MAX_SNIPPETS);
    }

    /// A profile was renamed: the scopes that name it follow.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        for snippet in &mut self.list {
            changed |= snippet.scope.rename_profile(old, new);
        }
        changed
    }

    /// A host list was renamed: the scopes that name it follow.
    pub fn rename_host_list(&mut self, old: &str, new: &str) -> bool {
        let mut changed = false;
        for snippet in &mut self.list {
            changed |= snippet.scope.rename_host_list(old, new);
        }
        changed
    }
}

// ---------------------------------------------------------------------------
// Names and texts
// ---------------------------------------------------------------------------

/// Why a name is not usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Taken,
}

impl NameProblem {
    pub fn message(self) -> &'static str {
        match self {
            NameProblem::Empty => tr("The name must not be empty."),
            NameProblem::Taken => tr("Another snippet already has this name."),
        }
    }
}

/// A line of plain text: control and bidirectional formatting characters removed, white
/// space collapsed, at most `max` characters.
fn one_line(raw: &str, max: usize) -> String {
    crate::cleantext::one_line(raw)
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// A name made harmless for one line (see [`one_line`]); `None` if nothing is left.
pub fn sanitize_name(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NAME_CHARS)
}

/// A description made harmless for one line; may be empty.
pub fn sanitize_description(raw: &str) -> String {
    one_line(raw, MAX_DESCRIPTION_CHARS)
}

/// Whether a name read from the file can be used as it is (it is not cleaned up there:
/// an entry with a doubtful name is dropped, so nothing changes silently).
fn name_ok(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_NAME_CHARS
        && !trimmed.chars().any(crate::cleantext::is_hidden)
}

/// The text of the editor as it is stored: `\r\n` and `\r` become `\n`, control characters
/// other than line breaks and tabs are removed.
pub fn clean_text(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

/// Why a text cannot be stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextProblem {
    Empty,
    TooLong,
    TooManyPlaceholders,
}

impl TextProblem {
    pub fn message(self) -> &'static str {
        match self {
            TextProblem::Empty => tr("The text must not be empty."),
            TextProblem::TooLong => tr("The text is too long (at most 8 KB)."),
            TextProblem::TooManyPlaceholders => tr("Too many different placeholders (at most 12)."),
        }
    }
}

/// Checks a (cleaned) text against the limits.
pub fn check_text(text: &str) -> Result<(), TextProblem> {
    if text.trim().is_empty() {
        return Err(TextProblem::Empty);
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(TextProblem::TooLong);
    }
    if placeholders(text).len() > MAX_PLACEHOLDERS {
        return Err(TextProblem::TooManyPlaceholders);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Placeholders
// ---------------------------------------------------------------------------

/// A piece of a snippet's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Segment {
    Text(String),
    /// `{{name}}`, with the name as it is written (without the braces and the blanks around it).
    Placeholder(String),
}

/// Whether `name` is a placeholder name: a letter or `_`, then up to 30 letters, digits,
/// `_`, `-` or spaces (ASCII letters and digits).
pub fn valid_placeholder_name(name: &str) -> bool {
    let mut chars = name.chars();
    let first = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first
        && name.chars().count() <= MAX_PLACEHOLDER_CHARS
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' '))
}

/// Splits a text into plain text and placeholders. `{{name}}` is a placeholder when the name
/// (blanks around it ignored) is valid; anything else stays text: an unclosed `{{`, `{{}}`,
/// a name that is not valid or too long. In `{{{x}}}` the first brace is text.
pub fn segments(text: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut literal = String::new();
    let mut at = 0;
    while let Some(found) = text[at..].find("{{") {
        let open = at + found;
        let after = open + 2;
        // The closing braces must come soon: a name is short (blanks around it do not count much).
        let window_end = text[after..]
            .char_indices()
            .nth(MAX_PLACEHOLDER_CHARS + 16)
            .map_or(text.len(), |(index, _)| after + index);
        let name = text[after..window_end]
            .find("}}")
            .map(|close| (&text[after..after + close], after + close + 2));
        match name {
            Some((inner, end)) if valid_placeholder_name(inner.trim()) => {
                literal.push_str(&text[at..open]);
                if !literal.is_empty() {
                    out.push(Segment::Text(std::mem::take(&mut literal)));
                }
                out.push(Segment::Placeholder(inner.trim().to_owned()));
                at = end;
            }
            _ => {
                // One brace is text; the next one may still open a placeholder.
                literal.push_str(&text[at..=open]);
                at = open + 1;
            }
        }
    }
    literal.push_str(&text[at..]);
    if !literal.is_empty() {
        out.push(Segment::Text(literal));
    }
    out
}

/// The distinct placeholder names of a text, in order of appearance.
pub fn placeholders(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    segments(text)
        .into_iter()
        .filter_map(|segment| match segment {
            Segment::Placeholder(name) => seen.insert(name.clone()).then_some(name),
            Segment::Text(_) => None,
        })
        .collect()
}

/// A typed value made safe: control characters (line breaks, Escape, ...) other than the tab
/// are removed, and at most 512 characters are kept. The flag says whether anything was removed.
pub fn sanitize_value(raw: &str) -> (String, bool) {
    let mut changed = false;
    let mut out = String::new();
    let mut kept = 0;
    for c in raw.chars() {
        if (c.is_control() && c != '\t') || crate::cleantext::is_invisible_format(c) {
            changed = true;
        } else if kept >= MAX_VALUE_CHARS {
            // Everything after the limit is dropped; no need to look at it (a paste can be megabytes).
            return (out, true);
        } else {
            out.push(c);
            kept += 1;
        }
    }
    (out, changed)
}

/// The text with every placeholder replaced by its value (verbatim, but cleaned again: a value
/// never carries a control character); a placeholder without a value becomes empty. The
/// replaced text is not scanned again, so a value such as `{{x}}` stays as typed.
pub fn render(text: &str, values: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    for segment in segments(text) {
        match segment {
            Segment::Text(text) => out.push_str(&text),
            Segment::Placeholder(name) => {
                if let Some(value) = values.get(&name) {
                    out.push_str(&sanitize_value(value).0);
                }
            }
        }
    }
    out
}

/// What is sent to the pane: the final text and whether Enter follows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Insertion {
    pub text: String,
    pub enter: bool,
}

/// The insertion for `snippet` with the given placeholder values.
pub fn insertion(snippet: &Snippet, values: &HashMap<String, String>) -> Insertion {
    Insertion {
        text: render(&snippet.text, values),
        enter: snippet.enter,
    }
}

/// One line of plain text that shows `insertion`: line breaks as `↵`, tabs as `⇥`, other control
/// characters left out (a paste never sends them, see `keys::dropped_from_paste`), "⏎" at the
/// end if Enter is sent, shortened to `max` characters. Bidi controls and invisible format
/// characters are sent, so they show as "�" (as in the live host confirmation): the preview
/// never looks cleaner than what is sent.
pub fn preview_line(insertion: &Insertion, max: usize) -> String {
    let mut line: String = insertion
        .text
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' => Some('↵'),
            '\t' => Some('⇥'),
            c if crate::cleantext::is_invisible_format(c) => Some('\u{FFFD}'),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    if insertion.enter {
        line.push_str(" ⏎");
    }
    if line.chars().count() > max {
        line = line.chars().take(max.saturating_sub(1)).collect();
        line.push('…');
    }
    line
}

/// The hint of a snippet in the palette: its description, else the first line of its text.
pub fn hint_of(snippet: &Snippet) -> String {
    let description = sanitize_description(&snippet.description);
    if !description.is_empty() {
        return description;
    }
    snippet
        .text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(crate::palette_entries::plain)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// The file
// ---------------------------------------------------------------------------

/// `snippets.toml` next to the config file (`$XDG_CONFIG_HOME/patina/`).
pub fn path_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("snippets.toml")
}

/// What was wrong with an entry that was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fault {
    Name,
    Duplicate,
    Text,
    Placeholders,
    Value,
    Scope,
}

impl Fault {
    fn reason(self) -> &'static str {
        match self {
            Fault::Name => tr("name missing, empty or too long"),
            Fault::Duplicate => tr("name used twice"),
            Fault::Text => tr("text missing, empty, too long or with control characters"),
            Fault::Placeholders => tr("too many placeholders"),
            Fault::Value => tr("a value of the wrong kind"),
            Fault::Scope => tr("scope with invalid or too many entries"),
        }
    }
}

/// An entry as it was read, before it is checked.
#[derive(Default)]
struct Raw {
    name: Option<Value>,
    description: Option<Value>,
    text: Option<Value>,
    enter: Option<Value>,
    hosts: Option<Value>,
    host_lists: Option<Value>,
    profiles: Option<Value>,
    local: Option<Value>,
    seen: HashSet<String>,
}

/// The result of reading the file text.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub snippets: Snippets,
    /// What could not be used (`entries`: `[[snippet]]` entries seen).
    report: config::FileReport<Fault>,
}

impl Parsed {
    /// Whether rewriting the file would drop anything it holds.
    pub fn lossy(&self) -> bool {
        self.report.lossy()
    }

    /// How many entries were dropped.
    #[cfg(test)]
    pub fn dropped(&self) -> usize {
        self.report.dropped()
    }

    /// The hints for the user (already translated); empty for a clean file.
    pub fn notices(&self) -> Vec<String> {
        let texts = config::ReportTexts {
            syntax: tr(
                "The snippets file has lines that were not understood; they are ignored ({count}).",
            ),
            unknown: tr(
                "The snippets file has unknown sections or settings; they are ignored ({count}).",
            ),
            faults: tr(
                "Snippets ignored because of problems in the snippets file: {count} ({reasons}).",
            ),
            over_limit: tr("There are more than {count} snippets; the rest is ignored."),
            max: MAX_SNIPPETS,
            kind: Format::Snippets,
        };
        self.report.notices(&texts, Fault::reason)
    }

    /// A line for the log: counts only, never a name or a text.
    pub fn log_line(&self) -> String {
        self.report.log_line("snippets")
    }
}

/// Reads the text of a snippets file. Never fails: what cannot be used is counted and dropped.
pub fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut raw: Option<Raw> = None;
    // Content of a section Patina does not know is skipped.
    let mut skipping = false;
    let mut names: HashSet<String> = HashSet::new();
    let lines: Vec<&str> = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .lines()
        .collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        index += 1;
        // An array may go on in the next lines; a broken one costs only its own lines.
        let parsed_line = match config::parse_line(line) {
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
        match parsed_line {
            None if config::is_header_line(line) => {
                // A header that is not understood: the entry before it ends, and its keys are skipped.
                finish(&mut raw, &mut parsed, &mut names);
                skipping = true;
                parsed.report.syntax_errors += 1;
            }
            None | Some(Line::ArrayStart(..)) => parsed.report.syntax_errors += 1,
            Some(Line::Blank) => {}
            Some(Line::Table(_)) => {
                finish(&mut raw, &mut parsed, &mut names);
                skipping = true;
                parsed.report.unknown += 1;
            }
            Some(Line::TableArray(name)) => {
                finish(&mut raw, &mut parsed, &mut names);
                skipping = name != "snippet";
                if skipping {
                    parsed.report.unknown += 1;
                } else {
                    raw = Some(Raw::default());
                }
            }
            Some(Line::Pair(key, value)) => {
                let Some(entry) = raw.as_mut().filter(|_| !skipping) else {
                    if skipping {
                        // The content of an unknown section.
                    } else if key == "version" {
                        parsed.report.version(Format::Snippets, &value);
                    } else {
                        // A setting outside any entry.
                        parsed.report.unknown += 1;
                    }
                    continue;
                };
                if !entry.seen.insert(key.clone()) {
                    // A second one of the same key is ignored.
                    parsed.report.unknown += 1;
                    continue;
                }
                match key.as_str() {
                    "name" => entry.name = Some(value),
                    "description" => entry.description = Some(value),
                    "text" => entry.text = Some(value),
                    "enter" => entry.enter = Some(value),
                    "hosts" => entry.hosts = Some(value),
                    "host_lists" => entry.host_lists = Some(value),
                    "profiles" => entry.profiles = Some(value),
                    "local" => entry.local = Some(value),
                    _ => parsed.report.unknown += 1,
                }
            }
        }
    }
    finish(&mut raw, &mut parsed, &mut names);
    parsed
}

/// Checks the entry that was just read and keeps or drops it.
fn finish(raw: &mut Option<Raw>, parsed: &mut Parsed, names: &mut HashSet<String>) {
    let Some(raw) = raw.take() else {
        return;
    };
    parsed.report.entries += 1;
    let mut fault = |fault: Fault| *parsed.report.faults.entry(fault).or_insert(0) += 1;
    let Some(Value::Str(name)) = raw.name else {
        return fault(Fault::Name);
    };
    if !name_ok(&name) {
        return fault(Fault::Name);
    }
    let name = name.trim().to_owned();
    let Some(Value::Str(text)) = raw.text else {
        return fault(Fault::Text);
    };
    // A control character other than a line break or a tab is not cleaned away here: the entry is dropped.
    let cleaned = clean_text(&text);
    if cleaned.chars().count()
        != text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .count()
    {
        return fault(Fault::Text);
    }
    match check_text(&cleaned) {
        Err(TextProblem::TooManyPlaceholders) => return fault(Fault::Placeholders),
        Err(_) => return fault(Fault::Text),
        Ok(()) => {}
    }
    let description = match raw.description {
        None => String::new(),
        Some(Value::Str(text)) => sanitize_description(&text),
        Some(_) => return fault(Fault::Value),
    };
    let enter = match raw.enter {
        None => false,
        Some(Value::Bool(flag)) => flag,
        Some(_) => return fault(Fault::Value),
    };
    let mut scope = crate::snippet_scope::Scope::default();
    for (value, items) in [
        (raw.hosts, &mut scope.hosts),
        (raw.host_lists, &mut scope.host_lists),
        (raw.profiles, &mut scope.profiles),
    ] {
        match value {
            None => {}
            Some(Value::Array(list)) => *items = list,
            Some(_) => return fault(Fault::Value),
        }
    }
    scope.local = match raw.local {
        None => false,
        Some(Value::Bool(flag)) => flag,
        Some(_) => return fault(Fault::Value),
    };
    // A scope that cannot be used drops the entry: offering it everywhere instead would widen it silently.
    if scope.check().is_err() {
        return fault(Fault::Scope);
    }
    if !names.insert(name.to_lowercase()) {
        return fault(Fault::Duplicate);
    }
    if parsed.snippets.list.len() >= MAX_SNIPPETS {
        names.remove(&name.to_lowercase());
        parsed.report.over_limit += 1;
        return;
    }
    parsed.snippets.list.push(Snippet {
        name,
        description,
        text: cleaned,
        enter,
        scope,
    });
}

/// The text of the file for a list of snippets.
#[cfg(test)]
pub fn serialize(snippets: &Snippets) -> String {
    serialize_capped(snippets).0
}

/// The notice for `omitted` snippets left out of a full file (see [`serialize_capped`]).
pub fn file_full_text(omitted: usize) -> String {
    crate::i18n::count_text(
        omitted,
        "The snippets file is full: 1 snippet was not saved. Delete some large snippets.",
        "The snippets file is full: {count} snippets were not saved. Delete some large snippets.",
    )
}

/// The file content, and how many snippets did not fit under [`MAX_FILE_BYTES`] (they are left out, so that a
/// file Patina wrote is always one Patina reads back; with the limits of a snippet this needs many large ones).
pub fn serialize_capped(snippets: &Snippets) -> (String, usize) {
    let mut omitted = 0;
    let mut out = formats::header_with_version(
        "# Patina snippets. Plain text: do not store secrets here.\n\
         # Insert them from the command palette (Ctrl+Shift+P) or the context menu.\n\
         # {{name}} in a text asks for a value before the snippet is inserted.\n\
         # hosts/host_lists/profiles/local limit where a snippet is offered.\n",
        Format::Snippets,
    );
    for snippet in snippets.list.iter().take(MAX_SNIPPETS) {
        let mut entry = String::from("\n[[snippet]]\n");
        entry.push_str(&format!("name = {}\n", config::quote(&snippet.name)));
        if !snippet.description.is_empty() {
            entry.push_str(&format!(
                "description = {}\n",
                config::quote(&snippet.description)
            ));
        }
        entry.push_str(&format!("text = {}\n", config::quote(&snippet.text)));
        entry.push_str(&format!("enter = {}\n", snippet.enter));
        let scope = &snippet.scope;
        for (key, items) in [
            ("hosts", &scope.hosts),
            ("host_lists", &scope.host_lists),
            ("profiles", &scope.profiles),
        ] {
            if !items.is_empty() {
                entry.push_str(&format!("{key} = {}\n", config::array(items)));
            }
        }
        if scope.local {
            entry.push_str("local = true\n");
        }
        if out.len() as u64 + entry.len() as u64 > MAX_FILE_BYTES {
            omitted += 1;
        } else {
            out.push_str(&entry);
        }
    }
    (out, omitted)
}

/// Outcome of reading the file while the program runs.
#[derive(Debug, PartialEq)]
pub enum Reload {
    /// There is no file (any more): keep what is there.
    Missing,
    /// The file cannot be used at all: keep the current snippets and show the notice.
    Unusable(String),
    Loaded(Loaded),
}

#[derive(Debug, PartialEq)]
pub struct Loaded {
    pub snippets: Snippets,
    /// Hints about problems in the file (translated).
    pub notices: Vec<String>,
    /// For the log (counts only), if something was dropped.
    pub log: Option<String>,
}

/// Reads the file at `path`. Never fails and never panics.
pub fn reload_from(path: &Path) -> Reload {
    let bytes = match config::read_capped_to(path, MAX_FILE_BYTES) {
        // A folder that is a file (a broken config folder) holds no snippets file either; saving says so.
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Reload::Missing
        }
        Err(err) => {
            log::warn!("the snippets file could not be read: {:?}", err.kind());
            return Reload::Unusable(fill(
                tr("The snippets file could not be read: {error}"),
                &[("error", &err.to_string())],
            ));
        }
        Ok(bytes) => bytes,
    };
    if bytes.len() as u64 > MAX_FILE_BYTES {
        log::warn!("the snippets file is too large");
        return Reload::Unusable(tr("The snippets file is too large and was ignored.").to_owned());
    }
    let Ok(text) = String::from_utf8(bytes) else {
        log::warn!("the snippets file is not UTF-8 text");
        return Reload::Unusable(
            tr("The snippets file is not valid UTF-8 text and was ignored.").to_owned(),
        );
    };
    let parsed = parse(&text);
    if parsed.report.syntax_errors > 0 && parsed.report.entries == 0 {
        log::warn!("{}", parsed.log_line());
        return Reload::Unusable(
            tr("The snippets file could not be understood; the snippets stay as they are.")
                .to_owned(),
        );
    }
    let log = parsed.lossy().then(|| parsed.log_line());
    Reload::Loaded(Loaded {
        notices: parsed.notices(),
        log,
        snippets: parsed.snippets,
    })
}

/// Atomic, protected save (see `config::save_protected`): a file whose content could not be
/// kept is copied to `snippets.toml.bak` first. The file gets mode 600, its folder 700.
pub fn save(
    path: &Path,
    snippets: &Snippets,
    backups: &mut config::Backups,
) -> Result<config::Saved, config::SaveError> {
    config::save_protected(
        path,
        Format::Snippets,
        backups,
        MAX_FILE_BYTES,
        |text| parse(text).lossy(),
        |file| std::io::Write::write_all(file, serialize_capped(snippets).0.as_bytes()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn snippet(name: &str, text: &str, enter: bool) -> Snippet {
        Snippet {
            name: name.to_owned(),
            description: String::new(),
            text: text.to_owned(),
            enter,
            scope: Default::default(),
        }
    }

    fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn text_seg(text: &str) -> Segment {
        Segment::Text(text.to_owned())
    }

    fn ph(name: &str) -> Segment {
        Segment::Placeholder(name.to_owned())
    }

    use crate::test_dir::TempDir;

    // --- placeholders ---

    #[test]
    fn placeholders_are_found_between_text() {
        assert_eq!(
            segments("ssh {{user}}@{{host}}"),
            [text_seg("ssh "), ph("user"), text_seg("@"), ph("host")]
        );
        assert_eq!(segments("{{a}}{{b}}"), [ph("a"), ph("b")], "adjacent");
        assert_eq!(segments("plain"), [text_seg("plain")]);
        assert_eq!(segments(""), Vec::<Segment>::new());
        assert_eq!(
            segments("{{ spaced name }}"),
            [ph("spaced name")],
            "blanks around the name are ignored"
        );
        assert_eq!(segments("{{_x-1 y}}"), [ph("_x-1 y")]);
        assert_eq!(segments("ü{{ä}}"), [text_seg("ü{{ä}}")], "only ASCII names");
        assert_eq!(
            segments("日本{{a}}語"),
            [text_seg("日本"), ph("a"), text_seg("語")]
        );
    }

    #[test]
    fn placeholder_edge_cases_stay_text() {
        // Unclosed, empty, invalid names.
        assert_eq!(segments("{{x"), [text_seg("{{x")]);
        assert_eq!(segments("a {{ b"), [text_seg("a {{ b")]);
        assert_eq!(segments("{{}}"), [text_seg("{{}}")]);
        assert_eq!(segments("{{  }}"), [text_seg("{{  }}")]);
        assert_eq!(
            segments("{{1abc}}"),
            [text_seg("{{1abc}}")],
            "must not start with a digit"
        );
        assert_eq!(segments("{{a.b}}"), [text_seg("{{a.b}}")]);
        assert_eq!(segments("{{a}b}}"), [text_seg("{{a}b}}")]);
        // Nested and extra braces.
        assert_eq!(segments("{{{x}}}"), [text_seg("{"), ph("x"), text_seg("}")]);
        assert_eq!(
            segments("{{{{x}}}}"),
            [text_seg("{{"), ph("x"), text_seg("}}")]
        );
        assert_eq!(segments("{{a{{b}}"), [text_seg("{{a"), ph("b")]);
        assert_eq!(
            segments("}}{{a}}{{"),
            [text_seg("}}"), ph("a"), text_seg("{{")]
        );
        // A shell variable is not a placeholder.
        assert_eq!(
            segments("echo ${HOME} ${{x}}"),
            [text_seg("echo ${HOME} $"), ph("x")]
        );
    }

    #[test]
    fn long_names_and_long_texts_are_handled() {
        let longest = "a".repeat(MAX_PLACEHOLDER_CHARS);
        assert_eq!(segments(&format!("{{{{{longest}}}}}")), [ph(&longest)]);
        let too_long = "a".repeat(MAX_PLACEHOLDER_CHARS + 1);
        let text = format!("{{{{{too_long}}}}}");
        assert_eq!(segments(&text), [text_seg(&text)]);
        // Very long runs without a match stay linear and keep all text.
        let big = "{{".repeat(20_000);
        let joined: String = segments(&big)
            .into_iter()
            .map(|s| match s {
                Segment::Text(t) => t,
                Segment::Placeholder(n) => n,
            })
            .collect();
        assert_eq!(joined, big);
        let many = "{{a}}".repeat(5_000);
        assert_eq!(placeholders(&many), ["a"]);
    }

    #[test]
    fn a_placeholder_used_twice_is_asked_once() {
        assert_eq!(
            placeholders("{{b}} {{a}} {{b}} {{c}} {{a}}"),
            ["b", "a", "c"]
        );
        assert!(placeholders("no placeholders").is_empty());
        assert_eq!(
            placeholders("{{A}} {{a}}"),
            ["A", "a"],
            "names are case sensitive"
        );
    }

    #[test]
    fn a_huge_paste_is_cut_in_linear_time() {
        let started = std::time::Instant::now();
        let big = "ab\ncd".repeat(1_000_000);
        let (cut, changed) = sanitize_value(&big);
        assert!(changed);
        assert_eq!(cut.chars().count(), MAX_VALUE_CHARS);
        let plain = "x".repeat(5 * 1024 * 1024);
        assert_eq!(sanitize_value(&plain), ("x".repeat(MAX_VALUE_CHARS), true));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "took {:?}",
            started.elapsed()
        );
        // Exactly the limit is not a change.
        assert!(!sanitize_value(&"y".repeat(MAX_VALUE_CHARS)).1);
    }

    #[test]
    fn values_are_cleaned_and_inserted_verbatim() {
        assert_eq!(sanitize_value("plain"), ("plain".to_owned(), false));
        assert_eq!(
            sanitize_value("a\tb"),
            ("a\tb".to_owned(), false),
            "a tab stays"
        );
        assert_eq!(sanitize_value("a\nb\r\nc"), ("abc".to_owned(), true));
        assert_eq!(
            sanitize_value("x\u{1b}[31my\u{7f}z\u{0}"),
            ("x[31myz".to_owned(), true)
        );
        assert_eq!(
            sanitize_value("a\u{202e}b"),
            ("ab".to_owned(), true),
            "bidi controls go"
        );
        assert_eq!(
            sanitize_value("'; rm -rf / #"),
            ("'; rm -rf / #".to_owned(), false),
            "no shell escaping"
        );
        assert_eq!(sanitize_value("ünï ✓"), ("ünï ✓".to_owned(), false));
        let long = "x".repeat(MAX_VALUE_CHARS + 10);
        let (cut, changed) = sanitize_value(&long);
        assert_eq!(cut.chars().count(), MAX_VALUE_CHARS);
        assert!(changed);
    }

    #[test]
    fn the_final_text_replaces_placeholders_once() {
        let s = snippet("x", "scp {{file}} {{host}}:{{file}} # {{missing}}", false);
        let text = render(&s.text, &values(&[("file", "a b.txt"), ("host", "web01")]));
        assert_eq!(text, "scp a b.txt web01:a b.txt # ");
        // A value is not scanned again.
        assert_eq!(
            render("echo {{a}}", &values(&[("a", "{{b}}"), ("b", "no")])),
            "echo {{b}}"
        );
        // A value with a line break cannot add a command, even if it was not cleaned before.
        assert_eq!(
            render("echo {{a}}", &values(&[("a", "1\nrm -rf /\r\u{1b}")])),
            "echo 1rm -rf /"
        );
        // Text the user wrote keeps its line breaks.
        assert_eq!(render("a\nb {{x}}\n", &values(&[("x", "1")])), "a\nb 1\n");
        // Without placeholders the text is unchanged.
        assert_eq!(render("df -h", &HashMap::new()), "df -h");
    }

    #[test]
    fn insertion_carries_the_enter_flag() {
        let s = snippet("x", "ls {{dir}}", true);
        assert_eq!(
            insertion(&s, &values(&[("dir", "/tmp")])),
            Insertion {
                text: "ls /tmp".into(),
                enter: true
            }
        );
        let s = snippet("x", "ls", false);
        assert!(!insertion(&s, &HashMap::new()).enter);
    }

    #[test]
    fn the_preview_is_one_plain_line() {
        let line = |text: &str, enter, max| {
            preview_line(
                &Insertion {
                    text: text.to_owned(),
                    enter,
                },
                max,
            )
        };
        assert_eq!(line("a\nb\tc", false, 50), "a↵b⇥c");
        assert_eq!(line("ls", true, 50), "ls ⏎");
        // Control characters are never sent; bidi controls and invisible format characters are.
        assert_eq!(line("a\u{1b}[31mb\u{202e}", false, 50), "a[31mb\u{FFFD}");
        let cut = line(&"x".repeat(200), false, 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'));
        assert_eq!(line("", false, 10), "");
    }

    #[test]
    fn the_preview_shows_the_invisible_characters_that_are_sent() {
        let s = snippet("x", "ls\u{200B} -l \u{202E}{{dir}}", true);
        let sent = insertion(&s, &values(&[("dir", "/tmp")]));
        assert_eq!(sent.text, "ls\u{200B} -l \u{202E}/tmp");
        assert_eq!(preview_line(&sent, 50), "ls\u{FFFD} -l \u{FFFD}/tmp ⏎");
        // What a paste sends of it still holds both.
        let pasted: String = sent
            .text
            .chars()
            .filter(|&c| !crate::keys::dropped_from_paste(c))
            .collect();
        assert_eq!(pasted, sent.text);
    }

    #[test]
    fn a_hint_is_the_description_or_the_first_line() {
        let mut s = snippet("x", "\n  first line\nsecond", false);
        assert_eq!(hint_of(&s), "first line");
        s.description = "does things".into();
        assert_eq!(hint_of(&s), "does things");
        s.description = "\u{1b}".into();
        assert_eq!(hint_of(&s), "first line");
    }

    // --- names and texts ---

    #[test]
    fn names_are_made_harmless() {
        assert_eq!(sanitize_name("  a \t b\n"), Some("a b".to_owned()));
        assert_eq!(sanitize_name("\u{1b}\u{202e}"), None);
        assert_eq!(sanitize_name(""), None);
        assert_eq!(
            sanitize_name(&"x".repeat(100)).unwrap().chars().count(),
            MAX_NAME_CHARS
        );
        assert_eq!(sanitize_description("a\nb"), "a b");
        assert_eq!(
            sanitize_description(&"y".repeat(500)).chars().count(),
            MAX_DESCRIPTION_CHARS
        );
    }

    #[test]
    fn texts_are_cleaned_and_checked() {
        assert_eq!(clean_text("a\r\nb\rc\u{1b}d\te"), "a\nb\ncd\te");
        assert_eq!(check_text("ls"), Ok(()));
        assert_eq!(check_text(""), Err(TextProblem::Empty));
        assert_eq!(check_text(" \n\t"), Err(TextProblem::Empty));
        assert_eq!(check_text(&"x".repeat(MAX_TEXT_BYTES)), Ok(()));
        assert_eq!(
            check_text(&"x".repeat(MAX_TEXT_BYTES + 1)),
            Err(TextProblem::TooLong)
        );
        let many: String = (0..=MAX_PLACEHOLDERS)
            .map(|i| format!("{{{{p{i}}}}}"))
            .collect();
        assert_eq!(check_text(&many), Err(TextProblem::TooManyPlaceholders));
        let same: String = (0..50).map(|_| "{{p}}").collect();
        assert_eq!(
            check_text(&same),
            Ok(()),
            "the same placeholder twice counts once"
        );
    }

    #[test]
    fn the_list_adds_duplicates_renames_moves_and_removes() {
        let mut list = Snippets::default();
        let a = list.add_new().unwrap();
        let b = list.add_new().unwrap();
        assert_eq!(
            (list.list[a].name.as_str(), list.list[b].name.as_str()),
            ("New snippet", "New snippet 2")
        );
        assert_eq!(list.list[a].text, STARTER_TEXT);
        assert_eq!(check_text(&list.list[a].text), Ok(()));
        let copy = list.duplicate(a).unwrap();
        assert_eq!(copy, a + 1);
        assert_eq!(list.list[copy].name, "New snippet copy");
        assert_eq!(list.list[copy].text, list.list[a].text);
        // Renaming: taken names (any case) and empty names are refused.
        assert_eq!(list.rename(a, "NEW SNIPPET 2"), Err(NameProblem::Taken));
        assert_eq!(list.rename(a, "  "), Err(NameProblem::Empty));
        assert_eq!(
            list.rename(a, "New snippet"),
            Ok(()),
            "its own name is fine"
        );
        assert_eq!(list.rename(a, "  Disk\tusage "), Ok(()));
        assert_eq!(list.list[a].name, "Disk usage");
        // Moving.
        assert_eq!(list.shift(a, 1), Some(1));
        assert_eq!(list.list[1].name, "Disk usage");
        assert_eq!(list.shift(0, -1), None);
        assert_eq!(list.shift(list.list.len() - 1, 1), None);
        assert_eq!(list.shift(99, -1), None);
        // Removing.
        assert!(list.remove(1));
        assert!(!list.remove(99));
        assert_eq!(list.list.len(), 2);
        // The list is limited.
        let mut full = Snippets {
            list: (0..MAX_SNIPPETS)
                .map(|i| snippet(&format!("s{i}"), "x", false))
                .collect(),
        };
        assert_eq!(full.add_new(), None);
        assert_eq!(full.duplicate(0), None);
        full.list.push(snippet("extra", "x", false));
        full.limited();
        assert_eq!(full.list.len(), MAX_SNIPPETS);
        // A free name keeps within the limit of characters.
        let long = Snippets {
            list: vec![snippet(&"n".repeat(MAX_NAME_CHARS), "x", false)],
        };
        assert!(long.free_name(&"n".repeat(MAX_NAME_CHARS)).chars().count() <= MAX_NAME_CHARS);
    }

    // --- the file ---

    #[test]
    fn the_file_round_trips_escapes_newlines_quotes_and_unicode() {
        let list = Snippets {
            list: vec![
                Snippet {
                    name: "Quote \"q\" and \\ back".into(),
                    description: "Ünï ✓ — 日本".into(),
                    text: "echo \"a\\b\"\n\tindented\n# not a comment\n[[snippet]]\n".into(),
                    enter: true,
                    scope: Default::default(),
                },
                snippet("Plain", "ls -la", false),
                Snippet {
                    name: "Placeholders".into(),
                    description: String::new(),
                    text: "scp {{file}} {{host}}:~".into(),
                    enter: false,
                    scope: Default::default(),
                },
            ],
        };
        let text = serialize(&list);
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        assert_eq!(parsed.snippets, list);
        // A second round gives the same text.
        assert_eq!(serialize(&parsed.snippets), text);
        // Every entry is one `text = ` line (no multi-line strings).
        assert_eq!(text.matches("\ntext = ").count(), 3);
    }

    #[test]
    fn an_empty_or_comment_only_file_has_no_snippets() {
        for text in [
            "",
            "\n\n",
            "# only a comment\n",
            &serialize(&Snippets::default()),
        ] {
            let parsed = parse(text);
            assert!(parsed.snippets.list.is_empty());
            assert!(!parsed.lossy());
            assert!(parsed.notices().is_empty());
        }
    }

    #[test]
    fn hand_written_entries_are_read() {
        let text = "# mine\n[[snippet]]\nname = \"Disk\"   # comment\ntext = 'df -h'\n\n[[snippet]]\nname = 'B'\ndescription = \"desc\"\ntext = \"a\\nb\"\nenter = true\n";
        let parsed = parse(text);
        assert!(!parsed.lossy());
        assert_eq!(parsed.snippets.list.len(), 2);
        assert_eq!(parsed.snippets.list[0], snippet("Disk", "df -h", false));
        assert_eq!(
            parsed.snippets.list[1],
            Snippet {
                name: "B".into(),
                description: "desc".into(),
                text: "a\nb".into(),
                enter: true,
                scope: Default::default(),
            }
        );
        // A BOM and Windows line ends are fine.
        let parsed = parse(&format!("\u{feff}{}", text.replace('\n', "\r\n")));
        assert_eq!(parsed.snippets.list.len(), 2);
    }

    #[test]
    fn broken_entries_are_dropped_and_counted_never_a_crash() {
        let long_name = "n".repeat(MAX_NAME_CHARS + 1);
        let long_text = "t".repeat(MAX_TEXT_BYTES + 1);
        let many: String = (0..=MAX_PLACEHOLDERS)
            .map(|i| format!("{{{{p{i}}}}}"))
            .collect();
        let text = format!(
            "[[snippet]]\nname = \"ok\"\ntext = \"fine\"\n\
             [[snippet]]\nname = \"\"\ntext = \"empty name\"\n\
             [[snippet]]\ntext = \"no name\"\n\
             [[snippet]]\nname = \"{long_name}\"\ntext = \"x\"\n\
             [[snippet]]\nname = \"no text\"\n\
             [[snippet]]\nname = \"empty text\"\ntext = \"\"\n\
             [[snippet]]\nname = \"big\"\ntext = \"{long_text}\"\n\
             [[snippet]]\nname = \"OK\"\ntext = \"duplicate by case\"\n\
             [[snippet]]\nname = \"esc\"\ntext = \"a\\u001Bb\"\n\
             [[snippet]]\nname = \"many\"\ntext = \"{many}\"\n\
             [[snippet]]\nname = \"num\"\ntext = 5\n\
             [[snippet]]\nname = \"bad enter\"\ntext = \"x\"\nenter = \"yes\"\n\
             [[snippet]]\nname = \"ctl\\u0007\"\ntext = \"x\"\n\
             [[snippet]]\nname = \"last\"\ntext = \"survives\"\n"
        );
        let parsed = parse(&text);
        let names: Vec<&str> = parsed
            .snippets
            .list
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["ok", "last"]);
        assert_eq!(parsed.dropped(), 12);
        assert!(parsed.lossy());
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("12"), "{notices}");
        // Notices and the log line never contain a name or a text.
        for secret in ["no name", "empty name", "duplicate by case", "survives"] {
            assert!(!notices.contains(secret) && !parsed.log_line().contains(secret));
        }
    }

    #[test]
    fn syntax_errors_unknown_sections_and_keys_are_counted() {
        let text = "version = 1\n[[snippet]]\nname = \"a\"\ntext = \"x\"\nnonsense\nname = \"again\"\ncolor = \"red\"\n[other]\nx = 1\n[[profile]]\nname = \"p\"\n[[snippet]]\nname = \"b\"\ntext = \"\"\"\nx\n\"\"\"\n";
        let parsed = parse(text);
        assert_eq!(
            parsed
                .snippets
                .list
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["a"]
        );
        assert!(
            parsed.report.syntax_errors >= 2,
            "{}",
            parsed.report.syntax_errors
        );
        assert!(parsed.report.unknown >= 4);
        assert!(parsed.lossy());
        assert!(parsed.notices().len() >= 2);
    }

    #[test]
    fn duplicate_names_keep_the_first_and_do_not_use_up_the_limit() {
        let mut text = String::new();
        for i in 0..MAX_SNIPPETS + 5 {
            text.push_str(&format!("[[snippet]]\nname = \"s{i}\"\ntext = \"x\"\n"));
        }
        let parsed = parse(&text);
        assert_eq!(parsed.snippets.list.len(), MAX_SNIPPETS);
        assert_eq!(parsed.report.over_limit, 5);
        assert!(parsed.notices().iter().any(|n| n.contains("200")));
        let dup =
            "[[snippet]]\nname = \"a\"\ntext = \"1\"\n[[snippet]]\nname = \"A\"\ntext = \"2\"\n";
        let parsed = parse(dup);
        assert_eq!(parsed.snippets.list.len(), 1);
        assert_eq!(parsed.snippets.list[0].text, "1");
    }

    #[test]
    fn garbage_never_panics() {
        for bytes in [
            "\u{0}\u{1}\u{2}".to_owned(),
            "[[".to_owned(),
            "[[snippet]]\nname = ".to_owned(),
            "[[snippet]]\ntext = \"unterminated".to_owned(),
            "=\n=\n[[snippet]]\n=".to_owned(),
            "[[snippet]]\nname = [\n\"a\",\n]\ntext = \"x\"\n".to_owned(),
            "\"\"\"".repeat(1000),
            "[[snippet]]\n".repeat(1000),
        ] {
            let _ = parse(&bytes);
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn saving_writes_a_private_file_atomically_and_reading_it_back_works() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("snippets.toml");
        let list = Snippets {
            list: vec![
                snippet("A", "echo a", true),
                snippet("B", "echo {{x}}", false),
            ],
        };
        let mut backups = config::Backups::default();
        assert_eq!(
            save(&path, &list, &mut backups).unwrap(),
            config::Saved::Written
        );
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.snippets, list);
                assert!(loaded.notices.is_empty() && loaded.log.is_none());
            }
            other => panic!("{other:?}"),
        }
        // No temporary file is left behind.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(leftovers, ["snippets.toml"]);
        // A symbolic link in the way is replaced, not followed.
        let target = temp.0.join("target.txt");
        std::fs::write(&target, "keep").unwrap();
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        save(&path, &list, &mut backups).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn a_file_with_content_that_cannot_be_kept_is_backed_up_first() {
        let temp = TempDir::new();
        let path = temp.0.join("snippets.toml");
        std::fs::write(&path, "[[snippet]]\nname = \"a\"\ntext = \"x\"\n[[snippet]]\nname = \"a\"\ntext = \"dup\"\n# my note\nbroken line\n").unwrap();
        let mut backups = config::Backups::default();
        let saved = save(
            &path,
            &Snippets {
                list: vec![snippet("a", "x", false)],
            },
            &mut backups,
        )
        .unwrap();
        let backup = temp.0.join("snippets.toml.bak");
        assert_eq!(saved, config::Saved::BackedUp(backup.clone()));
        assert!(std::fs::read_to_string(&backup)
            .unwrap()
            .contains("my note"));
        assert_eq!(mode(&backup), 0o600);
        // A clean file needs no backup.
        std::fs::remove_file(&backup).unwrap();
        assert_eq!(
            save(
                &path,
                &Snippets {
                    list: vec![snippet("a", "y", false)]
                },
                &mut backups
            )
            .unwrap(),
            config::Saved::Written
        );
        assert!(!backup.exists());
    }

    #[test]
    fn reading_a_broken_file_gives_notices_and_keeps_good_entries() {
        let temp = TempDir::new();
        let path = temp.0.join("snippets.toml");
        assert_eq!(reload_from(&path), Reload::Missing);
        std::fs::write(
            &path,
            "[[snippet]]\nname = \"good\"\ntext = \"x\"\n[[snippet]]\nname = \"\"\ntext = \"y\"\n",
        )
        .unwrap();
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.snippets.list.len(), 1);
                assert_eq!(loaded.notices.len(), 1);
                assert!(loaded.log.is_some());
            }
            other => panic!("{other:?}"),
        }
        // Not understood at all: unusable, the caller keeps its snippets.
        std::fs::write(&path, "this is not toml\nat all\n").unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        // Not UTF-8, too large.
        std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        std::fs::write(&path, vec![b'#'; (MAX_FILE_BYTES + 10) as usize]).unwrap();
        assert!(matches!(reload_from(&path), Reload::Unusable(_)));
        // A directory instead of a file does not crash either.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            reload_from(&path),
            Reload::Unusable(_) | Reload::Missing
        ));
    }

    /// 150 snippets of 8 KB are more than the 1 MiB of the config file but a legal list: they are read back.
    /// The worst case (200 snippets of 8 KB made of short lines, each line break being two bytes when escaped) does not fit under
    /// the limit: the writer leaves out what does not fit, so a file it wrote is always read back.
    #[test]
    fn large_lists_fit_and_the_writer_never_exceeds_the_limit() {
        let temp = TempDir::new();
        let path = temp.0.join("snippets.toml");
        let big = Snippets {
            list: (0..150)
                .map(|i| snippet(&format!("S{i}"), &"x".repeat(MAX_TEXT_BYTES), false))
                .collect(),
        };
        let (text, omitted) = serialize_capped(&big);
        assert_eq!((omitted, text.len() > (1 << 20)), (0, true));
        save(&path, &big, &mut config::Backups::default()).unwrap();
        match reload_from(&path) {
            Reload::Loaded(loaded) => assert_eq!(loaded.snippets.list.len(), 150),
            other => panic!("{other:?}"),
        }
        let worst = Snippets {
            list: (0..MAX_SNIPPETS)
                .map(|i| snippet(&format!("W{i}"), &"a\n".repeat(MAX_TEXT_BYTES / 2), false))
                .collect(),
        };
        let (text, omitted) = serialize_capped(&worst);
        assert!(
            omitted > 0 && text.len() as u64 <= MAX_FILE_BYTES,
            "{omitted} {}",
            text.len()
        );
        save(&path, &worst, &mut config::Backups::default()).unwrap();
        match reload_from(&path) {
            Reload::Loaded(loaded) => {
                assert_eq!(loaded.snippets.list.len(), MAX_SNIPPETS - omitted)
            }
            other => panic!("{other:?}"),
        }
    }

    /// A literal tab inside a quoted string is valid; a header that is not understood ends the entry
    /// before it and its keys are skipped.
    #[test]
    fn tabs_in_strings_and_broken_headers() {
        let parsed = parse("[[snippet]]\nname = \"A\"\ntext = \"a\tb\"\n");
        assert_eq!(parsed.snippets.list.len(), 1);
        assert_eq!(parsed.snippets.list[0].text, "a\tb");
        let parsed = parse("[[snippet]]\nname = \"A\"\ntext = \"echo a\"\n[[snippet.extra]]\nname = \"B\"\ntext = \"echo b\"\ntext = \"x\"\n");
        assert_eq!(
            parsed.snippets.list.len(),
            1,
            "the keys of the broken header are not added to entry A"
        );
        assert_eq!(parsed.snippets.list[0].text, "echo a");
        assert!(parsed.lossy());
    }

    fn scoped(name: &str, scope: crate::snippet_scope::Scope) -> Snippet {
        Snippet {
            scope,
            ..snippet(name, "echo x", false)
        }
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn scopes_round_trip_and_are_written_only_when_set() {
        use crate::snippet_scope::Scope;
        let list = Snippets {
            list: vec![
                scoped(
                    "All",
                    Scope {
                        hosts: strings(&["web-*", "db?.example.com"]),
                        host_lists: strings(&["Produktion ✓", "Quote \"q\""]),
                        profiles: strings(&["Work"]),
                        local: true,
                    },
                ),
                scoped(
                    "Local",
                    Scope {
                        local: true,
                        ..Scope::default()
                    },
                ),
                snippet("Everywhere", "ls", true),
            ],
        };
        let text = serialize(&list);
        let parsed = parse(&text);
        assert!(!parsed.lossy(), "{:?}\n{text}", parsed.notices());
        assert_eq!(parsed.snippets, list);
        assert_eq!(serialize(&parsed.snippets), text, "stable");
        // A snippet without a scope has no scope keys: the entry is written as before.
        let plain = serialize(&Snippets {
            list: vec![snippet("Everywhere", "ls", true)],
        });
        assert!(
            plain.ends_with("\n[[snippet]]\nname = \"Everywhere\"\ntext = \"ls\"\nenter = true\n")
        );
        for key in ["hosts", "host_lists", "profiles", "local"] {
            assert!(!plain.contains(&format!("\n{key} =")), "{key}");
        }
        // Hand-written: single-line and multi-line arrays with comments.
        let hand = "[[snippet]]\nname = \"A\"\ntext = \"x\"\nhosts = [\"web-*\", 'db1']\nprofiles = [\n  \"Work\", # mine\n  \"Home\",\n]\nlocal = false\n";
        let parsed = parse(hand);
        assert!(!parsed.lossy(), "{:?}", parsed.notices());
        let scope = &parsed.snippets.list[0].scope;
        assert_eq!(scope.hosts, ["web-*", "db1"]);
        assert_eq!(scope.profiles, ["Work", "Home"]);
        assert!(scope.host_lists.is_empty() && !scope.local);
    }

    #[test]
    fn a_scope_that_cannot_be_used_drops_the_entry() {
        let too_many: Vec<String> = (0..=crate::snippet_scope::MAX_SCOPE_ITEMS)
            .map(|i| format!("\"h{i}\""))
            .collect();
        let text = format!(
            "[[snippet]]\nname = \"kind\"\ntext = \"x\"\nhosts = \"web-*\"\n\
             [[snippet]]\nname = \"flag\"\ntext = \"x\"\nlocal = 1\n\
             [[snippet]]\nname = \"many\"\ntext = \"x\"\nhosts = [{}]\n\
             [[snippet]]\nname = \"blank\"\ntext = \"x\"\nhosts = [\"web 01\"]\n\
             [[snippet]]\nname = \"empty name\"\ntext = \"x\"\nprofiles = [\"\"]\n\
             [[snippet]]\nname = \"ok\"\ntext = \"x\"\nhosts = []\n",
            too_many.join(", ")
        );
        let parsed = parse(&text);
        let names: Vec<&str> = parsed
            .snippets
            .list
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["ok"]);
        assert!(parsed.snippets.list[0].scope.is_everywhere());
        assert_eq!(parsed.report.faults.get(&Fault::Value), Some(&2));
        assert_eq!(parsed.report.faults.get(&Fault::Scope), Some(&3));
        let notices = parsed.notices().join("\n");
        assert!(notices.contains("scope"), "{notices}");
        assert!(!notices.contains("web 01"), "no content in the notice");
    }

    #[test]
    fn a_broken_array_costs_only_its_lines() {
        let text = "[[snippet]]\nname = \"A\"\ntext = \"x\"\nhosts = [\"web-*\"\n[[snippet]]\nname = \"B\"\ntext = \"y\"\n";
        let parsed = parse(text);
        let names: Vec<&str> = parsed
            .snippets
            .list
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, ["A", "B"], "the entry after it is still read");
        assert!(parsed.snippets.list[0].scope.is_everywhere());
        assert!(parsed.report.syntax_errors >= 1);
        // A file of 0.7.1 (no scopes) reads as before.
        let old = "[[snippet]]\nname = \"Disk\"\ntext = \"df -h\"\nenter = false\n";
        let parsed = parse(old);
        assert!(!parsed.lossy());
        assert_eq!(parsed.snippets.list, [snippet("Disk", "df -h", false)]);
    }

    #[test]
    fn a_profile_rename_reaches_the_snippets() {
        use crate::snippet_scope::Scope;
        let mut list = Snippets {
            list: vec![
                scoped(
                    "A",
                    Scope {
                        profiles: strings(&["Work"]),
                        ..Scope::default()
                    },
                ),
                snippet("B", "x", false),
            ],
        };
        assert!(list.rename_profile("work", "Office"));
        assert_eq!(list.list[0].scope.profiles, ["Office"]);
        assert!(!list.rename_profile("Home", "Office"));
        // A copy keeps the scope.
        let copy = list.duplicate(0).unwrap();
        assert_eq!(list.list[copy].scope, list.list[0].scope);
    }

    #[test]
    fn the_path_is_next_to_the_config_file() {
        let config = config::config_path();
        if let Some(config) = config {
            let path = path_beside(&config);
            assert_eq!(path.file_name().unwrap(), "snippets.toml");
            assert_eq!(path.parent(), config.parent());
        }
        assert_eq!(
            path_beside(Path::new("/a/b/config.toml")),
            Path::new("/a/b/snippets.toml")
        );
    }
}
