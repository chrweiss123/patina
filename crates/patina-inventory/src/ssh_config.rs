// SPDX-License-Identifier: GPL-3.0-or-later
//! Hosts from the text of an ssh configuration file. No file access: `Include` lines come back
//! as [`IncludeRequest`]s, the app reads those files and feeds them in again.
//!
//! Read:
//! - `Host` lines: every name without `*`, `?` or `!` that is a usable host name becomes a host
//!   (several names per line). A block with patterns also becomes a [`PatternBlock`].
//! - `HostName` (with `%h`), `User`, `Port`, `ProxyJump` in a block: the first of each counts,
//!   as in ssh. Invalid values are reported and ignored.
//! - `Include`: one request per argument. Nothing is read here.
//! - `Match` blocks are skipped completely, including their `Include` lines.
//! - `# patina: tags a,b group x` in comment lines directly above a `Host` line: tags and
//!   groups of the hosts of that block. A blank line or any other line in between drops them.
//!
//! Syntax: keywords are case-insensitive, `Key Value` and `Key=Value`, arguments may be quoted
//! with `"` or `'`, `#` starts a comment at the start of a line or an argument.

use crate::host::{
    glob_match, slug, valid_hostname, valid_jump, valid_label, valid_name, valid_user, Host,
    Source, MAX_LABELS,
};
use patina_ids::HostKey;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

/// Largest text read; more is refused whole.
pub const MAX_INPUT: usize = 16 * 1024 * 1024;
/// Longest line (bytes), as in OpenSSH.
pub const MAX_LINE: usize = 8192;
/// Most hosts from one text, and most `Include` requests.
pub const MAX_HOSTS: usize = 200_000;
pub const MAX_INCLUDES: usize = 256;
/// Most issues kept; the last one says that more were left out.
pub const MAX_ISSUES: usize = 100;
const MAX_PATTERN: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseIssue {
    /// 1-based; 0 for the whole text.
    pub line: u32,
    pub kind: IssueKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueKind {
    TooLarge,
    LineTooLong,
    /// An unterminated quote.
    BadQuoting,
    /// A `Host` name that cannot be a host (shown without control characters, shortened).
    BadName(String),
    /// A value of this keyword is ignored.
    BadValue(&'static str),
    /// A pattern that is too long or has control characters.
    BadPattern,
    /// An unknown word in a `# patina:` line.
    BadMeta(String),
    BadLabel(String),
    TooManyLabels,
    TooManyHosts,
    TooManyIncludes,
    /// More issues than [`MAX_ISSUES`].
    TooMany,
}

impl fmt::Display for ParseIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: ", self.line)?;
        }
        match &self.kind {
            IssueKind::TooLarge => f.write_str("the file is too large and was not read"),
            IssueKind::LineTooLong => f.write_str("the line is too long and was ignored"),
            IssueKind::BadQuoting => f.write_str("a quote is not closed, the line was ignored"),
            IssueKind::BadName(n) => write!(f, "{n:?} is not a usable host name"),
            IssueKind::BadValue(k) => write!(f, "the value of {k} is not valid and was ignored"),
            IssueKind::BadPattern => f.write_str("a pattern is not valid and was ignored"),
            IssueKind::BadMeta(w) => write!(f, "{w:?} is not understood after `patina:`"),
            IssueKind::BadLabel(l) => write!(f, "{l:?} is not a valid tag or group"),
            IssueKind::TooManyLabels => f.write_str("too many tags or groups"),
            IssueKind::TooManyHosts => f.write_str("too many hosts, the rest was ignored"),
            IssueKind::TooManyIncludes => {
                f.write_str("too many Include lines, the rest was ignored")
            }
            IssueKind::TooMany => f.write_str("more problems follow"),
        }
    }
}

/// An `Include` line argument for the app to read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncludeRequest {
    /// The file the line is in (as given to the parser).
    pub from_file: String,
    pub line: u32,
    /// As written; globs and `~` are for the app to expand.
    pub path: String,
    /// Neither absolute nor starting with `~`: ssh resolves it against `~/.ssh`.
    pub relative: bool,
}

/// A `Host` block with patterns (`Host web-* !web-test`): not a host, but it can apply to
/// hosts by ssh's rules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternBlock {
    pub line: u32,
    /// Every argument of the `Host` line, as written (names, patterns and `!negations`).
    pub patterns: Vec<String>,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub proxy_jump: Option<String>,
}

