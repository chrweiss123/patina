// SPDX-License-Identifier: GPL-3.0-or-later
//! Hosts from `~/.ssh/config`.
//!
//! What is read:
//! - `Host` lines: every name without pattern characters (`*`, `?`, `!`) that is
//!   a valid host name becomes a host. Several names per line are split.
//! - `User` inside a `Host` block: the default user shown for its names (the
//!   first `User` of a block; for a name in several blocks the first block with
//!   a user wins). Patina does not pass it on to ssh, ssh applies it itself.
//! - `Include`: several paths per line; `~/` is the home directory, relative
//!   paths are resolved against `~/.ssh`; `*` and `?` are expanded in every path
//!   component (sorted, hidden files only for patterns starting with `.`).
//!   Nesting is limited to 16 levels, every file is read at most once (cycle
//!   guard), at most 256 files of at most 1 MiB each. Missing or unreadable
//!   included files are skipped, as ssh does.
//! - `Match` blocks are skipped completely, including their `Include` lines.
//!
//! Syntax: keywords are case-insensitive, `Key Value` and `Key=Value` both work,
//! arguments may be quoted with `"` or `'`, `#` starts a comment (at the start of
//! a line or of an argument). An included file starts outside of any block; the
//! block of the including file continues after the `Include` line.
//!
//! Separately, [`sharing`] tells whether the configuration sets up connection sharing itself
//! (`ControlMaster`, `ControlPath`, `ControlPersist`): Patina then adds no options of its own
//! (see `sshmux.rs`). That scan follows every `Include`, also inside `Match` blocks, and
//! treats anything it cannot read for sure as "maybe".

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use super::launch::{validate_host, validate_user};
use super::{Connect, Host, HostSource, SourceId, SOURCE_SSH};
use crate::i18n::tr;

/// OpenSSH's own nesting limit for `Include`.
pub(super) const MAX_DEPTH: usize = 16;
pub(super) const MAX_FILES: usize = 256;
pub(super) const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Upper bound for the matches of one glob pattern.
const MAX_GLOB_MATCHES: usize = 1024;

/// A host entry of the ssh configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshHost {
    pub name: String,
    pub user: Option<String>,
}

/// The `~/.ssh/config` source.
pub struct SshConfigSource {
    config: Option<PathBuf>,
    ssh_dir: Option<PathBuf>,
    home: Option<PathBuf>,
}

impl SshConfigSource {
    /// The user's `~/.ssh/config` (from `$HOME`). In tests: no file.
    pub fn new() -> Self {
        let home = if cfg!(test) {
            None
        } else {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute())
        };
        let ssh_dir = home.as_ref().map(|home| home.join(".ssh"));
        Self {
            config: ssh_dir.as_ref().map(|dir| dir.join("config")),
            ssh_dir,
            home,
        }
    }

    /// An explicit file, base directory for relative includes and home directory.
    #[cfg(test)]
    pub fn with_paths(config: PathBuf, ssh_dir: PathBuf, home: Option<PathBuf>) -> Self {
        Self {
            config: Some(config),
            ssh_dir: Some(ssh_dir),
            home,
        }
    }
}

impl SshConfigSource {
    /// The host and user names of the config file and its includes ([`read_names`]).
    pub fn names(&self) -> Named {
        match (&self.config, &self.ssh_dir) {
            (Some(config), Some(ssh_dir)) => read_names(config, ssh_dir, self.home.as_deref()),
            _ => Named::default(),
        }
    }
}

impl HostSource for SshConfigSource {
    fn id(&self) -> &str {
        SOURCE_SSH
    }

    fn label(&self) -> String {
        tr("SSH config").to_owned()
    }

    fn load(&self) -> Result<Vec<Host>, String> {
        let (Some(config), Some(ssh_dir)) = (&self.config, &self.ssh_dir) else {
            return Ok(Vec::new());
        };
        let hosts = read_config(config, ssh_dir, self.home.as_deref())?;
        Ok(hosts
            .into_iter()
            .map(|host| Host {
                name: host.name,
                user: host.user,
                source: SourceId::SshConfig,
                connect: Connect::Ssh,
            })
            .collect())
    }
}

/// Reads `config` and its includes. A missing main file means no hosts; an
/// unreadable one is an error.
pub fn read_config(
    config: &Path,
    ssh_dir: &Path,
    home: Option<&Path>,
) -> Result<Vec<SshHost>, String> {
    let text = match super::files::read_bounded(config, MAX_FILE_BYTES) {
        Ok(Some(text)) => text,
        Ok(None) => return Ok(Vec::new()),
        Err(err) => return Err(super::read_error(config, err)),
    };
    let mut reader = Reader {
        ssh_dir,
        home,
        hosts: Vec::new(),
        index: HashMap::new(),
        seen: HashSet::new(),
        named: Named::default(),
    };
    if let Ok(canonical) = config.canonicalize() {
        reader.seen.insert(canonical);
    }
    reader.parse(&text, 0);
    Ok(reader.hosts)
}

