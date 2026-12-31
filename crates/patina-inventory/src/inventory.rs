// SPDX-License-Identifier: GPL-3.0-or-later
//! The inventory: every host Patina knows, whatever its source.

use crate::host::{glob_match, valid_label, Host, HostError, Source, MAX_LABELS};
use crate::ssh_config::{self, SshConfig};
use patina_ids::HostKey;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Most hosts `find` returns.
pub const MAX_FIND: usize = 100;
/// Longest query and most words read by `find`.
const MAX_QUERY: usize = 256;
const MAX_WORDS: usize = 8;
/// Most patterns in one `matching` call and longest pattern list (bytes).
const MAX_PATTERNS: usize = 16;
/// Most hosts that carry manual tags or groups.
const MAX_OVERLAY: usize = 100_000;

/// Tags and groups the user added by hand to a host of another source. They survive a re-import
/// because they are kept by name, not in the imported entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Labels {
    pub tags: BTreeSet<String>,
    pub groups: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    hosts: Vec<Host>,
    keys: HashSet<String>,
    overlay: BTreeMap<String, Labels>,
}

impl Inventory {
    pub fn new() -> Self {
        Self::default()
    }

    /// The text of an ssh configuration (`file` only labels the entries); the plain list the
    /// architecture page names. [`parse_ssh_config`](Self::parse_ssh_config) also gives the
    /// pattern blocks and the `Include` requests.
    pub fn from_ssh_config(text: &str, file: &str) -> (Vec<Host>, Vec<ssh_config::ParseIssue>) {
        let c = ssh_config::parse(text, file);
        (c.hosts, c.issues)
    }

    pub fn parse_ssh_config(text: &str, file: &str) -> SshConfig {
        ssh_config::parse(text, file)
    }

