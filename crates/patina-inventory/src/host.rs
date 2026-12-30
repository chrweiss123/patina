// SPDX-License-Identifier: GPL-3.0-or-later
//! A host of the inventory, where it came from, and the checks a host passes.

use patina_ids::{valid_id, HostKey, ModuleId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::Ipv6Addr;

/// Longest host name (as in DNS) and longest user name.
pub const MAX_NAME: usize = 253;
const MAX_LABEL: usize = 63;
const MAX_USER: usize = 64;
/// Longest tag or group name (characters) and most of each per host.
pub const MAX_LABEL_CHARS: usize = 64;
pub const MAX_LABELS: usize = 32;
/// Longest value of a `meta` entry (bytes).
const MAX_META: usize = 512;

/// Where an entry came from. Entries of one source are replaced together.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Source {
    /// A `Host` block of an ssh configuration file.
    SshConfig { file: String, line: u32 },
    /// Typed in by the user.
    Manual,
    /// Provided by a module (a Teleport or Tailscale listing, ...).
    Module(ModuleId),
}

impl Source {
    /// The same origin: the same file (not the same line), manual, or the same module.
    pub fn same_origin(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::SshConfig { file: a, .. }, Source::SshConfig { file: b, .. }) => a == b,
            (Source::Manual, Source::Manual) => true,
            (Source::Module(a), Source::Module(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub key: HostKey,
    /// What the user types and sees: the alias of the ssh configuration.
    pub name: String,
    /// What is connected to (the name itself when nothing else is known).
    pub hostname: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    /// Lower case.
    pub tags: BTreeSet<String>,
    pub groups: BTreeSet<String>,
    pub source: Source,
    /// More facts of the source (`proxyjump`); data only, validated like the rest.
    pub meta: BTreeMap<String, String>,
}

impl Host {
    /// A manual host: key `manual.<name>`, connects to `hostname`.
    pub fn manual(name: &str, hostname: &str) -> Host {
        Host {
            key: HostKey(format!("manual.{}", slug(name))),
            name: name.to_owned(),
            hostname: hostname.to_owned(),
            user: None,
            port: None,
            tags: BTreeSet::new(),
            groups: BTreeSet::new(),
            source: Source::Manual,
            meta: BTreeMap::new(),
        }
    }

    /// Checks everything a host must pass before it is stored (the same rules the ssh_config
    /// reader applies): ids, names that are safe as arguments of ssh, ports, labels.
    pub fn validate(&self) -> Result<(), HostError> {
        if !valid_id(&self.key.0) {
            return Err(HostError::Key);
        }
        if !valid_name(&self.name) {
            return Err(HostError::Name);
        }
        if !valid_hostname(&self.hostname) {
            return Err(HostError::Hostname);
        }
        if self.user.as_deref().is_some_and(|u| !valid_user(u)) {
            return Err(HostError::User);
        }
        if self.port == Some(0) {
            return Err(HostError::Port);
        }
        if self.tags.len() > MAX_LABELS
            || self.groups.len() > MAX_LABELS
            || self
                .tags
                .iter()
                .chain(&self.groups)
                .any(|l| !valid_label(l))
            || self.tags.iter().any(|t| *t != t.to_lowercase())
        {
            return Err(HostError::Label);
        }
        if self.meta.len() > MAX_LABELS
            || self
                .meta
                .iter()
                .any(|(k, v)| !valid_id(k) || v.len() > MAX_META || v.chars().any(char::is_control))
        {
            return Err(HostError::Meta);
        }
        Ok(())
    }

    /// Fills what this host lacks from `other` (the same name in another block), and joins
    /// tags and groups.
    pub(crate) fn absorb(&mut self, other: Host) {
        if self.user.is_none() {
            self.user = other.user;
        }
        if self.port.is_none() {
            self.port = other.port;
        }
        for (k, v) in other.meta {
            self.meta.entry(k).or_insert(v);
        }
        for t in other.tags {
            if self.tags.len() < MAX_LABELS {
                self.tags.insert(t);
            }
        }
        for g in other.groups {
            if self.groups.len() < MAX_LABELS {
                self.groups.insert(g);
            }
        }
    }
}

/// Why a host is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostError {
    Key,
    Name,
    Hostname,
    User,
    Port,
    Label,
    Meta,
    /// A host with this key exists.
    Duplicate,
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HostError::Key => "the key is not a valid id",
            HostError::Name => "the name is not a valid host name",
            HostError::Hostname => "the host name is not valid",
            HostError::User => "the user name is not valid",
            HostError::Port => "the port must be 1 to 65535",
            HostError::Label => "a tag or group is not valid (or there are too many)",
            HostError::Meta => "a meta entry is not valid",
            HostError::Duplicate => "a host with this key exists",
        })
    }
}
impl std::error::Error for HostError {}