/// Every host and user name a config and its includes mention, in any block (wildcard `Host`
/// and `Match` blocks too): the `Host` names, `HostName`, the hops of `ProxyJump` and every
/// `User`. For masking names, not for connecting (a missing file means none).
pub fn read_names(config: &Path, ssh_dir: &Path, home: Option<&Path>) -> Named {
    let Ok(Some(text)) = super::files::read_bounded(config, MAX_FILE_BYTES) else {
        return Named::default();
    };
    let mut reader = Reader {
        ssh_dir,
        home,
        hosts: Vec::new(),
        index: HashMap::new(),
        seen: HashSet::new(),
        named: Named::default(),
    };
    if let Ok(canonical) = config.canonicalize() {
        reader.seen.insert(canonical);
    }
    reader.parse(&text, 0);
    let mut named = reader.named;
    for host in reader.hosts {
        named.hosts.push(host.name);
        named.users.extend(host.user);
    }
    named
}

/// The names of [`read_names`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Named {
    pub hosts: Vec<String>,
    pub users: Vec<String>,
}

/// The most names of one kind kept.
const MAX_NAMES: usize = 2048;

impl Named {
    fn host(&mut self, name: &str) {
        let name = name.trim().trim_matches(['[', ']']);
        // `%h` and friends are no names; a name is short text without blanks.
        if !name.is_empty()
            && name.len() <= 253
            && !name.contains(['%', '*', '?', '!', '$'])
            && !name.chars().any(|c| c.is_whitespace() || c.is_control())
            && self.hosts.len() < MAX_NAMES
        {
            self.hosts.push(name.to_owned());
        }
    }

    fn user(&mut self, name: &str) {
        if validate_user(name) && self.users.len() < MAX_NAMES {
            self.users.push(name.to_owned());
        }
    }

    /// The hops of a `ProxyJump` value: `[user@]host[:port]` or `ssh://…`, comma separated.
    fn jump(&mut self, value: &str) {
        for hop in value.split(',') {
            let hop = hop.trim().trim_start_matches("ssh://");
            if hop.eq_ignore_ascii_case("none") {
                continue;
            }
            let hop = hop.split('/').next().unwrap_or(hop);
            let (user, rest) = match hop.rsplit_once('@') {
                Some((user, rest)) => (Some(user), rest),
                None => (None, hop),
            };
            if let Some(user) = user {
                self.user(user);
            }
            // A port after the host (not the colons of an IPv6 address).
            let host = match rest.rsplit_once(':') {
                Some((host, port))
                    if host.ends_with(']') && port.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    host
                }
                Some((host, port))
                    if !host.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    host
                }
                _ => rest,
            };
            self.host(host);
        }
    }
}

struct Reader<'a> {
    ssh_dir: &'a Path,
    home: Option<&'a Path>,
    hosts: Vec<SshHost>,
    /// Lower-case name → position in `hosts`.
    index: HashMap<String, usize>,
    /// Canonical paths of all files read so far.
    seen: HashSet<PathBuf>,
    /// The names of every block (for [`read_names`]).
    named: Named,
}

/// The block a line belongs to.
enum Block {
    /// Before the first `Host`/`Match` line.
    Global,
    /// A `Host` block: positions of its names in `hosts`, and whether its user
    /// was already seen.
    Host { names: Vec<usize>, user_seen: bool },
    /// A `Match` block: skipped.
    Match,
}

impl Reader<'_> {
    fn parse(&mut self, text: &str, depth: usize) {
        let mut block = Block::Global;
        for line in text.lines() {
            let Some((keyword, args)) = split_line(line) else {
                continue;
            };
            match keyword.to_ascii_lowercase().as_str() {
                "host" => {
                    block = Block::Host {
                        names: self.add_names(&args),
                        user_seen: false,
                    }
                }
                "match" => block = Block::Match,
                "hostname" => {
                    if let Some(name) = args.first() {
                        self.named.host(name);
                    }
                }
                "proxyjump" => {
                    if let Some(value) = args.first() {
                        self.named.jump(value);
                    }
                }
                "user" => {
                    if let Some(user) = args.first() {
                        self.named.user(user);
                    }
                    // Only the first `User` of a block counts.
                    if let Block::Host {
                        names,
                        user_seen: user_seen @ false,
                    } = &mut block
                    {
                        *user_seen = true;
                        let user = args.first().filter(|user| validate_user(user));
                        for &name in names.iter() {
                            if self.hosts[name].user.is_none() {
                                self.hosts[name].user = user.cloned();
                            }
                        }
                    }
                }
                "include" if !matches!(block, Block::Match) => {
                    for pattern in &args {
                        self.include(pattern, depth);
                    }
                }
                _ => {}
            }
        }
    }

    /// Adds the plain names of a `Host` line; returns their positions.
    fn add_names(&mut self, patterns: &[String]) -> Vec<usize> {
        let mut positions = Vec::new();
        for pattern in patterns {
            if pattern.contains(['*', '?', '!']) || !validate_host(pattern) {
                continue;
            }
            let key = pattern.to_ascii_lowercase();
            let position = *self.index.entry(key).or_insert_with(|| {
                self.hosts.push(SshHost {
                    name: pattern.clone(),
                    user: None,
                });
                self.hosts.len() - 1
            });
            if !positions.contains(&position) {
                positions.push(position);
            }
        }
        positions
    }

    fn include(&mut self, pattern: &str, depth: usize) {
        if depth + 1 > MAX_DEPTH {
            return;
        }
        let Some(path) = self.resolve(pattern) else {
            return;
        };
        for file in expand_glob(&path).0 {
            if self.seen.len() >= MAX_FILES {
                return;
            }
            let Ok(canonical) = file.canonicalize() else {
                continue;
            };
            if !canonical.is_file() || !self.seen.insert(canonical) {
                continue;
            }
            if let Ok(Some(text)) = super::files::read_bounded(&file, MAX_FILE_BYTES) {
                self.parse(&text, depth + 1);
            }
        }
    }

    /// `~/x` → home, relative → `~/.ssh/x`. `~user/` is not supported.
    fn resolve(&self, pattern: &str) -> Option<PathBuf> {
        if pattern == "~" {
            return self.home.map(Path::to_path_buf);
        }
        if let Some(rest) = pattern.strip_prefix("~/") {
            return Some(self.home?.join(rest));
        }
        if pattern.starts_with('~') {
            return None;
        }
        let path = Path::new(pattern);
        Some(if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.ssh_dir.join(path)
        })
    }
}

