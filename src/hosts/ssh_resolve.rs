// SPDX-License-Identifier: GPL-3.0-or-later
//! Where ssh connects to for a host, read from the ssh configuration without running ssh.
//!
//! `ssh -G` would print it, but it evaluates `Match exec` lines and so runs their commands:
//! opening a panel must not do that. This reader follows ssh's rules for the few keywords that
//! decide the address: `HostName`, `Port`, `ProxyJump` and `ProxyCommand`, the first value
//! obtained wins, the user's file before the system's, `Host` patterns with `*`, `?` and `!`,
//! `Include` inside a `Host` block only when the block applies.
//!
//! It never guesses. The answer is "unsure" (the caller offers `ssh -G` on an explicit click)
//! while one of the keywords is still unset and something comes up that only ssh can decide:
//! a `Match` block (or a file it includes) that sets one of them or includes more, a
//! `CanonicalizeHostname` other than `no` (ssh reads the files again with another name), `%`
//! tokens other than `%h` and `%%` in `HostName`, a port that is not a number, an `Include`
//! Patina cannot resolve (see `ssh_config::resolve_in`), a file that cannot be read, a line
//! that cannot be split, or more files or nesting than the limits. Once all keywords are set,
//! nothing after them can change the answer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::ssh_config::{
    expand_glob, resolve_in, split_args, ssh_keyword, wildcard_match, Root, MAX_DEPTH, MAX_FILES,
    MAX_FILE_BYTES,
};
use crate::i18n::{fill, tr};

/// Where a connection to a host goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub port: u16,
    /// ssh goes through a jump host or a proxy command: a direct connection says nothing.
    pub proxied: bool,
}

/// Where ssh connects for `name`, from `roots` (read in order) with `homes` for `~`. `Err`:
/// unsure, and why (printable; the caller offers `ssh -G`).
pub fn resolve(name: &str, roots: &[Root], homes: &[PathBuf]) -> Result<Target, String> {
    let mut reader = Resolver {
        name: name.to_ascii_lowercase(),
        homes,
        seen: HashSet::new(),
        hostname: None,
        port: None,
        proxied: None,
        unsure: None,
    };
    for root in roots {
        reader.file(&root.file, &root.bases, 0, Zone::Active);
    }
    if let Some(reason) = reader.unsure {
        return Err(reason);
    }
    Ok(Target {
        host: reader.hostname.unwrap_or_else(|| name.to_owned()),
        port: reader.port.unwrap_or(22),
        proxied: reader.proxied.unwrap_or(false),
    })
}

/// How the lines of a file apply.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    /// As ssh reads them: `Host` lines decide.
    Active,
    /// Included from a `Match` block: only ssh knows whether any of it applies.
    Match,
}

struct Resolver<'a> {
    /// The host name as ssh matches it (lower case).
    name: String,
    homes: &'a [PathBuf],
    /// Canonical paths of all files read so far.
    seen: HashSet<PathBuf>,
    hostname: Option<String>,
    port: Option<u16>,
    proxied: Option<bool>,
    /// The first reason to be unsure.
    unsure: Option<String>,
}

