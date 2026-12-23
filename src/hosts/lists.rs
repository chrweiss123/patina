// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own host lists (named groups with an optional user) and host notes.
//!
//! File: `$XDG_CONFIG_HOME/patina/hosts.toml` (default
//! `~/.config/patina/hosts.toml`), mode 600 in a directory of mode 700, written
//! atomically. Format (a small subset of TOML, read and written here):
//!
//! ```toml
//! [[list]]
//! name = "DNS live"
//! user = "root"          # optional
//! device_only = true     # optional (default false): never exported
//! hosts = ["dns-live-01", "dns-live-02"]
//!
//! [[note]]
//! host = "dns-live-01"
//! text = "Primary resolver – reboot only on Sundays"
//! ```
//!
//! A note belongs to a host name as written (looked up without regard to case, see
//! [`Notes`]); it is one plain line of at most `MAX_NOTE_CHARS` characters. Notes with an
//! invalid host or no text, and later notes for a host that has one, are dropped when the file
//! is read (see [`clean_notes`]): the file can be edited by hand.
//!
//! Strings are basic (`"…"` with `\" \\ \n \t \r \b \f \uXXXX \UXXXXXXXX`) or
//! literal (`'…'`). Arrays may span lines and end with a comma. Comments start
//! with `#`. Unknown keys and tables are ignored (their values must be strings,
//! string arrays or single-line scalars). A syntax error makes the whole file
//! unreadable: Patina then refuses to overwrite it instead of losing lists.
//! Comments are not kept when Patina writes the file. Before it rewrites a file that has
//! something it would drop (comments of the user's own, unknown keys or tables, a list without
//! a name or with a name used before), the file is copied to `hosts.toml.bak`, as for the
//! settings (`config::save_protected`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::launch::{validate_host, validate_user};
use super::{Connect, Host, HostSource, SourceId, SOURCE_LISTS};
use crate::config;
use crate::i18n::{fill, tr};

const FILE_NAME: &str = "hosts.toml";
/// The first line of the file as Patina writes it.
const HEADER: &str = "# Patina host lists. Written by Patina; comments are not kept.";
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Longest list name, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// Most hosts in one list.
pub const MAX_HOSTS: usize = 10_000;
/// Longest host note, in characters.
pub const MAX_NOTE_CHARS: usize = 120;
/// Most host notes in the file (later ones are dropped).
pub const MAX_NOTES: usize = 10_000;

/// A named group of hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostList {
    pub name: String,
    /// User for all hosts of the list; `None` leaves it to ssh.
    pub user: Option<String>,
    pub hosts: Vec<String>,
    /// Kept on this device only: an export of the settings leaves the list out.
    pub device_only: bool,
}

/// A short note about a host, shown beside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostNote {
    pub host: String,
    pub text: String,
}

/// Everything `hosts.toml` holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostsFile {
    pub lists: Vec<HostList>,
    pub notes: Vec<HostNote>,
}

/// A note text as Patina keeps it: one plain line (white space collapsed, control and
/// invisible characters removed) of at most `MAX_NOTE_CHARS` characters; `None` if nothing
/// is left.
pub fn sanitize_note(raw: &str) -> Option<String> {
    crate::cleantext::name(raw, MAX_NOTE_CHARS)
}

/// The key a note is found by: the host name without regard to case (an IPv6 address with or
/// without its brackets).
pub fn note_key(host: &str) -> String {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
        .to_ascii_lowercase()
}

/// The notes by host, for showing them beside the host (see `note_key`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes(std::collections::HashMap<String, String>);

impl Notes {
    /// The notes as `clean_notes` keeps them (of two for one host, the first counts).
    pub fn new(notes: &[HostNote]) -> Self {
        let mut map = std::collections::HashMap::new();
        for note in clean_notes(notes.to_vec()) {
            map.entry(note_key(&note.host)).or_insert(note.text);
        }
        Self(map)
    }

    /// The note of `host` (a host name without a user).
    pub fn get(&self, host: &str) -> Option<&str> {
        self.0.get(&note_key(host)).map(String::as_str)
    }
}

/// `text` cut to `max` characters for a narrow place, with "…" when something is left out
/// (the whole text is then shown as its tooltip).
pub fn shown_note(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_owned(), false);
    }
    let mut shown: String = text.chars().take(max.saturating_sub(1)).collect();
    shown.truncate(shown.trim_end().len());
    shown.push('…');
    (shown, true)
}