    pub fn len(&self) -> usize {
        self.hosts.len()
    }
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &Host> {
        self.hosts.iter()
    }
    pub fn get(&self, key: &HostKey) -> Option<&Host> {
        self.hosts.iter().find(|h| &h.key == key)
    }
    pub fn by_name(&self, name: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.name == name)
    }

    /// Adds a host after `Host::validate`; the key must be new.
    pub fn add(&mut self, mut host: Host) -> Result<(), HostError> {
        host.validate()?;
        if self.keys.contains(&host.key.0) {
            return Err(HostError::Duplicate);
        }
        self.apply_overlay(&mut host);
        self.keys.insert(host.key.0.clone());
        self.hosts.push(host);
        Ok(())
    }

    pub fn remove(&mut self, key: &HostKey) -> Option<Host> {
        let i = self.hosts.iter().position(|h| &h.key == key)?;
        let host = self.hosts.remove(i);
        self.keys.remove(&host.key.0);
        // Another host of the same name (a manual one next to an imported one) keeps the labels.
        if !self.hosts.iter().any(|h| h.name == host.name) {
            self.overlay.remove(&host.name);
        }
        Some(host)
    }

    /// Replaces every host of the same origin as `source` with `hosts`, one re-import.
    /// Tags and groups added by hand to a host with the same name stay. Hosts that fail
    /// `Host::validate`, repeat a key of the new list or take a key of another source are left
    /// out; their keys are returned.
    pub fn replace_source(&mut self, source: &Source, hosts: Vec<Host>) -> Vec<HostKey> {
        self.hosts.retain(|h| !h.source.same_origin(source));
        self.keys = self.hosts.iter().map(|h| h.key.0.clone()).collect();
        let mut skipped = Vec::new();
        for mut host in hosts {
            if !host.source.same_origin(source)
                || host.validate().is_err()
                || self.keys.contains(&host.key.0)
            {
                skipped.push(host.key);
                continue;
            }
            self.apply_overlay(&mut host);
            self.keys.insert(host.key.0.clone());
            self.hosts.push(host);
        }
        skipped
    }

    fn apply_overlay(&self, host: &mut Host) {
        if let Some(l) = self.overlay.get(&host.name) {
            host.tags.extend(l.tags.iter().cloned());
            host.groups.extend(l.groups.iter().cloned());
        }
    }

    /// The manual tags and groups by host name (for saving).
    pub fn overlay(&self) -> &BTreeMap<String, Labels> {
        &self.overlay
    }

    /// Restores saved manual labels (invalid ones are dropped). Hosts present now get them.
    pub fn set_overlay(&mut self, overlay: BTreeMap<String, Labels>) {
        self.overlay.clear();
        for (name, l) in overlay.into_iter().take(MAX_OVERLAY) {
            for t in &l.tags {
                self.label(&name, t, true, true);
            }
            for g in &l.groups {
                self.label(&name, g, false, true);
            }
        }
    }

    /// Adds a tag by hand (lower-cased). `false` when the host is unknown, the tag invalid or the host has too many.
    pub fn tag(&mut self, key: &HostKey, tag: &str) -> bool {
        self.host_name(key)
            .is_some_and(|n| self.label(&n, tag, true, true))
    }
    pub fn group(&mut self, key: &HostKey, group: &str) -> bool {
        self.host_name(key)
            .is_some_and(|n| self.label(&n, group, false, true))
    }
    /// Takes a tag away. A tag that the import itself sets (a `# patina:` comment) comes back at
    /// the next import: the comment is the source of truth.
    pub fn untag(&mut self, key: &HostKey, tag: &str) -> bool {
        self.host_name(key)
            .is_some_and(|n| self.label(&n, tag, true, false))
    }
    pub fn ungroup(&mut self, key: &HostKey, group: &str) -> bool {
        self.host_name(key)
            .is_some_and(|n| self.label(&n, group, false, false))
    }

    fn host_name(&self, key: &HostKey) -> Option<String> {
        self.get(key).map(|h| h.name.clone())
    }

    fn label(&mut self, name: &str, value: &str, is_tag: bool, add: bool) -> bool {
        let value = if is_tag {
            value.to_lowercase()
        } else {
            value.to_owned()
        };
        if !valid_label(&value) {
            return false;
        }
        if add && !self.overlay.contains_key(name) && self.overlay.len() >= MAX_OVERLAY {
            return false;
        }
        // Checked before the entry exists: a refused label must not leave an empty one behind.
        let most = self
            .hosts
            .iter()
            .filter(|h| h.name == name)
            .map(|h| if is_tag { h.tags.len() } else { h.groups.len() })
            .max();
        if add && most.is_some_and(|n| n >= MAX_LABELS) {
            return false;
        }
        let entry = self.overlay.entry(name.to_owned()).or_default();
        let own = if is_tag {
            &mut entry.tags
        } else {
            &mut entry.groups
        };
        if add {
            own.insert(value.clone());
        } else {
            own.remove(&value);
        }
        if entry.tags.is_empty() && entry.groups.is_empty() {
            self.overlay.remove(name);
        }
        for h in self.hosts.iter_mut().filter(|h| h.name == name) {
            let set = if is_tag { &mut h.tags } else { &mut h.groups };
            if add {
                set.insert(value.clone());
            } else {
                set.remove(&value);
            }
        }
        true
    }

    /// Every tag or group in use, sorted.
    pub fn tags(&self) -> BTreeSet<&str> {
        self.hosts
            .iter()
            .flat_map(|h| h.tags.iter().map(String::as_str))
            .collect()
    }
    pub fn groups(&self) -> BTreeSet<&str> {
        self.hosts
            .iter()
            .flat_map(|h| h.groups.iter().map(String::as_str))
            .collect()
    }

    pub fn by_tag(&self, t: &str) -> Vec<&Host> {
        let t = t.to_lowercase();
        self.hosts.iter().filter(|h| h.tags.contains(&t)).collect()
    }

    /// Case-insensitive.
    pub fn by_group(&self, g: &str) -> Vec<&Host> {
        let g = g.to_lowercase();
        self.hosts
            .iter()
            .filter(|h| h.groups.iter().any(|x| x.to_lowercase() == g))
            .collect()
    }

    /// Quick connect: hosts whose name, host name, tags or groups match every word of `query`,
    /// best first. Per word, in this order of quality: equal, start, start of a part (after
    /// `.`, `-`, `_`), inside, letters in order. A name counts most, then the host name, tags,
    /// groups. Ties: shorter name, then the order of the inventory. At most [`MAX_FIND`].
    pub fn find(&self, query: &str) -> Vec<&Host> {
        let q: String = query
            .chars()
            .take(MAX_QUERY)
            .collect::<String>()
            .to_lowercase();
        let words: Vec<&str> = q.split_whitespace().take(MAX_WORDS).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut scored: Vec<(u32, usize, usize)> = Vec::new();
        for (i, h) in self.hosts.iter().enumerate() {
            let name = h.name.to_lowercase();
            let hostname = h.hostname.to_lowercase();
            let mut total = 0;
            for w in &words {
                let best = [
                    grade(&name, w) * 10,
                    grade(&hostname, w) * 6,
                    h.tags.iter().map(|t| grade(t, w)).max().unwrap_or(0) * 5,
                    h.groups
                        .iter()
                        .map(|g| grade(&g.to_lowercase(), w))
                        .max()
                        .unwrap_or(0)
                        * 4,
                ]
                .into_iter()
                .max()
                .unwrap_or(0);
                if best == 0 {
                    total = 0;
                    break;
                }
                total += best;
            }
            if total > 0 {
                scored.push((total, h.name.len(), i));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        scored
            .into_iter()
            .take(MAX_FIND)
            .map(|(_, _, i)| &self.hosts[i])
            .collect()
    }

    /// Hosts whose name or host name matches a glob (`*` any run, `?` one character, whole
    /// text, case-insensitive). Several patterns separated by spaces or commas: a host
    /// matches when one pattern does and no `!negated` one does. At most 16 patterns.
    pub fn matching(&self, pattern: &str) -> Vec<&Host> {
        let list: Vec<&str> = pattern
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .take(MAX_PATTERNS)
            .collect();
        let (neg, pos): (Vec<&str>, Vec<&str>) = list.into_iter().partition(|p| p.starts_with('!'));
        if pos.is_empty() {
            return Vec::new();
        }
        let hit = |h: &Host, p: &str| glob_match(p, &h.name) || glob_match(p, &h.hostname);
        self.hosts
            .iter()
            .filter(|h| pos.iter().any(|p| hit(h, p)) && !neg.iter().any(|p| hit(h, &p[1..])))
            .collect()
    }

    /// Hosts by key, in the order of `keys` (unknown keys are skipped); for a broadcast list.
    pub fn select(&self, keys: &[HostKey]) -> Vec<&Host> {
        let index: HashMap<&str, &Host> =
            self.hosts.iter().map(|h| (h.key.0.as_str(), h)).collect();
        keys.iter()
            .filter_map(|k| index.get(k.0.as_str()).copied())
            .collect()
    }
}

/// How well `word` matches `text` (both lower case): 100 equal, 80 start, 60 start of a part,
/// 40 inside, 10 letters in order (words of 2 or more characters), 0 no.
fn grade(text: &str, word: &str) -> u32 {
    if text == word {
        return 100;
    }
    if text.starts_with(word) {
        return 80;
    }
    let mut inside = false;
    let mut prev_alnum = false;
    for (i, c) in text.char_indices() {
        let alnum = c.is_alphanumeric();
        let here = text[i..].starts_with(word);
        if here && !prev_alnum {
            return 60;
        }
        inside |= here;
        prev_alnum = alnum;
    }
    if inside {
        return 40;
    }
    if word.chars().count() >= 2 && text.len() <= 512 {
        let mut rest = text.chars();
        if word.chars().all(|w| rest.any(|c| c == w)) {
            return 10;
        }
    }
    0
}