/// Keyword and arguments of a config line; `None` for blank lines, comments and
/// lines with an unterminated quote.
fn split_line(line: &str) -> Option<(&str, Vec<String>)> {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c == '=' || c.is_whitespace())
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    // One optional `=` between keyword and arguments.
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    Some((keyword, split_args(rest)?))
}

/// Arguments with `"`/`'` quoting and backslash escapes; an unquoted `#` at the
/// start of an argument starts a comment.
pub(super) fn split_args(text: &str) -> Option<Vec<String>> {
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

/// Paths matching `path`, where `*` and `?` may appear in any component, and whether that list
/// is complete: `false` when a folder could not be listed (other than missing or not a folder,
/// which glob(3) skips as well), a name in it is not UTF-8, or the matches were cut off at
/// `MAX_GLOB_MATCHES`.
pub(crate) fn expand_glob(path: &Path) -> (Vec<PathBuf>, bool) {
    let mut complete = true;
    let mut current = vec![PathBuf::new()];
    for component in path.components() {
        let part = match component {
            Component::Normal(part) => part,
            other => {
                for base in &mut current {
                    base.push(other.as_os_str());
                }
                continue;
            }
        };
        let Some(pattern) = part.to_str().filter(|part| part.contains(['*', '?'])) else {
            for base in &mut current {
                base.push(part);
            }
            continue;
        };
        let mut next = Vec::new();
        for base in &current {
            let dir = if base.as_os_str().is_empty() {
                Path::new(".")
            } else {
                base.as_path()
            };
            let entries = match std::fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(err) => {
                    use std::io::ErrorKind::{NotADirectory, NotFound};
                    complete &= matches!(err.kind(), NotFound | NotADirectory);
                    continue;
                }
            };
            let mut names = Vec::new();
            for entry in entries {
                match entry.map(|entry| entry.file_name().into_string()) {
                    Ok(Ok(name)) => {
                        if (pattern.starts_with('.') || !name.starts_with('.'))
                            && wildcard_match(pattern, &name)
                        {
                            names.push(name);
                        }
                    }
                    _ => complete = false,
                }
            }
            names.sort();
            for name in names {
                if next.len() >= MAX_GLOB_MATCHES {
                    complete = false;
                    break;
                }
                next.push(base.join(name));
            }
        }
        current = next;
    }
    current.retain(|path| !path.as_os_str().is_empty());
    (current, complete)
}

/// Shell-style matching with `*` (any run) and `?` (one character).
pub(super) fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

// ---------------------------------------------------------------------------
// Connection sharing set up by the configuration itself

/// A configuration file ssh reads, and the folders its relative `Include`s resolve against:
/// `/etc/ssh` for the system's file; for the user's file `~/.ssh`, where ssh takes `~` from
/// `$HOME` while it reads the file of the user database's home, so `.ssh` of every home is
/// looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub file: PathBuf,
    pub bases: Vec<PathBuf>,
}

/// Whether the ssh configuration sets up connection sharing itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharing {
    /// No `ControlMaster`, `ControlPath` or `ControlPersist` line in any file ssh reads.
    Unset,
    /// At least one such line (in any block, `Match` included, whatever its value).
    Set,
    /// Not every file could be read for sure: an unreadable, non-UTF-8 or too large file, an
    /// `Include` with `%` tokens, `$` variables, `~user`, `[…]` or `\` (glob(3) syntax Patina
    /// does not expand), a folder of a glob that cannot be listed or holds a name that is not
    /// UTF-8, more glob matches than the limit, a line that cannot be split, or more files or
    /// nesting than the limits. Treated like `Set`.
    Unknown,
}

/// The keywords of connection sharing (lower case).
const SHARING_KEYWORDS: [&str; 3] = ["controlmaster", "controlpath", "controlpersist"];

/// What one file says about connection sharing.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Scan {
    /// A sharing keyword appears.
    pub sharing: bool,
    /// The arguments of every `Include` line, `Match` and `Host` blocks included.
    pub includes: Vec<String>,
    /// An `Include` line whose arguments cannot be split.
    pub unclear: bool,
}