/// The notes as Patina keeps them: the host must be a valid host name (without a user) and
/// the text is cleaned (`sanitize_note`); notes without either are dropped, so are later notes
/// for a host that has one, and those beyond `MAX_NOTES`. The order stays.
pub fn clean_notes(notes: Vec<HostNote>) -> Vec<HostNote> {
    let mut seen = std::collections::HashSet::new();
    notes
        .into_iter()
        .filter_map(|note| {
            if !validate_host(&note.host) {
                return None;
            }
            let text = sanitize_note(&note.text)?;
            seen.insert(note_key(&note.host)).then_some(HostNote {
                host: note.host,
                text,
            })
        })
        .take(MAX_NOTES)
        .collect()
}

impl HostList {
    /// Checks and tidies a list before it is saved: the name is trimmed and must
    /// be 1 to 100 printable characters; a blank user becomes `None`, any other
    /// must be valid; every host must be valid (duplicates are removed, case-
    /// insensitively, keeping the first). Errors are texts for the user.
    pub fn normalized(mut self) -> Result<Self, String> {
        self.name = self.name.trim().to_owned();
        if self.name.is_empty()
            || self.name.chars().count() > MAX_NAME_CHARS
            || self.name.chars().any(char::is_control)
        {
            return Err(tr("The list name must be 1 to 100 characters long.").to_owned());
        }
        self.user = self
            .user
            .map(|user| user.trim().to_owned())
            .filter(|user| !user.is_empty());
        if let Some(user) = &self.user {
            if !validate_user(user) {
                return Err(fill(
                    tr("Invalid user name: {user}"),
                    &[("user", &super::printable(user))],
                ));
            }
        }
        if let Some(bad) = self.hosts.iter().find(|host| !validate_host(host)) {
            return Err(fill(
                tr("Invalid host name: {host}"),
                &[("host", &super::printable(bad))],
            ));
        }
        let mut seen = std::collections::HashSet::new();
        self.hosts
            .retain(|host| seen.insert(host.to_ascii_lowercase()));
        if self.hosts.len() > MAX_HOSTS {
            return Err(tr("A list can hold at most 10000 hosts.").to_owned());
        }
        Ok(self)
    }
}

/// The real file. In tests: `None`.
pub fn default_path() -> Option<PathBuf> {
    super::files::config_file(FILE_NAME)
}

/// Reads all lists. A missing file means no lists. Lists without a name and
/// later lists with an already used name are dropped; hosts are kept as written
/// (the source filters invalid ones).
pub fn load(path: &Path) -> Result<Vec<HostList>, String> {
    load_file(path).map(|file| file.lists)
}

/// Reads the lists (as `load` does) and the notes (cleaned, see `clean_notes`). A missing file
/// holds nothing.
pub fn load_file(path: &Path) -> Result<HostsFile, String> {
    let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(HostsFile::default()),
        Err(err) => return Err(super::read_error(path, err)),
    };
    let file = parse_file(&text).map_err(|err| super::read_error(path, err))?;
    Ok(kept(file))
}

/// What Patina keeps of a file as it was read.
pub fn kept(file: HostsFile) -> HostsFile {
    HostsFile {
        lists: named_once(file.lists),
        notes: clean_notes(file.notes),
    }
}

/// The lists without those that have no name or a name used before.
fn named_once(mut lists: Vec<HostList>) -> Vec<HostList> {
    let mut names = std::collections::HashSet::new();
    lists.retain(|list| !list.name.trim().is_empty() && names.insert(list.name.clone()));
    lists
}

/// Whether rewriting a file with this text would drop something of it: lists `load` leaves out,
/// keys and tables Patina does not know, or comments of the user's own. (A file that cannot be
/// read at all is never rewritten: `load` refuses it first.)
fn loses(text: &str) -> bool {
    let Ok((file, ignored)) = parse_counting(text) else {
        return true;
    };
    let kept = kept(file.clone());
    ignored > 0
        || kept.lists.len() != file.lists.len()
        || kept.notes != file.notes
        || config::has_own_comments(text, &serialize(&kept), &[HEADER])
}

/// Backups of host list files written by this process (see `config::save_protected`).
static BACKUPS: Mutex<config::Backups> = Mutex::new(config::Backups::new());