impl Resolver<'_> {
    /// All keywords have their value: nothing later changes the answer.
    fn settled(&self) -> bool {
        self.hostname.is_some() && self.port.is_some() && self.proxied.is_some()
    }

    /// Something only ssh can decide; it matters only while a keyword is still unset.
    fn doubt(&mut self, reason: String) {
        if self.unsure.is_none() && !self.settled() {
            self.unsure = Some(reason);
        }
    }

    fn file(&mut self, path: &Path, bases: &[PathBuf], depth: usize, zone: Zone) {
        if self.settled() || self.unsure.is_some() {
            return;
        }
        let shown = || super::printable(&path.display().to_string());
        if depth > MAX_DEPTH {
            self.doubt(tr("The ssh configuration nests too deep.").to_owned());
            return;
        }
        let canonical = match path.canonicalize() {
            Ok(canonical) => canonical,
            // Missing: ssh skips it too.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => return self.doubt(fill(tr("{file} cannot be read."), &[("file", &shown())])),
        };
        if canonical.is_dir() || !self.seen.insert(canonical) {
            return;
        }
        if self.seen.len() > MAX_FILES {
            self.doubt(tr("The ssh configuration has too many files.").to_owned());
            return;
        }
        let text = match super::files::read_bounded(path, MAX_FILE_BYTES) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(_) => return self.doubt(fill(tr("{file} cannot be read."), &[("file", &shown())])),
        };
        self.lines(&text, bases, depth, zone, &shown());
    }

    fn lines(&mut self, text: &str, bases: &[PathBuf], depth: usize, zone: Zone, shown: &str) {
        // An included file starts in the state of the line that included it.
        let mut active = true;
        let mut in_match = zone == Zone::Match;
        for line in text.lines() {
            if self.settled() || self.unsure.is_some() {
                return;
            }
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let unclear = || {
                fill(
                    tr("{file} has a line Patina cannot read."),
                    &[("file", shown)],
                )
            };
            let Some((keyword, rest)) = ssh_keyword(trimmed) else {
                self.doubt(unclear());
                continue;
            };
            let Some(args) = split_args(rest) else {
                self.doubt(unclear());
                continue;
            };
            let value = args.first().map(String::as_str).unwrap_or_default();
            match keyword.as_str() {
                "host" if zone == Zone::Active => {
                    in_match = false;
                    active = self.host_applies(&args);
                }
                "match" => in_match = true,
                "include" if in_match => self.include(&args, bases, depth, Zone::Match),
                "hostname" | "port" | "proxyjump" | "proxycommand" if in_match => {
                    let unset = match keyword.as_str() {
                        "hostname" => self.hostname.is_none(),
                        "port" => self.port.is_none(),
                        _ => self.proxied.is_none(),
                    };
                    if unset {
                        self.doubt(fill(
                            tr("A Match block in {file} may set where ssh connects."),
                            &[("file", shown)],
                        ));
                    }
                }
                "canonicalizehostname"
                    if (active || in_match) && !value.eq_ignore_ascii_case("no") =>
                {
                    self.doubt(
                        tr("ssh canonicalizes host names (CanonicalizeHostname).").to_owned(),
                    );
                }
                _ if !active || in_match => {}
                "hostname" if self.hostname.is_none() && !value.is_empty() => {
                    match expand_hostname(value, &self.name) {
                        Some(host) => self.hostname = Some(host),
                        None => self.doubt(fill(
                            tr("HostName {value} uses tokens only ssh can expand."),
                            &[("value", &super::printable_max(value, 80))],
                        )),
                    }
                }
                "port" if self.port.is_none() && !value.is_empty() => match value.parse::<u16>() {
                    Ok(port) if port > 0 => self.port = Some(port),
                    _ => self.doubt(fill(
                        tr("Port {value} is not a number."),
                        &[("value", &super::printable_max(value, 80))],
                    )),
                },
                "proxyjump" | "proxycommand" if self.proxied.is_none() && !value.is_empty() => {
                    self.proxied = Some(!value.eq_ignore_ascii_case("none"));
                }
                "include" => self.include(&args, bases, depth, zone),
                _ => {}
            }
        }
    }

    /// Reads the files `patterns` name.
    fn include(&mut self, patterns: &[String], bases: &[PathBuf], depth: usize, zone: Zone) {
        for pattern in patterns {
            let Some(paths) = resolve_in(pattern, bases, self.homes) else {
                self.doubt(fill(
                    tr("Include {pattern} names files only ssh can find."),
                    &[("pattern", &super::printable_max(pattern, 80))],
                ));
                return;
            };
            for path in paths {
                let (files, complete) = expand_glob(&path);
                if !complete {
                    self.doubt(fill(
                        tr("Include {pattern} names files only ssh can find."),
                        &[("pattern", &super::printable_max(pattern, 80))],
                    ));
                    return;
                }
                for file in files {
                    self.file(&file, bases, depth + 1, zone);
                }
            }
        }
    }

    /// Whether a `Host` line applies: one of its patterns matches and none of its negated ones.
    fn host_applies(&self, patterns: &[String]) -> bool {
        let mut applies = false;
        for pattern in patterns {
            let pattern = pattern.to_ascii_lowercase();
            match pattern.strip_prefix('!') {
                Some(negated) if wildcard_match(negated, &self.name) => return false,
                Some(_) => {}
                None => applies |= wildcard_match(&pattern, &self.name),
            }
        }
        applies
    }
}