impl PatternBlock {
    /// ssh's rule: some positive pattern matches and no negated one does (case-insensitive).
    pub fn applies_to(&self, name: &str) -> bool {
        let mut positive = false;
        for p in &self.patterns {
            match p.strip_prefix('!') {
                Some(neg) if glob_match(neg, name) => return false,
                Some(_) => {}
                None => positive |= glob_match(p, name),
            }
        }
        positive
    }
}

/// What one text contains.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfig {
    pub hosts: Vec<Host>,
    pub patterns: Vec<PatternBlock>,
    pub includes: Vec<IncludeRequest>,
    pub issues: Vec<ParseIssue>,
}

impl SshConfig {
    /// The pattern blocks that apply to `name`, in file order.
    pub fn matching_patterns(&self, name: &str) -> Vec<&PatternBlock> {
        self.patterns
            .iter()
            .filter(|b| b.applies_to(name))
            .collect()
    }

    /// Adds what an included file gave: hosts with a known name are merged (the first
    /// value of each field counts), the rest is appended.
    pub fn extend(&mut self, other: SshConfig) {
        let mut index: HashMap<String, usize> = self
            .hosts
            .iter()
            .enumerate()
            .map(|(i, h)| (h.name.clone(), i))
            .collect();
        let mut keys: HashSet<String> = self.hosts.iter().map(|h| h.key.0.clone()).collect();
        for mut host in other.hosts {
            match index.get(&host.name) {
                Some(&i) => self.hosts[i].absorb(host),
                None if self.hosts.len() >= MAX_HOSTS => {
                    self.issues.push(ParseIssue {
                        line: 0,
                        kind: IssueKind::TooManyHosts,
                    });
                    break;
                }
                None => {
                    host.key = unique_key(&host.key.0, &mut keys);
                    index.insert(host.name.clone(), self.hosts.len());
                    self.hosts.push(host);
                }
            }
        }
        self.patterns.extend(other.patterns);
        self.includes.extend(other.includes);
        self.issues.extend(other.issues);
        self.issues.truncate(MAX_ISSUES + 1);
    }
}

/// The text of a name for a message: no control characters, at most 40 characters.
fn shown(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(40).collect()
}

/// A key not in `taken` (`ssh.web`, `ssh.web-2`, ...), added to it.
fn unique_key(base: &str, taken: &mut HashSet<String>) -> HostKey {
    let mut key = base.to_owned();
    let mut n = 2;
    while !taken.insert(key.clone()) {
        key = format!("{base}-{n}");
        n += 1;
    }
    HostKey(key)
}

/// One `Host` block while it is read.
struct Block {
    line: u32,
    names: Vec<String>,
    patterns: Vec<String>,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    proxy_jump: Option<String>,
    tags: BTreeSet<String>,
    groups: BTreeSet<String>,
}

struct Reader<'a> {
    file: &'a str,
    out: SshConfig,
    index: HashMap<String, usize>,
    keys: HashSet<String>,
    too_many_hosts: bool,
}

impl Reader<'_> {
    fn issue(&mut self, line: u32, kind: IssueKind) {
        match self.out.issues.len() {
            n if n < MAX_ISSUES => self.out.issues.push(ParseIssue { line, kind }),
            MAX_ISSUES => self.out.issues.push(ParseIssue {
                line: 0,
                kind: IssueKind::TooMany,
            }),
            _ => {}
        }
    }

    fn close(&mut self, block: Block) {
        let Block {
            line,
            names,
            patterns,
            hostname,
            user,
            port,
            proxy_jump,
            tags,
            groups,
        } = block;
        if !patterns.is_empty() {
            self.out.patterns.push(PatternBlock {
                line,
                patterns,
                hostname: hostname.clone(),
                user: user.clone(),
                port,
                proxy_jump: proxy_jump.clone(),
            });
        }
        for name in names {
            let host_name = hostname
                .as_ref()
                .map(|h| h.replace("%h", &name).replace("%%", "%"))
                .filter(|h| valid_hostname(h));
            if hostname.is_some() && host_name.is_none() {
                self.issue(line, IssueKind::BadValue("HostName"));
            }
            let mut meta = BTreeMap::new();
            if let Some(j) = &proxy_jump {
                meta.insert("proxyjump".to_owned(), j.clone());
            }
            let host = Host {
                key: HostKey(String::new()),
                hostname: host_name.unwrap_or_else(|| name.clone()),
                name: name.clone(),
                user: user.clone(),
                port,
                tags: tags.clone(),
                groups: groups.clone(),
                source: Source::SshConfig {
                    file: self.file.to_owned(),
                    line,
                },
                meta,
            };
            match self.index.get(&name) {
                Some(&i) => {
                    // The first block's HostName counts; a later one only fills a name that
                    // had no HostName (still equal to the alias).
                    let first = &mut self.out.hosts[i];
                    if first.hostname == first.name && host.hostname != host.name {
                        first.hostname = host.hostname.clone();
                    }
                    first.absorb(host);
                }
                None if self.out.hosts.len() >= MAX_HOSTS => {
                    if !std::mem::replace(&mut self.too_many_hosts, true) {
                        self.issue(line, IssueKind::TooManyHosts);
                    }
                }
                None => {
                    let mut host = host;
                    host.key = unique_key(&format!("ssh.{}", slug(&name)), &mut self.keys);
                    self.index.insert(name, self.out.hosts.len());
                    self.out.hosts.push(host);
                }
            }
        }
    }
}