/// One file's text: whether it has a sharing keyword, and its `Include` arguments. Keywords
/// are read as ssh reads them (`ssh_keyword`): case-insensitive, `Key Value` and `Key=Value`
/// both count, also `"Key" value` and `= Key value`; comments do not.
pub(crate) fn scan_text(text: &str) -> Scan {
    let mut scan = Scan::default();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((keyword, rest)) = ssh_keyword(trimmed) else {
            scan.unclear = true;
            continue;
        };
        if SHARING_KEYWORDS.contains(&keyword.as_str()) {
            scan.sharing = true;
        } else if keyword == "include" {
            match split_args(rest) {
                Some(args) => scan.includes.extend(args),
                None => scan.unclear = true,
            }
        }
    }
    scan
}

/// The keyword of a configuration line as OpenSSH's `strdelim` reads it (lower case), and the
/// text of its arguments. Whitespace and one `=` before the keyword are skipped (ssh takes the
/// next word when the first one is empty), a pair of `"` in it is removed (the closing one ends
/// it), and after it whitespace, or one `=` with whitespace around it, is skipped. `None` for a
/// quote that does not end.
pub(super) fn ssh_keyword(line: &str) -> Option<(String, &str)> {
    let rest = line.trim_start();
    let rest = rest.strip_prefix('=').map_or(rest, str::trim_start);
    let mut keyword = String::new();
    let mut quoted = false;
    for (at, c) in rest.char_indices() {
        match c {
            '"' if quoted => return Some((keyword, rest[at + 1..].trim_start())),
            '"' => quoted = true,
            '=' if !quoted => return Some((keyword, rest[at + 1..].trim_start())),
            c if !quoted && c.is_whitespace() => {
                let after = rest[at..].trim_start();
                let after = after.strip_prefix('=').map_or(after, str::trim_start);
                return Some((keyword, after));
            }
            c => keyword.push(c.to_ascii_lowercase()),
        }
    }
    (!quoted).then_some((keyword, ""))
}

/// Scans `roots` and everything they include (read only, bounded like the host source). A
/// missing file or a glob without matches is skipped, as ssh does. `homes` resolve `~` in
/// includes (ssh uses the home of the user database, which may differ from `$HOME`: every
/// one given is looked at); without one such an include is [`Sharing::Unknown`].
pub fn sharing(roots: &[Root], homes: &[PathBuf]) -> Sharing {
    let mut walk = Walk {
        homes,
        seen: HashSet::new(),
        set: false,
        unclear: false,
    };
    for root in roots {
        walk.file(&root.file, &root.bases, 0);
    }
    if walk.set {
        Sharing::Set
    } else if walk.unclear {
        Sharing::Unknown
    } else {
        Sharing::Unset
    }
}

/// The state of a [`sharing`] scan.
struct Walk<'a> {
    homes: &'a [PathBuf],
    /// Canonical paths of all files read so far.
    seen: HashSet<PathBuf>,
    set: bool,
    unclear: bool,
}

impl Walk<'_> {
    /// Reads `path` (relative includes resolve against each of `bases`) and follows its
    /// includes.
    fn file(&mut self, path: &Path, bases: &[PathBuf], depth: usize) {
        if self.set {
            return;
        }
        if depth > MAX_DEPTH {
            self.unclear = true;
            return;
        }
        let canonical = match path.canonicalize() {
            Ok(canonical) => canonical,
            // Missing, or a link to nothing: ssh skips it too.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                self.unclear = true;
                return;
            }
        };
        if canonical.is_dir() || !self.seen.insert(canonical) {
            return;
        }
        if self.seen.len() > MAX_FILES {
            self.unclear = true;
            return;
        }
        let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(_) => {
                self.unclear = true;
                return;
            }
        };
        let scan = scan_text(&text);
        if scan.sharing {
            self.set = true;
            return;
        }
        self.unclear |= scan.unclear;
        for pattern in &scan.includes {
            let Some(paths) = resolve_in(pattern, bases, self.homes) else {
                self.unclear = true;
                continue;
            };
            for path in paths {
                let (files, complete) = expand_glob(&path);
                self.unclear |= !complete;
                for file in files {
                    self.file(&file, bases, depth + 1);
                }
            }
        }
    }
}