/// `HostName` with `%h` (the host name) and `%%` expanded; `None` for any other token.
fn expand_hostname(value: &str, name: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'h' => out.push_str(name),
            '%' => out.push('%'),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TempDir;
    use std::fs;

    /// Writes the files below `<dir>/.ssh` (`/sys` …: the system folder) and resolves `name`.
    fn resolve_in_files(name: &str, files: &[(&str, &str)]) -> Result<Target, String> {
        let dir = TempDir::sub("ssh-resolve");
        let ssh = dir.join(".ssh");
        let system = dir.join("sys");
        for (file, text) in files {
            let path = match file.strip_prefix("/sys/") {
                Some(rest) => system.join(rest),
                None => ssh.join(file),
            };
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let roots = [
            Root {
                file: ssh.join("config"),
                bases: vec![ssh.clone()],
            },
            Root {
                file: system.join("ssh_config"),
                bases: vec![system.clone()],
            },
        ];
        resolve(name, &roots, &[dir.to_path_buf()])
    }

    fn target(host: &str, port: u16, proxied: bool) -> Target {
        Target {
            host: host.into(),
            port,
            proxied,
        }
    }

    #[test]
    fn first_value_wins_across_blocks_and_files() {
        let config = "\
Port 2200
Host web* !web9
    HostName %h.example.org
    Port 2222
Host *
    HostName fallback
    ProxyJump none
";
        let system = "Host *\n  Port 9\n  ProxyJump bastion\n";
        let files = [("config", config), ("/sys/ssh_config", system)];
        assert_eq!(
            resolve_in_files("Web1", &files),
            Ok(target("web1.example.org", 2200, false))
        );
        assert_eq!(
            resolve_in_files("web9", &files),
            Ok(target("fallback", 2200, false)),
            "a negated pattern takes the block away"
        );
        // Nothing in the user's file: the system's file applies.
        let files = [
            ("config", "Host other\n Port 1\n"),
            ("/sys/ssh_config", system),
        ];
        assert_eq!(resolve_in_files("db", &files), Ok(target("db", 9, true)));
        // No file at all: the name on port 22.
        assert_eq!(resolve_in_files("db", &[]), Ok(target("db", 22, false)));
        assert_eq!(
            resolve_in_files("db", &[("config", "Host db\n ProxyCommand nc %h %p\n")]),
            Ok(target("db", 22, true))
        );
    }

    #[test]
    fn includes_follow_the_block_that_includes_them() {
        let files = [
            (
                "config",
                "Host other\n  Include conf.d/*.conf\nHost db\n  Include ~/.ssh/db.conf\n",
            ),
            ("conf.d/a.conf", "Port 1\n"),
            ("db.conf", "HostName 10.0.0.7\nHost *\nPort 2022\n"),
        ];
        assert_eq!(
            resolve_in_files("db", &files),
            Ok(target("10.0.0.7", 2022, false)),
            "the include of a block that does not apply is not read"
        );
    }

    #[test]
    fn match_blocks_make_it_unsure_only_while_they_matter() {
        // `Match exec` may set the address: only ssh can tell.
        let files = [(
            "config",
            "Match exec \"true\"\n  HostName elsewhere\nHost db\n  Port 2\n",
        )];
        assert!(resolve_in_files("db", &files).is_err());
        // Everything set before the Match block: it cannot change anything.
        let files = [(
            "config",
            "Host db\n HostName h\n Port 2\n ProxyJump none\nMatch exec \"x\"\n HostName y\n",
        )];
        assert_eq!(resolve_in_files("db", &files), Ok(target("h", 2, false)));
        // A Match block that sets something else (and what it includes) is harmless.
        let files = [
            ("config", "Match final all\n  User x\n  Include crypto\n"),
            ("crypto", "Ciphers aes256-gcm@openssh.com\n"),
        ];
        assert_eq!(resolve_in_files("db", &files), Ok(target("db", 22, false)));
        // …unless the included file sets a keyword.
        let files = [
            ("config", "Match all\n  Include more\n"),
            ("more", "Host *\nPort 7\n"),
        ];
        assert!(resolve_in_files("db", &files).is_err());
        // After a Match block a Host line counts again.
        let files = [("config", "Match all\n  User x\nHost db\n  Port 3\n")];
        assert_eq!(resolve_in_files("db", &files), Ok(target("db", 3, false)));
    }

    #[test]
    fn anything_only_ssh_can_decide_is_unsure() {
        for config in [
            "Host db\n  HostName %n.example\n",
            "Host db\n  HostName %\n",
            "Host db\n  Port ssh\n",
            "CanonicalizeHostname yes\n",
            "Include %d/x\n",
            "Include ~bob/x\n",
            "Include ${HOME}/x\n",
            "Host \"db\n",
        ] {
            assert!(
                resolve_in_files("db", &[("config", config)]).is_err(),
                "{config:?}"
            );
        }
        // In a block that does not apply, none of it matters.
        assert_eq!(
            resolve_in_files("db", &[("config", "Host web\n  Port ssh\n  HostName %n\n")]),
            Ok(target("db", 22, false))
        );
        assert_eq!(expand_hostname("%h.%%.x", "db").as_deref(), Some("db.%.x"));
    }
}