/// Writes the lists and notes (atomic, mode 600). A file with content the rewrite would drop is
/// backed up first: `Ok(Some(notice))` then says where.
pub fn save(path: &Path, file: &HostsFile) -> Result<Option<String>, String> {
    let mut backups = BACKUPS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The whole path, as in the settings notice (a cut one could not be found).
    let shown = |backup: &Path| backup.display().to_string();
    match config::save_protected(path, &mut backups, MAX_FILE_BYTES, loses, |out| {
        out.write_all(serialize(file).as_bytes())
    }) {
        Ok(config::Saved::Written) => Ok(None),
        Ok(config::Saved::BackedUp(backup)) => Ok(Some(fill(
            tr("The host lists file had content Patina could not keep; the previous version was saved as {path}."),
            &[("path", &shown(&backup))],
        ))),
        Err(config::SaveError::Io(err)) => Err(super::write_error(path, err)),
        Err(config::SaveError::BackupInUse(backup)) => Err(fill(
            tr("The host lists were not saved: the file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away."),
            &[("path", &shown(&backup))],
        )),
    }
}

/// Adds a list, or replaces the one with the same name (in place). The list is
/// normalized first; the notes stay. Refuses to touch a file that cannot be read.
/// `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn add_list(path: &Path, list: HostList) -> Result<Option<String>, String> {
    put_list(path, list, false)
}

/// `add_list` for a list from a place that does not show "Only on this device" (the "Open
/// hosts" dialog): a list it replaces keeps that mark.
pub fn add_list_keeping_mark(path: &Path, list: HostList) -> Result<Option<String>, String> {
    put_list(path, list, true)
}

fn put_list(path: &Path, list: HostList, keep_mark: bool) -> Result<Option<String>, String> {
    let mut list = list.normalized()?;
    let mut file = load_file(path)?;
    match file.lists.iter_mut().find(|known| known.name == list.name) {
        Some(known) => {
            if keep_mark {
                list.device_only = known.device_only;
            }
            *known = list;
        }
        None => file.lists.push(list),
    }
    save(path, &file)
}

/// Removes the list with this name, if there is one (otherwise the file is left alone).
/// `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn remove_list(path: &Path, name: &str) -> Result<Option<String>, String> {
    let mut file = load_file(path)?;
    let before = file.lists.len();
    file.lists.retain(|list| list.name != name);
    if file.lists.len() == before {
        return Ok(None);
    }
    save(path, &file)
}

/// Replaces all notes (cleaned, see `clean_notes`); the lists stay. Refuses to touch a file
/// that cannot be read. `Ok(Some(notice))`: the old file was backed up (see `save`).
pub fn set_notes(path: &Path, notes: Vec<HostNote>) -> Result<Option<String>, String> {
    let mut file = load_file(path)?;
    file.notes = clean_notes(notes);
    save(path, &file)
}

/// All lists as hosts; each list is its own source (`SourceId::List(name)`).
pub struct ListsSource {
    path: Option<PathBuf>,
}

impl ListsSource {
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

impl HostSource for ListsSource {
    fn id(&self) -> &str {
        SOURCE_LISTS
    }

    fn label(&self) -> String {
        tr("Host lists").to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        let mut hosts = Vec::new();
        for list in load(path)? {
            let user = list.user.filter(|user| validate_user(user));
            for name in list.hosts.into_iter().filter(|host| validate_host(host)) {
                hosts.push(Host {
                    name,
                    user: user.clone(),
                    source: SourceId::List(list.name.clone()),
                    connect: Connect::Ssh,
                });
            }
        }
        Ok(hosts)
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// The file content for `file`. `parse_file` reads it back unchanged.
pub fn serialize(file: &HostsFile) -> String {
    use crate::config::quote;
    let mut out = format!("{HEADER}\n");
    for list in &file.lists {
        out.push_str("\n[[list]]\n");
        out.push_str(&format!("name = {}\n", quote(&list.name)));
        if let Some(user) = &list.user {
            out.push_str(&format!("user = {}\n", quote(user)));
        }
        if list.device_only {
            out.push_str("device_only = true\n");
        }
        if list.hosts.is_empty() {
            out.push_str("hosts = []\n");
        } else {
            out.push_str("hosts = [\n");
            for host in &list.hosts {
                out.push_str(&format!("    {},\n", quote(host)));
            }
            out.push_str("]\n");
        }
    }
    for note in &file.notes {
        out.push_str("\n[[note]]\n");
        out.push_str(&format!("host = {}\n", quote(&note.host)));
        out.push_str(&format!("text = {}\n", quote(&note.text)));
    }
    out
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A value of a key.
enum Value {
    Str(String),
    Array(Vec<String>),
    /// `true` or `false`.
    Bool(bool),
    /// Something else on one line (number, date, …): only allowed for unknown keys.
    Other,
}

/// Parses the lists of the file content. Errors name the line.
#[cfg(test)]
pub fn parse(text: &str) -> Result<Vec<HostList>, String> {
    parse_file(text).map(|file| file.lists)
}

/// Parses the file content: the lists and notes as written (not cleaned). Errors name the line.
pub fn parse_file(text: &str) -> Result<HostsFile, String> {
    parse_counting(text).map(|(file, _)| file)
}

/// `parse_file`, with the number of keys and tables that were ignored (unknown ones).
fn parse_counting(text: &str) -> Result<(HostsFile, usize), String> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        pos: 0,
        line: 1,
        ignored: 0,
    };
    let file = parser.file()?;
    Ok((file, parser.ignored))
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
    /// Unknown keys and tables seen (a rewrite drops them).
    ignored: usize,
}

/// Where the parser is: before any table, in a `[[list]]`, in a `[[note]]`, or in another table.
enum Table {
    Root,
    List,
    Note,
    Other,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn error(&self, problem: &str) -> String {
        self.error_at(self.line, problem)
    }

