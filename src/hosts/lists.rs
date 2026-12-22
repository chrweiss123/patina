// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own host lists: named groups with an optional user.
//!
//! File: `$XDG_CONFIG_HOME/patina/hosts.toml` (default
//! `~/.config/patina/hosts.toml`), mode 600 in a directory of mode 700, written
//! atomically. Format (a small subset of TOML, read and written here):
//!
//! ```toml
//! [[list]]
//! name = "DNS live"
//! user = "root"          # optional
//! hosts = ["dns-live-01", "dns-live-02"]
//! ```
//!
//! Strings are basic (`"…"` with `\" \\ \n \t \r \b \f \uXXXX \UXXXXXXXX`) or
//! literal (`'…'`). Arrays may span lines and end with a comma. Comments start
//! with `#`. Unknown keys and tables are ignored (their values must be strings,
//! string arrays or single-line scalars). A syntax error makes the whole file
//! unreadable: Patina then refuses to overwrite it instead of losing lists.
//! Comments are not kept when Patina writes the file.

use std::path::{Path, PathBuf};

use super::launch::{validate_host, validate_user};
use super::{Connect, Host, HostSource, SourceId, SOURCE_LISTS};
use crate::i18n::{fill, tr};

const FILE_NAME: &str = "hosts.toml";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Longest list name, in characters.
pub const MAX_NAME_CHARS: usize = 100;
/// Most hosts in one list.
pub const MAX_HOSTS: usize = 10_000;

/// A named group of hosts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostList {
    pub name: String,
    /// User for all hosts of the list; `None` leaves it to ssh.
    pub user: Option<String>,
    pub hosts: Vec<String>,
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
    let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(Vec::new()),
        Err(err) => return Err(super::read_error(path, err)),
    };
    let mut lists = parse(&text).map_err(|err| super::read_error(path, err))?;
    let mut names = std::collections::HashSet::new();
    lists.retain(|list| !list.name.trim().is_empty() && names.insert(list.name.clone()));
    Ok(lists)
}

/// Writes all lists (atomic, mode 600).
pub fn save(path: &Path, lists: &[HostList]) -> Result<(), String> {
    super::files::write_atomic(path, serialize(lists).as_bytes())
        .map_err(|err| super::write_error(path, err))
}

/// Adds a list, or replaces the one with the same name (in place). The list is
/// normalized first. Refuses to touch a file that cannot be read.
pub fn add_list(path: &Path, list: HostList) -> Result<(), String> {
    let list = list.normalized()?;
    let mut lists = load(path)?;
    match lists.iter_mut().find(|known| known.name == list.name) {
        Some(known) => *known = list,
        None => lists.push(list),
    }
    save(path, &lists)
}

/// Removes the list with this name. `Ok(false)` if there was none.
pub fn remove_list(path: &Path, name: &str) -> Result<bool, String> {
    let mut lists = load(path)?;
    let before = lists.len();
    lists.retain(|list| list.name != name);
    if lists.len() == before {
        return Ok(false);
    }
    save(path, &lists).map(|()| true)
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

/// The file content for `lists`. `parse` reads it back unchanged.
pub fn serialize(lists: &[HostList]) -> String {
    let mut out = String::from("# Patina host lists. Written by Patina; comments are not kept.\n");
    for list in lists {
        out.push_str("\n[[list]]\n");
        out.push_str(&format!("name = {}\n", quote(&list.name)));
        if let Some(user) = &list.user {
            out.push_str(&format!("user = {}\n", quote(user)));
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
    out
}

/// A basic TOML string.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A value of a key.
enum Value {
    Str(String),
    Array(Vec<String>),
    /// Something else on one line (number, boolean, …): only allowed for unknown keys.
    Other,
}

/// Parses the file content. Errors name the line.
pub fn parse(text: &str) -> Result<Vec<HostList>, String> {
    Parser {
        chars: text.chars().collect(),
        pos: 0,
        line: 1,
    }
    .file()
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    line: usize,
}

/// Where the parser is: before any table, in a `[[list]]`, or in another table.
enum Table {
    Root,
    List,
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

    fn file(mut self) -> Result<Vec<HostList>, String> {
        let mut lists: Vec<HostList> = Vec::new();
        let mut table = Table::Root;
        loop {
            self.skip_space();
            match self.peek() {
                None => return Ok(lists),
                Some('[') => {
                    table = self.header()?;
                    if matches!(table, Table::List) {
                        lists.push(HostList::default());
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
                    if let (Table::List, Some(list)) = (&table, lists.last_mut()) {
                        match (key.as_str(), value) {
                            ("name", Value::Str(name)) => list.name = name,
                            ("user", Value::Str(user)) => {
                                list.user = Some(user).filter(|user| !user.is_empty())
                            }
                            ("hosts", Value::Array(hosts)) => list.hosts = hosts,
                            ("name" | "user" | "hosts", _) => {
                                return Err(self.error_at(value_line, tr("unexpected value type")))
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
    }

    /// `[[list]]`, `[[other]]` or `[other]`.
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
        Ok(if double && name == "list" {
            Table::List
        } else {
            Table::Other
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
                while self.peek().is_some_and(|c| !matches!(c, '\n' | '#')) {
                    self.pos += 1;
                }
                Ok(Value::Other)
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
        assert_eq!(parse(&serialize(&lists)).unwrap(), lists);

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
            let lists = vec![HostList {
                name,
                user: Some(user).filter(|u| !u.is_empty()),
                hosts,
            }];
            assert_eq!(parse(&serialize(&lists)).unwrap(), lists);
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
        assert_eq!(remove_list(&path, "A"), Ok(true));
        assert_eq!(remove_list(&path, "A"), Ok(false));
        assert_eq!(load(&path).unwrap(), [list("B", None, &["b1"])]);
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
}