/// The part of a key that comes from a name: lower case, everything outside `[a-z0-9._-]`
/// becomes `_`, at most 100 characters, no empty `.` part.
pub(crate) fn slug(name: &str) -> String {
    let mut s: String = name
        .chars()
        .take(100)
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // `a..b`, `.a`, `a.` are no ids.
    s = s
        .split('.')
        .map(|p| if p.is_empty() { "_" } else { p })
        .collect::<Vec<_>>()
        .join(".");
    s
}

/// A name of a host entry (an alias): labels of ASCII letters, digits, `-`, `_`, separated by
/// single dots, none starting with `-` (so it can never be read as an option of ssh).
pub fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= MAX_LABEL
                && !label.starts_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// A name or an IPv6 address (bare or in brackets, with an optional zone).
pub fn valid_hostname(s: &str) -> bool {
    if s.contains(':') || s.starts_with('[') {
        return valid_ipv6(
            s.strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(s),
        );
    }
    valid_name(s)
}

fn valid_ipv6(text: &str) -> bool {
    let (address, zone) = match text.split_once('%') {
        Some((a, z)) => (a, Some(z)),
        None => (text, None),
    };
    let zone_ok = zone.is_none_or(|z| {
        !z.is_empty()
            && z.len() <= MAX_LABEL
            && !z.starts_with('-')
            && z.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    });
    zone_ok && address.parse::<Ipv6Addr>().is_ok()
}

pub fn valid_user(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_USER
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A tag or group: 1 to 64 characters, no whitespace, control characters or commas.
pub fn valid_label(s: &str) -> bool {
    !s.is_empty()
        && s.chars().count() <= MAX_LABEL_CHARS
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ',')
}

/// `[user@]host[:port]` hops separated by commas (`ProxyJump`), at most 8.
pub(crate) fn valid_jump(s: &str) -> bool {
    let hops: Vec<&str> = s.split(',').collect();
    hops.len() <= 8
        && hops.iter().all(|hop| {
            let rest = match hop.rsplit_once('@') {
                Some((user, rest)) if valid_user(user) => rest,
                Some(_) => return false,
                None => hop,
            };
            if let Some(v6) = rest.strip_prefix('[') {
                return match v6.split_once(']') {
                    Some((addr, tail)) => {
                        valid_ipv6(addr)
                            && (tail.is_empty()
                                || tail.strip_prefix(':').is_some_and(valid_port_text))
                    }
                    None => false,
                };
            }
            match rest.rsplit_once(':') {
                Some((host, port)) => valid_name(host) && valid_port_text(port),
                None => valid_name(rest),
            }
        })
}

fn valid_port_text(s: &str) -> bool {
    s.len() <= 5 && s.parse::<u16>().is_ok_and(|p| p > 0)
}

/// Whether the glob `pattern` (`*` any run, `?` one character) matches the whole `text`,
/// ignoring case. Patterns over 256 characters match nothing. Iterative; time is at most
/// pattern length times text length.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern.chars().count() > 256 || text.len() > 4096 {
        return false;
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ti));
                pi += 1;
            }
            Some(&c) if c == '?' || c == t[ti] => {
                pi += 1;
                ti += 1;
            }
            _ => match star {
                Some((sp, st)) => {
                    pi = sp + 1;
                    ti = st + 1;
                    star = Some((sp, st + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}