/// Reads `text` (the content of `file`, which is only a label for `Source` and `Include`).
pub fn parse(text: &str, file: &str) -> SshConfig {
    let mut r = Reader {
        file,
        out: SshConfig::default(),
        index: HashMap::new(),
        keys: HashSet::new(),
        too_many_hosts: false,
    };
    if text.len() > MAX_INPUT {
        r.issue(0, IssueKind::TooLarge);
        return r.out;
    }
    let mut block: Option<Block> = None;
    // Inside a `Match` block: nothing counts until the next `Host` or `Match`.
    let mut in_match = false;
    let mut pending: Option<(BTreeSet<String>, BTreeSet<String>)> = None;
    for (i, raw) in text.lines().enumerate() {
        let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
        if raw.len() > MAX_LINE {
            r.issue(number, IssueKind::LineTooLong);
            pending = None;
            continue;
        }
        let line = raw.trim();
        if line.is_empty() {
            pending = None;
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            if let Some(meta) = strip_prefix_ci(comment.trim_start(), "patina:") {
                let (tags, groups) = pending.get_or_insert_with(Default::default);
                read_meta(meta, number, tags, groups, &mut r);
            }
            continue;
        }
        let Some((keyword, args)) = split_line(line) else {
            r.issue(number, IssueKind::BadQuoting);
            pending = None;
            continue;
        };
        let keyword = keyword.to_ascii_lowercase();
        let meta = pending.take();
        match keyword.as_str() {
            "host" => {
                if let Some(b) = block.take() {
                    r.close(b);
                }
                in_match = false;
                let (tags, groups) = meta.unwrap_or_default();
                let mut b = Block {
                    line: number,
                    names: Vec::new(),
                    patterns: Vec::new(),
                    hostname: None,
                    user: None,
                    port: None,
                    proxy_jump: None,
                    tags,
                    groups,
                };
                let mut has_pattern = false;
                for arg in &args {
                    if arg.contains(['*', '?']) || arg.starts_with('!') {
                        has_pattern = true;
                        if arg.len() > MAX_PATTERN || arg.chars().any(char::is_control) {
                            r.issue(number, IssueKind::BadPattern);
                        } else {
                            b.patterns.push(arg.clone());
                        }
                    } else if valid_name(arg) {
                        b.names.push(arg.clone());
                    } else {
                        r.issue(number, IssueKind::BadName(shown(arg)));
                    }
                }
                // Names of a block with patterns take part in its matching too.
                if has_pattern {
                    b.patterns.extend(b.names.iter().cloned());
                } else {
                    b.patterns.clear();
                }
                block = Some(b);
            }
            "match" => {
                if let Some(b) = block.take() {
                    r.close(b);
                }
                in_match = true;
            }
            _ if in_match => {}
            "include" => {
                for path in args {
                    if r.out.includes.len() >= MAX_INCLUDES {
                        r.issue(number, IssueKind::TooManyIncludes);
                        break;
                    }
                    let relative = !path.starts_with('/') && !path.starts_with('~');
                    r.out.includes.push(IncludeRequest {
                        from_file: file.to_owned(),
                        line: number,
                        path,
                        relative,
                    });
                }
            }
            "hostname" | "user" | "port" | "proxyjump" => {
                let Some(b) = block.as_mut() else { continue };
                let Some(value) = args.into_iter().next() else {
                    continue;
                };
                let (slot, ok, name) = match keyword.as_str() {
                    "hostname" => (
                        &mut b.hostname,
                        value.contains("%h") || valid_hostname(&value),
                        "HostName",
                    ),
                    "user" => (&mut b.user, valid_user(&value), "User"),
                    "proxyjump" => (
                        &mut b.proxy_jump,
                        value != "none" && valid_jump(&value),
                        "ProxyJump",
                    ),
                    _ => {
                        match value
                            .parse::<u16>()
                            .ok()
                            .filter(|p| *p > 0 && value.len() <= 5)
                        {
                            Some(p) if b.port.is_none() => b.port = Some(p),
                            Some(_) => {}
                            None => r.issue(number, IssueKind::BadValue("Port")),
                        }
                        continue;
                    }
                };
                if slot.is_some() {
                    continue;
                }
                if ok {
                    *slot = Some(value);
                } else if !(name == "ProxyJump" && value == "none") {
                    r.issue(number, IssueKind::BadValue(name));
                }
            }
            _ => {}
        }
    }
    if let Some(b) = block.take() {
        r.close(b);
    }
    r.out
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// `tags a,b group x`: words after `tags`/`tag` are tags, after `group`/`groups` groups
/// (`tags=a,b` works too). So a tag cannot be called `group`.
fn read_meta(
    text: &str,
    line: u32,
    tags: &mut BTreeSet<String>,
    groups: &mut BTreeSet<String>,
    r: &mut Reader<'_>,
) {
    // `Some(true)`: reading tags, `Some(false)`: groups.
    let mut target: Option<bool> = None;
    for word in text.split_whitespace() {
        let (head, value) = match word.split_once('=') {
            Some((h, v)) => (h, Some(v)),
            None => (word, None),
        };
        match head.to_ascii_lowercase().as_str() {
            "tags" | "tag" => {
                target = Some(true);
                add_labels(value.unwrap_or(""), tags, true, line, r);
            }
            "group" | "groups" => {
                target = Some(false);
                add_labels(value.unwrap_or(""), groups, false, line, r);
            }
            _ => match target {
                None => r.issue(line, IssueKind::BadMeta(shown(word))),
                Some(true) => add_labels(word, tags, true, line, r),
                Some(false) => add_labels(word, groups, false, line, r),
            },
        }
    }
}

/// Comma-separated labels into `set` (tags are lower-cased).
fn add_labels(
    values: &str,
    set: &mut BTreeSet<String>,
    lower: bool,
    line: u32,
    r: &mut Reader<'_>,
) {
    for v in values.split(',').filter(|v| !v.is_empty()) {
        if !valid_label(v) {
            r.issue(line, IssueKind::BadLabel(shown(v)));
        } else if set.len() >= MAX_LABELS {
            r.issue(line, IssueKind::TooManyLabels);
            return;
        } else {
            set.insert(if lower {
                v.to_lowercase()
            } else {
                v.to_owned()
            });
        }
    }
}

/// `Keyword args` or `Keyword=args`; `None` for an unterminated quote.
fn split_line(line: &str) -> Option<(&str, Vec<String>)> {
    let end = line
        .find(|c: char| c == '=' || c.is_whitespace())
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some((keyword, split_args(rest)?))
}

/// Arguments with `"`/`'` quoting and backslash escapes; an unquoted `#` at the start of an
/// argument starts a comment.
fn split_args(text: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.peek() {
            None | Some('#') => return Some(args),
            _ => {}
        }
        let mut arg = String::new();
        let mut quote: Option<char> = None;
        while let Some(c) = chars.next() {
            match (quote, c) {
                (None, c) if c.is_whitespace() => break,
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if c == q => quote = None,
                (_, '\\') => match chars.next() {
                    Some(next) if matches!(next, '"' | '\'' | '\\' | ' ') => arg.push(next),
                    Some(next) => {
                        arg.push('\\');
                        arg.push(next);
                    }
                    None => arg.push('\\'),
                },
                (_, c) => arg.push(c),
            }
        }
        if quote.is_some() {
            return None;
        }
        args.push(arg);
    }
}