    fn error_at(&self, line: usize, problem: &str) -> String {
        fill(
            tr("line {line}: {problem}"),
            &[("line", &line.to_string()), ("problem", problem)],
        )
    }

    /// Spaces and tabs.
    fn skip_blank(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
    }

    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while self.peek().is_some_and(|c| c != '\n') {
                self.pos += 1;
            }
        }
    }

    /// Blanks, comments and line breaks.
    fn skip_space(&mut self) {
        loop {
            self.skip_blank();
            self.skip_comment();
            match self.peek() {
                Some('\n') => {
                    self.bump();
                }
                Some('\r') if self.chars.get(self.pos + 1) == Some(&'\n') => {
                    self.pos += 1;
                }
                _ => return,
            }
        }
    }

    /// After a header or value: only blanks and a comment up to the line end.
    fn end_of_line(&mut self) -> Result<(), String> {
        self.skip_blank();
        self.skip_comment();
        if self.peek() == Some('\r') {
            self.pos += 1;
        }
        match self.bump() {
            None | Some('\n') => Ok(()),
            Some(_) => Err(self.error(tr("unexpected text after the value"))),
        }
    }

    fn file(&mut self) -> Result<HostsFile, String> {
        let mut file = HostsFile::default();
        let mut table = Table::Root;
        loop {
            self.skip_space();
            match self.peek() {
                None => return Ok(file),
                Some('[') => {
                    table = self.header()?;
                    match table {
                        Table::List => file.lists.push(HostList::default()),
                        Table::Note => file.notes.push(HostNote::default()),
                        Table::Other => self.ignored += 1,
                        Table::Root => {}
                    }
                }
                Some(_) => {
                    let key = self.key()?;
                    self.skip_blank();
                    if self.peek() != Some('=') {
                        return Err(self.error(tr("expected \"=\" after the key")));
                    }
                    self.pos += 1;
                    self.skip_blank();
                    let value = self.value()?;
                    let value_line = self.line;
                    self.end_of_line()?;
                    if let (Table::List, Some(list)) = (&table, file.lists.last_mut()) {
                        match (key.as_str(), value) {
                            ("name", Value::Str(name)) => list.name = name,
                            ("user", Value::Str(user)) => {
                                list.user = Some(user).filter(|user| !user.is_empty())
                            }
                            ("hosts", Value::Array(hosts)) => list.hosts = hosts,
                            ("device_only", Value::Bool(on)) => list.device_only = on,
                            ("name" | "user" | "hosts" | "device_only", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => self.ignored += 1,
                        }
                    } else if let (Table::Note, Some(note)) = (&table, file.notes.last_mut()) {
                        match (key.as_str(), value) {
                            ("host", Value::Str(host)) => note.host = host,
                            ("text", Value::Str(text)) => note.text = text,
                            ("host" | "text", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => self.ignored += 1,
                        }
                    } else if matches!(table, Table::Root) {
                        // Keys of other tables are counted with their table.
                        self.ignored += 1;
                    }
                }
            }
        }
    }

    /// `[[list]]`, `[[note]]`, `[[other]]` or `[other]`.
    fn header(&mut self) -> Result<Table, String> {
        self.bump();
        let double = self.peek() == Some('[');
        if double {
            self.bump();
        }
        self.skip_blank();
        let name = self.key()?;
        self.skip_blank();
        for _ in 0..if double { 2 } else { 1 } {
            if self.peek() != Some(']') {
                return Err(self.error(tr("invalid table header")));
            }
            self.pos += 1;
        }
        self.end_of_line()?;
        Ok(match (double, name.as_str()) {
            (true, "list") => Table::List,
            (true, "note") => Table::Note,
            _ => Table::Other,
        })
    }

    /// A bare key (`A-Z a-z 0-9 _ -`, dotted parts allowed) or a quoted one.
    fn key(&mut self) -> Result<String, String> {
        match self.peek() {
            Some('"') => self.basic_string(),
            Some('\'') => self.literal_string(),
            _ => {
                let start = self.pos;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(self.error(tr("expected a key")));
                }
                Ok(self.chars[start..self.pos].iter().collect())
            }
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.peek() {
            Some('"') => self.basic_string().map(Value::Str),
            Some('\'') => self.literal_string().map(Value::Str),
            Some('[') => self.array().map(Value::Array),
            Some(c) if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {
                let start = self.pos;
                while self.peek().is_some_and(|c| !matches!(c, '\n' | '#')) {
                    self.pos += 1;
                }
                let scalar: String = self.chars[start..self.pos].iter().collect();
                Ok(match scalar.trim_end() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => Value::Other,
                })
            }
            _ => Err(self.error(tr("expected a value"))),
        }
    }

    /// An array of strings; line breaks, comments and a trailing comma allowed.
    fn array(&mut self) -> Result<Vec<String>, String> {
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(items);
                }
                Some('"') => items.push(self.basic_string()?),
                Some('\'') => items.push(self.literal_string()?),
                _ => return Err(self.error(tr("expected a string in the list"))),
            }
            self.skip_space();
            match self.bump() {
                Some(',') => {}
                Some(']') => return Ok(items),
                _ => return Err(self.error(tr("expected \",\" or \"]\""))),
            }
        }
    }

    /// The next character of a string; a line end inside it is an error.
    fn string_char(&mut self) -> Result<char, String> {
        match self.peek() {
            Some(c) if c != '\n' => {
                self.pos += 1;
                Ok(c)
            }
            _ => Err(self.error(tr("unterminated string"))),
        }
    }

    fn literal_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.string_char()? {
                '\'' => return Ok(out),
                c => out.push(c),
            }
        }
    }

    fn basic_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.string_char()? {
                '"' => return Ok(out),
                '\\' => {
                    let c = match self.string_char()? {
                        '"' => '"',
                        '\\' => '\\',
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'u' => self.unicode(4)?,
                        'U' => self.unicode(8)?,
                        _ => return Err(self.error(tr("invalid escape sequence"))),
                    };
                    out.push(c);
                }
                c => out.push(c),
            }
        }
    }

    fn unicode(&mut self, digits: usize) -> Result<char, String> {
        let mut code = 0u32;
        for _ in 0..digits {
            let digit = self
                .peek()
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| self.error(tr("invalid escape sequence")))?;
            self.pos += 1;
            code = code * 16 + digit;
        }
        char::from_u32(code).ok_or_else(|| self.error(tr("invalid escape sequence")))
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::test_support::{mode, TempDir};
    use super::*;

    fn list(name: &str, user: Option<&str>, hosts: &[&str]) -> HostList {
        HostList {
            name: name.to_owned(),
            user: user.map(str::to_owned),
            hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
            device_only: false,
        }
    }

    fn only(lists: Vec<HostList>) -> HostsFile {
        HostsFile {
            lists,
            notes: Vec::new(),
        }
    }

    fn note(host: &str, text: &str) -> HostNote {
        HostNote {
            host: host.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn reads_the_documented_format() {
        let text = "\
# my lists
top = 1

[[list]]
name = \"DNS live\"   # comment
user = \"root\"
hosts = [\"dns-live-01\", 'dns-live-02']

[other]
name = \"ignored\"

[[list]]
'name' = \"Web \\\"prod\\\" \\u00e4\\U0001F600\"
enabled = true
extra = [\"x\"]
hosts = [
    \"web01\", # first
    \"web02\",
]
";
        assert_eq!(
            parse(text).unwrap(),
            [
                list("DNS live", Some("root"), &["dns-live-01", "dns-live-02"]),
                list("Web \"prod\" ä😀", None, &["web01", "web02"])
            ]
        );
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(
            parse("[[list]]\r\nname = \"a\"\r\nhosts = []\r\n").unwrap(),
            [list("a", None, &[])]
        );
    }

    #[test]
    fn syntax_errors_name_the_line() {
        for (text, line) in [
            ("[[list]]\nname = \"open\n", 2),
            ("[[list]]\nname \"x\"\n", 2),
            ("[[list]]\nhosts = [\"a\" \"b\"]\n", 2),
            ("[[list]]\n\nhosts = [1, 2]\n", 3),
            ("[[list]\n", 1),
            ("[[list]]\nname = \"a\" junk\n", 2),
            ("[[list]]\nname = \"\\x\"\n", 2),
            ("[[list]]\nname = \"\\uD800\"\n", 2),
            ("[[list]]\nname = [\"a\"]\n", 2),
            ("[[list]]\nhosts = \"a\"\n", 2),
            ("= 1\n", 1),
            ("[[list]]\nhosts = [\n\"a\",\n", 4),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.starts_with(&format!("line {line}:")),
                "{text:?} → {err}"
            );
        }
    }

    #[test]
    fn round_trip() {
        let lists = vec![
            list("DNS live", Some("root"), &["dns-live-01", "dns-live-02"]),
            list("odd \"name\" \\ with\ttab\nnewline \u{1} ✓", None, &[]),
            list("x", Some("u"), &["a"]),
        ];
        assert_eq!(parse(&serialize(&only(lists.clone()))).unwrap(), lists);

        // Pseudo-random strings from a small alphabet with all special characters.
        let alphabet: Vec<char> = "ab \"\\'\n\t\r#[]=,\u{0}\u{7f}ä😀".chars().collect();
        let mut state: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = |n: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % n
        };
        for _ in 0..300 {
            let mut text = |len: usize| {
                (0..len)
                    .map(|_| alphabet[next(alphabet.len())])
                    .collect::<String>()
            };
            let name = text(8);
            let user = text(3);
            let hosts = vec![text(5), text(0)];
            let notes = vec![
                HostNote {
                    host: text(4),
                    text: text(9),
                },
                HostNote::default(),
            ];
            let file = HostsFile {
                lists: vec![HostList {
                    name,
                    user: Some(user).filter(|u| !u.is_empty()),
                    hosts,
                    device_only: next(2) == 0,
                }],
                notes,
            };
            assert_eq!(parse_file(&serialize(&file)).unwrap(), file);
        }
    }

    #[test]
    fn never_panics_on_garbage() {
        let alphabet: Vec<char> = "[]\"'\\=,#\n abu0{}".chars().collect();
        let mut state: u64 = 7;
        for _ in 0..2000 {
            let len = (state % 40) as usize;
            let text: String = (0..len)
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                    alphabet[(state >> 33) as usize % alphabet.len()]
                })
                .collect();
            let _ = parse(&text);
        }
        for text in [
            "[",
            "[[",
            "[[list",
            "a",
            "a =",
            "a = [",
            "a = '",
            "a = \"\\u12",
            "\"",
            "'",
        ] {
            assert!(parse(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn normalizing() {
        let ok = list("  DNS  ", Some(" "), &["a", "b", "A", "a"])
            .normalized()
            .unwrap();
        assert_eq!(ok, list("DNS", None, &["a", "b"]));
        assert!(list("", None, &[]).normalized().is_err());
        assert!(list(&"x".repeat(101), None, &[]).normalized().is_err());
        assert!(list("a\nb", None, &[]).normalized().is_err());
        assert!(list("n", Some("-x"), &[]).normalized().is_err());
        assert!(list("n", None, &["ok", "-oProxyCommand=x"])
            .normalized()
            .is_err());
    }

    #[test]
    fn add_replace_remove() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("hosts.toml");
        assert_eq!(load(&path).unwrap(), []);
        add_list(&path, list("A", Some("root"), &["a1", "a2"])).unwrap();
        add_list(&path, list("B", None, &["b1"])).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        // Same name: replaced in place.
        add_list(&path, list("A", None, &["a3"])).unwrap();
        assert_eq!(
            load(&path).unwrap(),
            [list("A", None, &["a3"]), list("B", None, &["b1"])]
        );
        assert!(add_list(&path, list("C", None, &["bad host"])).is_err());
        assert_eq!(remove_list(&path, "A"), Ok(None));
        assert_eq!(remove_list(&path, "A"), Ok(None));
        assert_eq!(load(&path).unwrap(), [list("B", None, &["b1"])]);
        // Patina's own file never needs a backup.
        assert!(!path.with_file_name("hosts.toml.bak").exists());
    }

    #[test]
    fn a_file_with_content_a_rewrite_would_drop_is_backed_up_first() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        let backup = temp.0.join("hosts.toml.bak");
        let twice = "[[list]]\nname = \"web\"\nhosts = [\"w1\", \"w2\"]\n\n[[list]]\nname = \"web\"\nhosts = [\"w3\", \"w4\"]\n";
        std::fs::write(&path, twice).unwrap();
        let notice = add_list(&path, list("db", None, &["d1"])).unwrap();
        assert!(notice.is_some_and(|notice| notice.contains("hosts.toml.bak")));
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), twice);
        assert_eq!(mode(&backup), 0o600);
        assert_eq!(
            load(&path).unwrap(),
            [list("web", None, &["w1", "w2"]), list("db", None, &["d1"])]
        );
        // The rewritten file is Patina's own: the next save needs no backup.
        assert_eq!(remove_list(&path, "db"), Ok(None));

        // What else counts: comments, unknown keys and tables, lists without a name.
        assert!(!loses(&serialize(&only(vec![list(
            "a #1",
            Some("u"),
            &["h"]
        )]))));
        assert!(!loses("[[list]]\nname = 'a'\nhosts = [ \"h\" , ]\n"));
        for text in [
            "# mine\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[[list]]\nname = \"a\" # mine\nhosts = []\n",
            "[[list]]\nname = \"a\"\nhosts = [\n  \"h\", # mine\n]\n",
            "[[list]]\nname = \"a\"\nhosts = []\ncolor = \"red\"\n",
            "top = 1\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[other]\n[[list]]\nname = \"a\"\nhosts = []\n",
            "[[list]]\nhosts = [\"h\"]\n",
        ] {
            assert!(loses(text), "{text:?}");
        }
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nname = \"broken\n").unwrap();
        assert!(load(&path).is_err());
        assert!(add_list(&path, list("A", None, &[])).is_err());
        assert!(remove_list(&path, "broken").is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[[list]]\nname = \"broken\n"
        );
    }

    #[test]
    fn duplicate_and_nameless_lists_are_dropped_on_load() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nhosts=[\"x\"]\n[[list]]\nname=\"a\"\nhosts=[\"1\"]\n[[list]]\nname=\"a\"\nhosts=[\"2\"]\n").unwrap();
        assert_eq!(load(&path).unwrap(), [list("a", None, &["1"])]);
    }

    #[test]
    fn source_has_one_id_per_list_and_skips_invalid_entries() {
        let temp = TempDir::new();
        let path = temp.0.join("hosts.toml");
        std::fs::write(&path, "[[list]]\nname=\"A\"\nuser=\"root\"\nhosts=[\"a1\",\"-bad\"]\n[[list]]\nname=\"B\"\nuser=\"-x\"\nhosts=[\"b1\"]\n").unwrap();
        let source = ListsSource::with_path(path);
        assert_eq!(source.id(), "lists");
        let hosts = source.load().unwrap();
        assert_eq!(
            hosts,
            [
                Host {
                    name: "a1".into(),
                    user: Some("root".into()),
                    source: SourceId::List("A".into()),
                    connect: Connect::Ssh
                },
                Host {
                    name: "b1".into(),
                    user: None,
                    source: SourceId::List("B".into()),
                    connect: Connect::Ssh
                },
            ]
        );
        assert!(ListsSource::new().load().unwrap().is_empty());
    }

    #[test]
    fn reads_notes_and_lists_kept_on_this_device() {
        let text = "\
[[list]]
name = \"DNS live\"
device_only = true   # never exported
hosts = [\"dns-live-01\"]

[[list]]
name = \"web\"
device_only = false
hosts = []

[[note]]
host = \"dns-live-01\"
text = \"Primary resolver\"
color = \"red\"

[[note]]
text = 'no host'
";
        let file = parse_file(text).unwrap();
        let mut dns = list("DNS live", None, &["dns-live-01"]);
        dns.device_only = true;
        assert_eq!(file.lists, [dns, list("web", None, &[])]);
        assert_eq!(
            file.notes,
            [note("dns-live-01", "Primary resolver"), note("", "no host")]
        );
        // The note without a host is dropped, the unknown key too: a rewrite backs up first.
        assert_eq!(
            kept(file.clone()).notes,
            [note("dns-live-01", "Primary resolver")]
        );
        assert!(loses(text));
        assert!(!loses(&serialize(&kept(file))));
        for (text, line) in [
            ("[[list]]\ndevice_only = \"yes\"\n", 2),
            ("[[list]]\ndevice_only = 1\n", 2),
            ("[[note]]\nhost = [\"a\"]\n", 2),
            ("[[note]]\n\ntext = true\n", 3),
        ] {
            let err = parse(text).unwrap_err();
            assert!(
                err.starts_with(&format!("line {line}:")),
                "{text:?} → {err}"
            );
        }
        // An older file reads as before; `true` is a value of its own only as a whole word.
        assert_eq!(
            parse("[[list]]\nname = \"a\"\nenabled = trueish\nhosts = []\n").unwrap(),
            [list("a", None, &[])]
        );
    }

    #[test]
    fn notes_are_cleaned_when_read_and_written() {
        let long = "x".repeat(MAX_NOTE_CHARS + 30);
        let cleaned = clean_notes(vec![
            note("web01", "  Primary\tweb\nserver \u{202e}  "),
            note("WEB01", "a later note of the same host"),
            note("root@db1", "a user is no host"),
            note("-bad", "no host name"),
            note("db1", " \u{7} "),
            note("[2001:db8::1]", &long),
        ]);
        assert_eq!(
            cleaned,
            [
                note("web01", "Primary web server"),
                note("[2001:db8::1]", &"x".repeat(MAX_NOTE_CHARS)),
            ]
        );
        assert_eq!(sanitize_note("  "), None);
        assert_eq!(note_key("Web01.Example"), "web01.example");
        let many: Vec<HostNote> = (0..MAX_NOTES + 5)
            .map(|n| note(&format!("h{n}"), "x"))
            .collect();
        assert_eq!(clean_notes(many).len(), MAX_NOTES);
    }

    #[test]
    fn notes_are_found_by_host_without_regard_to_case() {
        let notes = Notes::new(&[
            note("Web01", "primary"),
            note("web01", "a second one"),
            note("[2001:db8::1]", "v6"),
            note("-bad", "dropped"),
            note("db1", " \u{202e}cut\nline "),
        ]);
        assert_eq!(notes.get("WEB01"), Some("primary"));
        assert_eq!(notes.get("2001:DB8::1"), Some("v6"));
        assert_eq!(notes.get("[2001:db8::1]"), Some("v6"));
        assert_eq!(notes.get("db1"), Some("cut line"));
        assert_eq!(notes.get("-bad"), None);
        assert_eq!(notes.get("web02"), None);
        assert_eq!(Notes::default().get("web01"), None);
        assert_eq!(shown_note("short", 10), ("short".to_owned(), false));
        assert_eq!(shown_note("abcd efgh", 6), ("abcd…".to_owned(), true));
        assert_eq!(shown_note("äöüäöü", 6), ("äöüäöü".to_owned(), false));
        assert_eq!(shown_note("äöüäöüx", 6), ("äöüäö…".to_owned(), true));
    }

    #[test]
    fn lists_and_notes_keep_each_other() {
        let temp = TempDir::new();
        let path = temp.0.join("patina").join("hosts.toml");
        assert_eq!(load_file(&path).unwrap(), HostsFile::default());
        add_list(&path, list("A", None, &["a1"])).unwrap();
        assert_eq!(
            set_notes(&path, vec![note("a1", "first"), note("b1", " second ")]),
            Ok(None)
        );
        let mut device = list("B", Some("root"), &["b1"]);
        device.device_only = true;
        add_list(&path, device.clone()).unwrap();
        remove_list(&path, "A").unwrap();
        let file = load_file(&path).unwrap();
        assert_eq!(file.lists, [device]);
        assert_eq!(file.notes, [note("a1", "first"), note("b1", "second")]);
        assert_eq!(mode(&path), 0o600);
        set_notes(&path, Vec::new()).unwrap();
        assert!(load_file(&path).unwrap().notes.is_empty());
        assert_eq!(load(&path).unwrap().len(), 1);
        // The "Open hosts" dialog saves without the mark: the list keeps it; the settings change it.
        add_list_keeping_mark(&path, list("B", None, &["b2"])).unwrap();
        assert!(load(&path).unwrap()[0].device_only);
        add_list(&path, list("B", None, &["b2"])).unwrap();
        assert!(!load(&path).unwrap()[0].device_only);
        add_list_keeping_mark(&path, list("C", None, &["c1"])).unwrap();
        assert!(!load(&path).unwrap()[1].device_only);
        // Patina's own file never needs a backup.
        assert!(!path.with_file_name("hosts.toml.bak").exists());
        // A file that cannot be read keeps its notes too.
        std::fs::write(&path, "[[note]]\nhost = \"x\n").unwrap();
        assert!(set_notes(&path, vec![note("a1", "x")]).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[[note]]\nhost = \"x\n"
        );
    }
}
