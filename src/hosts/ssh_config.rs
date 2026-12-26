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

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use super::launch::{validate_host, validate_user};
use super::{Connect, Host, HostSource, SourceId, SOURCE_SSH};
use crate::i18n::tr;

/// OpenSSH's own nesting limit for `Include`.
const MAX_DEPTH: usize = 16;
const MAX_FILES: usize = 256;
const MAX_FILE_BYTES: u64 = 1024 * 1024;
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
    };
    if let Ok(canonical) = config.canonicalize() {
        reader.seen.insert(canonical);
    }
    reader.parse(&text, 0);
    Ok(reader.hosts)
}

struct Reader<'a> {
    ssh_dir: &'a Path,
    home: Option<&'a Path>,
    hosts: Vec<SshHost>,
    /// Lower-case name → position in `hosts`.
    index: HashMap<String, usize>,
    /// Canonical paths of all files read so far.
    seen: HashSet<PathBuf>,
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
                "user" => {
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
        for file in expand_glob(&path) {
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

/// Paths matching `path`, where `*` and `?` may appear in any component.
fn expand_glob(path: &Path) -> Vec<PathBuf> {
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
            let Ok(entries) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .filter(|name| {
                    (pattern.starts_with('.') || !name.starts_with('.'))
                        && wildcard_match(pattern, name)
                })
                .collect();
            names.sort();
            for name in names {
                if next.len() >= MAX_GLOB_MATCHES {
                    break;
                }
                next.push(base.join(name));
            }
        }
        current = next;
    }
    current.retain(|path| !path.as_os_str().is_empty());
    current
}

/// Shell-style matching with `*` (any run) and `?` (one character).
fn wildcard_match(pattern: &str, text: &str) -> bool {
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
}