/// The paths an `Include` argument names: `~` and `~/x` in every home, absolute as it is,
/// relative below each of `bases`. `None` when Patina cannot know the path: `~user`, `%`
/// tokens, `$` variables, `~` without a home, or glob(3) syntax that `expand_glob` does not
/// know (`[…]` and `\` escapes: ssh expands them, Patina would skip the file).
pub(super) fn resolve_in(
    pattern: &str,
    bases: &[PathBuf],
    homes: &[PathBuf],
) -> Option<Vec<PathBuf>> {
    if pattern.contains(['%', '$', '[', '\\']) {
        return None;
    }
    if let Some(rest) = pattern
        .strip_prefix("~/")
        .or_else(|| (pattern == "~").then_some(""))
    {
        if homes.is_empty() {
            return None;
        }
        return Some(homes.iter().map(|home| home.join(rest)).collect());
    }
    if pattern.starts_with('~') {
        return None;
    }
    let path = Path::new(pattern);
    Some(if path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        bases.iter().map(|base| base.join(path)).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::super::files::test_support::TempDir;
    use super::*;
    use std::fs;

    fn host(name: &str, user: Option<&str>) -> SshHost {
        SshHost {
            name: name.to_owned(),
            user: user.map(str::to_owned),
        }
    }

    /// Writes the files and reads `<dir>/.ssh/config` with `<dir>` as home.
    fn read(files: &[(&str, &str)]) -> Vec<SshHost> {
        let temp = TempDir::new();
        let ssh = temp.0.join(".ssh");
        for (name, text) in files {
            let path = ssh.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        read_config(&ssh.join("config"), &ssh, Some(&temp.0)).unwrap()
    }

    #[test]
    fn hosts_users_and_patterns() {
        let config = "\
# comment
User global-ignored
Host web01 web02 *.example.org !bad db?
    HostName 10.0.0.1
    User deploy
    User second-ignored
host=db01
  user = root
HOST \"quoted one\" 'single'
Host jump # trailing comment
Host web01
    User other
Host plain
";
        assert_eq!(
            read(&[("config", config)]),
            [
                host("web01", Some("deploy")),
                host("web02", Some("deploy")),
                host("db01", Some("root")),
                host("single", None),
                host("jump", None),
                host("plain", None),
            ]
        );
    }

    #[test]
    fn every_name_a_config_mentions_is_found_for_masking() {
        let dir = TempDir::new();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::write(
            ssh.join("extra"),
            "Host inc\n  HostName inc.internal.example\n  User incuser\n",
        )
        .unwrap();
        std::fs::write(
            ssh.join("config"),
            "Include extra\n\
             Host *.corp.example !bad\n  User wildcard-user\n\
             Match host x\n  User match-user\n\
             Host web db\n  HostName 10.1.2.3\n  HostName=%h.example\n  User deploy\n\
             Host far\n  ProxyJump jumper@hop-1.example:2222,ssh://hop-2.example,[2001:db8::7]:22,none\n",
        )
        .unwrap();
        let named = read_names(&ssh.join("config"), &ssh, Some(dir.path()));
        for host in [
            "web",
            "db",
            "far",
            "inc",
            "10.1.2.3",
            "inc.internal.example",
            "hop-1.example",
            "hop-2.example",
            "2001:db8::7",
        ] {
            assert!(
                named.hosts.iter().any(|h| h == host),
                "{host}: {:?}",
                named.hosts
            );
        }
        for user in ["wildcard-user", "match-user", "deploy", "jumper", "incuser"] {
            assert!(
                named.users.iter().any(|u| u == user),
                "{user}: {:?}",
                named.users
            );
        }
        // No pattern, no `%h`, no "none".
        assert!(
            !named
                .hosts
                .iter()
                .any(|h| h.contains(['*', '%', '!']) || h == "none"),
            "{:?}",
            named.hosts
        );
        // A missing file or a source without paths: nothing.
        assert_eq!(read_names(&ssh.join("none"), &ssh, None), Named::default());
    }

    #[test]
    fn match_blocks_are_skipped() {
        let config = "\
Host a
Match host b exec \"true\"
    User matched
    Include inside_match
Host c
    User cu
";
        assert_eq!(
            read(&[("config", config), ("inside_match", "Host hidden\n")]),
            [host("a", None), host("c", Some("cu"))]
        );
    }

    #[test]
    fn includes_relative_absolute_home_and_globs() {
        let temp = TempDir::new();
        let ssh = temp.0.join(".ssh");
        fs::create_dir_all(ssh.join("config.d")).unwrap();
        fs::create_dir_all(temp.0.join("other")).unwrap();
        let absolute = temp.0.join("other").join("abs.conf");
        fs::write(
            ssh.join("config"),
            format!("Host first\nInclude config.d/*.conf ~/other/home.conf \"{}\"\n    User after-include\nHost last\n", absolute.display()),
        )
        .unwrap();
        fs::write(ssh.join("config.d").join("20-b.conf"), "Host b\n").unwrap();
        fs::write(
            ssh.join("config.d").join("10-a.conf"),
            "User not-for-first\nHost a\n  User au\n",
        )
        .unwrap();
        fs::write(ssh.join("config.d").join(".hidden.conf"), "Host hidden\n").unwrap();
        fs::write(ssh.join("config.d").join("x.txt"), "Host txt\n").unwrap();
        fs::write(temp.0.join("other").join("home.conf"), "Host fromhome\n").unwrap();
        fs::write(&absolute, "Host fromabs\n").unwrap();
        let hosts = read_config(&ssh.join("config"), &ssh, Some(&temp.0)).unwrap();
        assert_eq!(
            hosts,
            [
                host("first", Some("after-include")),
                host("a", Some("au")),
                host("b", None),
                host("fromhome", None),
                host("fromabs", None),
                host("last", None),
            ]
        );
    }

    #[test]
    fn include_cycles_and_depth_are_bounded() {
        // A includes itself and B, B includes A: every file once.
        assert_eq!(
            read(&[
                ("config", "Host top\nInclude a\n"),
                ("a", "Host ha\nInclude a b\n"),
                ("b", "Host hb\nInclude a config\n")
            ]),
            [host("top", None), host("ha", None), host("hb", None)]
        );
        // A chain deeper than the limit stops there.
        let mut files: Vec<(String, String)> = (0..30)
            .map(|i| (format!("f{i}"), format!("Host h{i}\nInclude f{}\n", i + 1)))
            .collect();
        files.push(("config".into(), "Include f0\n".into()));
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let hosts = read(&borrowed);
        assert_eq!(hosts.len(), MAX_DEPTH);
        assert_eq!(hosts.last().unwrap().name, format!("h{}", MAX_DEPTH - 1));
    }

    #[test]
    fn missing_files_and_bad_lines() {
        let temp = TempDir::new();
        assert!(read_config(&temp.0.join("nope"), &temp.0, None)
            .unwrap()
            .is_empty());
        assert_eq!(
            read(&[("config", "Include missing/* nothere\nHost \"open\nHost ok\nHost bad%h a;b -x ok2\n   \n\t# x\nUser\nHost\n")]),
            [host("ok", None), host("ok2", None)]
        );
        // Invalid users are not taken over.
        assert_eq!(read(&[("config", "Host a\n User %u\n")]), [host("a", None)]);
    }

    #[test]
    fn source_marks_hosts() {
        let temp = TempDir::new();
        let ssh = temp.0.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        fs::write(ssh.join("config"), "Host web\n User u\n").unwrap();
        let source =
            SshConfigSource::with_paths(ssh.join("config"), ssh.clone(), Some(temp.0.clone()));
        assert_eq!(source.id(), "ssh");
        let hosts = source.load().unwrap();
        assert_eq!(
            hosts,
            [Host {
                name: "web".into(),
                user: Some("u".into()),
                source: SourceId::SshConfig,
                connect: Connect::Ssh
            }]
        );
        assert!(SshConfigSource::new().load().unwrap().is_empty());
    }

    #[test]
    fn argument_splitting() {
        assert_eq!(
            split_args("a \"b c\" 'd e' f\\ g"),
            Some(vec!["a".into(), "b c".into(), "d e".into(), "f g".into()])
        );
        assert_eq!(split_args("a #b"), Some(vec!["a".into()]));
        assert_eq!(split_args("a#b"), Some(vec!["a#b".into()]));
        assert_eq!(split_args("\"unterminated"), None);
        assert_eq!(split_args(""), Some(vec![]));
        assert_eq!(split_line("Host=a"), Some(("Host", vec!["a".into()])));
        assert_eq!(split_line("Host = a"), Some(("Host", vec!["a".into()])));
        assert_eq!(split_line("  # c"), None);
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.conf", "a.conf"));
        assert!(wildcard_match("*", "x"));
        assert!(wildcard_match("a?c", "abc"));
        assert!(wildcard_match("*a*b*", "xxaxxbxx"));
        assert!(!wildcard_match("*.conf", "a.conff"));
        assert!(!wildcard_match("a?c", "ac"));
        assert!(wildcard_match("**", ""));
    }

    #[test]
    fn the_scan_finds_sharing_keywords_anywhere() {
        for text in [
            "ControlMaster auto\n",
            "controlpath=~/.ssh/cm-%C\n",
            "Host x\n  ControlPersist 10m\n",
            "Match host y\n\tCONTROLMASTER no\n",
            "Host a\nControlPath = none\n",
        ] {
            assert!(scan_text(text).sharing, "{text:?}");
        }
        for text in [
            "# ControlMaster auto\n",
            "   # ControlPath x\n",
            "ControlMasterX yes\n",
            "Host controlmaster\n",
            "HostName controlpath.example\n",
            "",
        ] {
            assert!(!scan_text(text).sharing, "{text:?}");
        }
        let scan =
            scan_text("Include a b\nHost x\n  Include \"c d\"\nMatch all\n  include=e # note\n");
        assert_eq!(scan.includes, ["a", "b", "c d", "e"]);
        assert!(!scan.unclear);
        assert!(scan_text("Include \"open\n").unclear);
    }

    /// A home with `.ssh/<name>` files; returns the home.
    fn ssh_home(files: &[(&str, &[u8])]) -> TempDir {
        let temp = TempDir::new();
        for (name, bytes) in files {
            let path = temp.0.join(".ssh").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        temp
    }

    /// The user's root of `home`, scanned with `home` as the only home.
    fn sharing_of(home: &TempDir) -> Sharing {
        let ssh = home.0.join(".ssh");
        let root = Root {
            file: ssh.join("config"),
            bases: vec![ssh],
        };
        sharing(&[root], std::slice::from_ref(&home.0))
    }

    #[test]
    fn sharing_in_the_files_or_their_includes() {
        assert_eq!(sharing(&[], &[]), Sharing::Unset);
        assert_eq!(sharing_of(&ssh_home(&[])), Sharing::Unset);
        assert_eq!(
            sharing_of(&ssh_home(&[("config", b"Host a\n User u\n")])),
            Sharing::Unset
        );
        assert_eq!(
            sharing_of(&ssh_home(&[("config", b"Host *\n ControlMaster no\n")])),
            Sharing::Set
        );
        // Only in an included file: relative, with a glob, from home, inside Match.
        for (config, extra) in [
            ("Include extra\n", "extra"),
            ("Include conf.d/*.conf\n", "conf.d/10-x.conf"),
            ("Include ~/.ssh/other\n", "other"),
            ("Match host x\n  Include deep\n", "deep"),
        ] {
            let home = ssh_home(&[
                ("config", config.as_bytes()),
                (extra, b"ControlPersist 60\n"),
            ]);
            assert_eq!(sharing_of(&home), Sharing::Set, "{config}");
        }
        // Absolute include.
        let other = TempDir::new();
        let absolute = other.0.join("abs.conf");
        fs::write(&absolute, "ControlPath /x/%C\n").unwrap();
        let config = format!("Include {}\n", absolute.display());
        let home = ssh_home(&[("config", config.as_bytes())]);
        assert_eq!(sharing_of(&home), Sharing::Set);
        // Missing includes and globs without matches are skipped.
        let home = ssh_home(&[("config", b"Include nothere conf.d/*.conf\nHost a\n")]);
        assert_eq!(sharing_of(&home), Sharing::Unset);
        // A cycle ends.
        let home = ssh_home(&[("config", b"Include a\n"), ("a", b"Include config a\n")]);
        assert_eq!(sharing_of(&home), Sharing::Unset);
    }

    #[test]
    fn what_the_scan_cannot_know_is_unknown() {
        for config in [
            "Include %d/extra\n",
            "Include ${HOME}/extra\n",
            "Include ~bob/extra\n",
            "Include \"unterminated\n",
        ] {
            let home = ssh_home(&[("config", config.as_bytes())]);
            assert_eq!(sharing_of(&home), Sharing::Unknown, "{config}");
        }
        // `~` without a home.
        let home = ssh_home(&[("config", b"Include ~/x\n")]);
        let ssh = home.0.join(".ssh");
        let root = Root {
            file: ssh.join("config"),
            bases: vec![ssh],
        };
        assert_eq!(sharing(&[root], &[]), Sharing::Unknown);
        // Not UTF-8, too large.
        let home = ssh_home(&[("config", b"Host \xff\n")]);
        assert_eq!(sharing_of(&home), Sharing::Unknown);
        let big = vec![b'#'; MAX_FILE_BYTES as usize + 1];
        let home = ssh_home(&[("config", b"Include big\n"), ("big", &big)]);
        assert_eq!(sharing_of(&home), Sharing::Unknown);
        // A keyword that is found wins over an unclear file.
        let home = ssh_home(&[("config", b"Include %d/x\nControlMaster auto\n")]);
        assert_eq!(sharing_of(&home), Sharing::Set);
        // Deeper than the limit.
        let mut files: Vec<(String, Vec<u8>)> = (0..MAX_DEPTH + 2)
            .map(|i| {
                (
                    format!("f{i}"),
                    format!("Include f{}\n", i + 1).into_bytes(),
                )
            })
            .collect();
        files.push(("config".into(), b"Include f0\n".to_vec()));
        let borrowed: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        assert_eq!(sharing_of(&ssh_home(&borrowed)), Sharing::Unknown);
        // More files than the limit.
        let mut files: Vec<(String, Vec<u8>)> = (0..MAX_FILES + 1)
            .map(|i| (format!("d/f{i:03}"), b"Host x\n".to_vec()))
            .collect();
        files.push(("config".into(), b"Include d/*\n".to_vec()));
        let borrowed: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        assert_eq!(sharing_of(&ssh_home(&borrowed)), Sharing::Unknown);
    }

    #[test]
    fn an_unreadable_file_is_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let home = ssh_home(&[("config", b"Include secret\n"), ("secret", b"Host a\n")]);
        let secret = home.0.join(".ssh").join("secret");
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
        // root reads it anyway: nothing to check then.
        if fs::read(&secret).is_err() {
            assert_eq!(sharing_of(&home), Sharing::Unknown);
        }
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    }

    #[test]
    fn relative_includes_resolve_against_their_root_and_every_home_is_used() {
        let system = TempDir::new();
        fs::create_dir_all(system.0.join("ssh_config.d")).unwrap();
        fs::write(system.0.join("ssh_config"), "Include ssh_config.d/*.conf\n").unwrap();
        fs::write(
            system.0.join("ssh_config.d").join("50-mux.conf"),
            "ControlMaster auto\n",
        )
        .unwrap();
        let root = Root {
            file: system.0.join("ssh_config"),
            bases: vec![system.0.clone()],
        };
        assert_eq!(sharing(&[root], &[]), Sharing::Set);
        // `~/x` is looked up in each home.
        let first = ssh_home(&[]);
        let second = ssh_home(&[("mux", b"ControlPersist yes\n")]);
        let config = first.0.join("cfg");
        fs::write(&config, "Include ~/.ssh/mux\n").unwrap();
        let root = Root {
            file: config,
            bases: vec![first.0.clone()],
        };
        assert_eq!(
            sharing(std::slice::from_ref(&root), std::slice::from_ref(&first.0)),
            Sharing::Unset
        );
        assert_eq!(
            sharing(&[root], &[first.0.clone(), second.0.clone()]),
            Sharing::Set
        );
    }

    /// Glob syntax ssh expands (glob(3)) but Patina does not: the scan cannot know which files
    /// ssh reads, so it is `Unknown`, never `Unset` (Patina would override the user's own
    /// ControlPath otherwise).
    #[test]
    fn globs_patina_cannot_expand_are_unknown() {
        for config in [
            "Include conf.d/[0-9]*.conf\n",
            "Include conf.d/[5]0-mux.conf\n",
            "Include conf.d/\\[5]0-mux.conf\n",
            "Include conf.d/5\\0-mux.conf\n",
        ] {
            let home = ssh_home(&[
                ("config", config.as_bytes()),
                ("conf.d/50-mux.conf", b"ControlPath /x/%C\n"),
            ]);
            assert_eq!(sharing_of(&home), Sharing::Unknown, "{config}");
        }
        // A plain glob still finds the file.
        let home = ssh_home(&[
            ("config", b"Include conf.d/*.conf\n"),
            ("conf.d/50-mux.conf", b"ControlPath /x/%C\n"),
        ]);
        assert_eq!(sharing_of(&home), Sharing::Set);
    }

    #[test]
    fn a_glob_folder_with_a_name_that_is_not_utf8_is_unknown() {
        use std::os::unix::ffi::OsStrExt;
        let home = ssh_home(&[("config", b"Include conf.d/*\n"), ("conf.d/a", b"Host a\n")]);
        let odd = home
            .0
            .join(".ssh")
            .join("conf.d")
            .join(std::ffi::OsStr::from_bytes(b"mux-\xff"));
        // Some file systems refuse such names: nothing to check then.
        if fs::write(&odd, "ControlMaster auto\n").is_ok() {
            assert_eq!(sharing_of(&home), Sharing::Unknown);
        }
    }

    #[test]
    fn a_glob_folder_that_cannot_be_listed_is_unknown() {
        use std::os::unix::fs::PermissionsExt;
        let home = ssh_home(&[("config", b"Include conf.d/*\n"), ("conf.d/a", b"Host a\n")]);
        let folder = home.0.join(".ssh").join("conf.d");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o000)).unwrap();
        // root lists it anyway: nothing to check then.
        if fs::read_dir(&folder).is_err() {
            assert_eq!(sharing_of(&home), Sharing::Unknown);
        }
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(sharing_of(&home), Sharing::Unset);
        // A glob below a file (not a folder) matches nothing, as for ssh.
        let home = ssh_home(&[("config", b"Include config/*\nHost a\n")]);
        assert_eq!(sharing_of(&home), Sharing::Unset);
    }

    #[test]
    fn more_glob_matches_than_the_limit_are_unknown() {
        // Folders, so the file limit does not end the scan first; only the last one, which the
        // cut would drop, holds the file.
        let home = ssh_home(&[("config", b"Include d/*/mux\n")]);
        for i in 0..=MAX_GLOB_MATCHES {
            fs::create_dir_all(home.0.join(".ssh").join("d").join(format!("x{i:05}"))).unwrap();
        }
        let last = format!("d/x{MAX_GLOB_MATCHES:05}/mux");
        fs::write(home.0.join(".ssh").join(last), "ControlMaster auto\n").unwrap();
        assert_eq!(sharing_of(&home), Sharing::Unknown);
    }

    /// Keyword forms OpenSSH accepts (its `strdelim`): a quoted keyword, and an `=` before it.
    #[test]
    fn keywords_are_read_as_ssh_reads_them() {
        for text in [
            "\"ControlPath\" /tmp/q1-%C\n",
            "=ControlPath /tmp/q2-%C\n",
            "  = ControlMaster auto\n",
            "Control\"Persist\" 1m\n",
            "\"ControlMaster\"=auto\n",
        ] {
            assert!(scan_text(text).sharing, "{text:?}");
        }
        for text in [
            "\"Include\" x\n",
            "= Include x\n",
            "=Include=x\n",
            "Include = x\n",
        ] {
            let scan = scan_text(text);
            assert_eq!(scan.includes, ["x"], "{text:?}");
            assert!(!scan.unclear && !scan.sharing, "{text:?}");
        }
        // ssh ignores these: an empty keyword (two `=`), a comment.
        for text in ["= =ControlMaster auto\n", "#\"ControlMaster auto\n"] {
            assert!(!scan_text(text).sharing, "{text:?}");
        }
        // A keyword whose quote does not end is not read for sure.
        assert!(scan_text("\"ControlMaster auto\n").unclear);
        // And through a file: a quoted include is followed.
        let home = ssh_home(&[
            ("config", b"\"Include\" extra\n"),
            ("extra", b"=ControlPersist 1m\n"),
        ]);
        assert_eq!(sharing_of(&home), Sharing::Set);
    }

    #[test]
    fn relative_includes_resolve_below_every_base() {
        let passwd = ssh_home(&[("config", b"Include extra\n")]);
        let env = ssh_home(&[("extra", b"ControlPersist 1m\n")]);
        let root = |bases: Vec<PathBuf>| Root {
            file: passwd.0.join(".ssh").join("config"),
            bases,
        };
        let homes = [passwd.0.clone(), env.0.clone()];
        assert_eq!(
            sharing(&[root(vec![passwd.0.join(".ssh")])], &homes),
            Sharing::Unset
        );
        assert_eq!(
            sharing(
                &[root(vec![passwd.0.join(".ssh"), env.0.join(".ssh")])],
                &homes
            ),
            Sharing::Set
        );
    }
}
