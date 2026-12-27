// SPDX-License-Identifier: GPL-3.0-or-later
//! Trusted plugin sources: repositories and signing keys the user marked trusted in Settings →
//! Plugins (for example a company repository). A plugin from a trusted repository or signed with
//! a trusted key installs and updates without the rights review: it gets the rights, servers and
//! channels its manifest asks for (as far as the system policy allows them), except those the
//! user revoked for the installed version. The rights stay on the plugin's tile and page, and
//! every such install is a line per right in the action log.
//!
//! What trust does not change: the repository's index is still verified with its pinned key and
//! every file against its entry (size, SHA-256, signing key); a signature still has to verify.
//! A danger (a changed signing key, an unsigned file where a signed one was) always opens the
//! review, as do plugins of an export file (their grants come from the other device).
//!
//! The marks are kept in `plugin-repos.toml` (`[[trusted_repo]]` with address and pinned key,
//! `[[trusted_key]]` with a key line); the system policy may forbid or limit them
//! (`[plugins] trusted_sources`, `trusted_repos`, `trusted_keys`). Plain Rust without I/O.

use std::collections::BTreeSet;

use super::install::{Installed, Origin};
use super::manifest::Manifest;
use super::net::HostEntry;
use super::repo::{self, RepoView};
use super::trust::Trust;
use super::Right;
use crate::config::{quote, Value};
use crate::policy::Policy;

/// The most trusted repositories and keys that are kept (only against a runaway file).
pub const MAX_TRUSTED_REPOS: usize = 32;
pub const MAX_TRUSTED_KEYS: usize = 64;
/// The longest label of a trusted key (the plugin or author it was trusted from).
pub const MAX_LABEL: usize = 60;

/// A trusted repository: its address and the key pinned for it when it was trusted (a repository
/// added again with another key is not trusted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedRepo {
    pub url: String,
    pub key: String,
    /// Unix seconds.
    pub added: u64,
}

/// A trusted signing key (the key line of a plugin's `minisign.pub`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedKey {
    pub key: String,
    /// Who it belongs to, as the user saw it (the author of the plugin it was trusted from).
    pub label: String,
    /// Unix seconds.
    pub added: u64,
}

/// The trusted sources the user marked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustList {
    pub repos: Vec<TrustedRepo>,
    pub keys: Vec<TrustedKey>,
}

impl TrustList {
    pub fn has_repo(&self, url: &str, key: &str) -> bool {
        self.repos
            .iter()
            .any(|repo| repo.url == url && repo.key == key)
    }

    pub fn has_key(&self, key: &str) -> bool {
        self.keys.iter().any(|known| known.key == key)
    }

    /// Marks the repository at `url` with the pinned `key` trusted or not; false if nothing
    /// changed (also when the list is full).
    pub fn set_repo(&mut self, url: &str, key: &str, on: bool, now: u64) -> bool {
        let had = self.has_repo(url, key);
        if on && !had && self.repos.len() < MAX_TRUSTED_REPOS && repo::key_ok(key) {
            self.repos.push(TrustedRepo {
                url: url.to_owned(),
                key: key.to_owned(),
                added: now,
            });
            return true;
        }
        if !on && had {
            self.repos.retain(|repo| repo.url != url || repo.key != key);
            return true;
        }
        false
    }

    /// Marks the signing key line `key` trusted (with `label`) or not; false if nothing changed.
    pub fn set_key(&mut self, key: &str, label: &str, on: bool, now: u64) -> bool {
        let had = self.has_key(key);
        if on && !had && self.keys.len() < MAX_TRUSTED_KEYS && repo::key_ok(key) {
            self.keys.push(TrustedKey {
                key: key.to_owned(),
                label: label_of(label),
                added: now,
            });
            return true;
        }
        if !on && had {
            self.keys.retain(|known| known.key != key);
            return true;
        }
        false
    }

    /// The `[[trusted_repo]]` and `[[trusted_key]]` tables of `plugin-repos.toml`.
    pub fn serialize(&self, out: &mut String) {
        for repo in &self.repos {
            out.push_str(&format!(
                "\n[[trusted_repo]]\nurl = {}\nkey = {}\nadded = {}\n",
                quote(&repo.url),
                quote(&repo.key),
                repo.added.min(i64::MAX as u64)
            ));
        }
        for key in &self.keys {
            out.push_str(&format!(
                "\n[[trusted_key]]\nkey = {}\nlabel = {}\nadded = {}\n",
                quote(&key.key),
                quote(&key.label),
                key.added.min(i64::MAX as u64)
            ));
        }
    }
}

/// A label as it is kept: one line, nothing hidden, at most [`MAX_LABEL`] characters.
fn label_of(text: &str) -> String {
    crate::cleantext::one_line_max(text, MAX_LABEL)
}

/// Which table of `plugin-repos.toml` a [`Draft`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Repo,
    Key,
}

/// The keys of one `[[trusted_repo]]` or `[[trusted_key]]` while it is read.
#[derive(Debug)]
pub struct Draft {
    table: Table,
    url: Option<String>,
    key: Option<String>,
    label: String,
    added: u64,
}

impl Draft {
    pub fn new(table: Table) -> Self {
        Self {
            table,
            url: None,
            key: None,
            label: String::new(),
            added: 0,
        }
    }

    pub fn pair(&mut self, name: &str, value: Value) {
        match (name, value) {
            ("url", Value::Str(text)) => self.url = Some(text),
            ("key", Value::Str(text)) => self.key = Some(text),
            ("label", Value::Str(text)) => self.label = text,
            ("added", Value::Int(secs)) => self.added = u64::try_from(secs).unwrap_or(0),
            _ => {}
        }
    }

    /// Adds the entry to `list` if it is complete and valid (broken ones are skipped).
    pub fn finish(self, list: &mut TrustList) {
        let Some(key) = self.key.filter(|key| repo::key_ok(key)) else {
            return;
        };
        match self.table {
            Table::Repo => {
                let Some(url) = self.url.and_then(|url| repo::RepoUrl::parse(&url).ok()) else {
                    return;
                };
                list.set_repo(url.as_str(), &key, true, self.added);
            }
            Table::Key => {
                list.set_key(&key, &self.label, true, self.added);
            }
        }
    }
}

/// The trusted source a plugin came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// A trusted repository (its id and name).
    Repo { id: String, name: String },
    /// A trusted signing key (its key line).
    Key { key: String },
}

impl Via {
    /// How the action log writes it: `repo.<id>` or `key.<key line>`.
    pub fn log_id(&self) -> String {
        match self {
            Via::Repo { id, .. } => format!("repo.{id}"),
            Via::Key { key } => format!("key.{key}"),
        }
    }

    /// For the user: the repository's name or the end of the key.
    pub fn shown(&self) -> String {
        match self {
            Via::Repo { name, .. } => name.clone(),
            Via::Key { key } => repo::short_key(key),
        }
    }
}

/// Whether the repository at `url` with the pinned `key` is trusted now (marked and allowed).
pub fn repo_trusted(list: &TrustList, policy: &Policy, url: &str, key: &str) -> bool {
    policy.repo_trust_allowed(url) && list.has_repo(url, key)
}

/// Whether the signing key line `key` is trusted now (marked and allowed).
pub fn key_trusted(list: &TrustList, policy: &Policy, key: &str) -> bool {
    policy.key_trust_allowed(key) && list.has_key(key)
}

/// The trusted source of a reviewed plugin from `origin` with the signature `trust`, if it may
/// skip the review: from a trusted repository the policy allows, or signed with a trusted key.
/// Never for a danger (a changed key, an unsigned file where a signed one was) or an unsigned
/// file.
pub fn via(
    list: &TrustList,
    policy: &Policy,
    views: &[RepoView],
    origin: &Origin,
    trust: &Trust,
) -> Option<Via> {
    if !policy.trust_allowed() || trust.is_danger() {
        return None;
    }
    if let Origin::Repo { id } = origin {
        let view = views
            .iter()
            .find(|view| view.def.id == *id && view.blocked.is_none());
        if let Some(view) = view {
            if repo_trusted(list, policy, view.def.url.as_str(), &view.def.key) {
                return Some(Via::Repo {
                    id: id.clone(),
                    name: view.def.name.clone(),
                });
            }
        }
    }
    let key = trust.key()?;
    key_trusted(list, policy, key).then(|| Via::Key {
        key: key.to_owned(),
    })
}

/// What a plugin from a trusted source gets: the rights, servers (`HostEntry::id`) and channels
/// its manifest asks for that the policy allows, without those the user revoked for the installed
/// version (asked for by it, not granted). `Network` and `ChannelRead` follow the servers and
/// channels when the grants are saved (`Grants::limit_to`).
pub fn grants(
    manifest: &Manifest,
    installed: Option<&Installed>,
    policy: &Policy,
) -> (BTreeSet<Right>, BTreeSet<String>, BTreeSet<String>) {
    let revoked_right = |right: &Right| {
        installed.is_some_and(|old| {
            old.manifest.rights.contains(right) && !old.grants.rights.contains(right)
        })
    };
    let rights = manifest
        .rights
        .iter()
        .copied()
        .filter(|right| !matches!(right, Right::Network | Right::ChannelRead))
        .filter(|right| policy.right_allowed(*right) && !revoked_right(right))
        .collect();
    let hosts = if policy.right_allowed(Right::Network) && !revoked_right(&Right::Network) {
        manifest
            .network
            .iter()
            .filter(|host| policy.host_allowed(host))
            .map(HostEntry::id)
            .filter(|id| {
                installed.is_none_or(|old| {
                    !old.manifest.network.iter().any(|host| host.id() == *id)
                        || old.grants.hosts.contains(id)
                })
            })
            .collect()
    } else {
        BTreeSet::new()
    };
    let reads = if policy.right_allowed(Right::ChannelRead) && !revoked_right(&Right::ChannelRead) {
        manifest
            .reads
            .iter()
            .filter(|id| {
                installed.is_none_or(|old| {
                    !old.manifest.reads.contains(*id) || old.grants.reads.contains(*id)
                })
            })
            .cloned()
            .collect()
    } else {
        BTreeSet::new()
    };
    (rights, hosts, reads)
}

/// The rights a trusted install ends up with, for the log: `rights` plus `Network` and
/// `ChannelRead` when servers or channels are approved.
pub fn logged_rights(
    rights: &BTreeSet<Right>,
    hosts: &BTreeSet<String>,
    reads: &BTreeSet<String>,
) -> BTreeSet<Right> {
    let mut all = rights.clone();
    if !hosts.is_empty() {
        all.insert(Right::Network);
    }
    if !reads.is_empty() {
        all.insert(Right::ChannelRead);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::fixtures::{KEY_A, KEY_B};
    use crate::plugin::install::Grants;
    use crate::plugin::repo::{RepoDef, RepoOrigin, RepoUrl};
    use crate::policy::TrustPolicy;

    const TEAM: &str = "https://plugins.example.com/team/";

    fn view(id: &str, key: &str, blocked: bool) -> RepoView {
        RepoView {
            def: RepoDef {
                id: id.into(),
                name: "Team".into(),
                url: RepoUrl::parse(TEAM).unwrap(),
                key: key.into(),
                origin: RepoOrigin::User,
                enabled: true,
                added: 0,
            },
            blocked: blocked.then(|| "no".to_owned()),
        }
    }

    #[test]
    fn marks_are_set_cleared_and_kept_within_bounds() {
        let mut list = TrustList::default();
        assert!(list.set_repo(TEAM, KEY_A, true, 5));
        assert!(!list.set_repo(TEAM, KEY_A, true, 6), "already trusted");
        assert!(list.has_repo(TEAM, KEY_A) && !list.has_repo(TEAM, KEY_B));
        assert!(!list.set_repo(TEAM, "nope", true, 6), "not a key line");
        assert!(list.set_key(KEY_B, "Example\nGmbH\u{202e}", true, 7));
        assert_eq!(list.keys[0].label, "Example GmbH");
        assert!(list.set_repo(TEAM, KEY_A, false, 8));
        assert!(!list.set_repo(TEAM, KEY_A, false, 8));
        assert!(list.set_key(KEY_B, "", false, 9) && list.keys.is_empty());
        for n in 0..MAX_TRUSTED_REPOS + 2 {
            list.set_repo(&format!("https://r{n}.test/"), KEY_A, true, 0);
        }
        assert_eq!(list.repos.len(), MAX_TRUSTED_REPOS);
    }

    #[test]
    fn only_trusted_allowed_sources_without_danger_skip_the_review() {
        let open = Policy::unrestricted();
        let mut list = TrustList::default();
        let views = [view("team", KEY_A, false)];
        let repo = Origin::Repo { id: "team".into() };
        let known = Trust::Known { key: KEY_B.into() };
        assert_eq!(
            via(&list, &open, &views, &repo, &known),
            None,
            "nothing marked"
        );
        list.set_repo(TEAM, KEY_A, true, 0);
        let team = Some(Via::Repo {
            id: "team".into(),
            name: "Team".into(),
        });
        assert_eq!(via(&list, &open, &views, &repo, &known), team);
        // A plugin file is not from the repository; a blocked repository is not trusted.
        assert_eq!(via(&list, &open, &views, &Origin::File, &known), None);
        let blocked = [view("team", KEY_A, true)];
        assert_eq!(via(&list, &open, &blocked, &repo, &known), None);
        // The repository added again with another key is not the trusted one.
        let rekeyed = [view("team", KEY_B, false)];
        assert_eq!(via(&list, &open, &rekeyed, &repo, &known), None);
        // A danger always opens the review.
        for danger in [
            Trust::Changed {
                old: KEY_A.into(),
                new: KEY_B.into(),
            },
            Trust::Unsigned { was_signed: true },
        ] {
            assert_eq!(via(&list, &open, &views, &repo, &danger), None);
        }
        // A trusted key: from any source, signed with it.
        list.set_key(KEY_B, "Example GmbH", true, 0);
        let by_key = Some(Via::Key { key: KEY_B.into() });
        assert_eq!(via(&list, &open, &views, &Origin::File, &known), by_key);
        let new_key = Trust::NewKey { key: KEY_B.into() };
        assert_eq!(via(&list, &open, &views, &Origin::File, &new_key), by_key);
        let unsigned = Trust::Unsigned { was_signed: false };
        assert_eq!(via(&list, &open, &views, &Origin::File, &unsigned), None);
        assert_eq!(
            Via::Key { key: KEY_B.into() }.log_id(),
            format!("key.{KEY_B}")
        );
        // The policy forbids trust, or limits it to other sources.
        let off = Policy {
            trust: TrustPolicy {
                sources: false,
                ..TrustPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        assert_eq!(via(&list, &off, &views, &repo, &known), None);
        let limited = Policy {
            trust: TrustPolicy {
                repos: Some(vec!["https://other.example/".into()]),
                keys: Some(vec![KEY_A.into()]),
                ..TrustPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        assert_eq!(via(&list, &limited, &views, &repo, &known), None);
    }

    #[test]
    fn a_trusted_install_gets_what_it_asks_for_but_not_what_the_user_revoked() {
        let manifest = |rights: &[&str]| {
            let rights: Vec<String> = rights.iter().map(|id| format!("\"{id}\"")).collect();
            let text = format!(
                "api = 2\nname = \"alarm-feed\"\nversion = \"0.2.0\"\ntitle = \"Alarm feed\"\nauthor = \"Team\"\ndescription = \"Fetches alarms.\"\nrights = [{}]\nstatus_interval = 60\n\n[network]\nhosts = [\"a.example\", \"b.example\"]\n",
                rights.join(", ")
            );
            crate::plugin::manifest::parse(&text).unwrap()
        };
        let new = manifest(&["status", "rule.events", "network"]);
        let open = Policy::unrestricted();
        let (rights, hosts, reads) = grants(&new, None, &open);
        assert_eq!(rights, [Right::Status, Right::RuleEvents].into());
        assert_eq!(
            hosts,
            ["a.example".to_owned(), "b.example".to_owned()].into()
        );
        assert!(reads.is_empty());
        assert_eq!(
            logged_rights(&rights, &hosts, &reads),
            [Right::Status, Right::RuleEvents, Right::Network].into()
        );
        // The installed version asked for status and a.example; the user revoked both.
        let old = Installed {
            dir: "/x".into(),
            manifest: manifest(&["status", "network"]),
            grants: Grants {
                enabled: true,
                rights: [Right::Network].into(),
                hosts: ["b.example".to_owned()].into(),
                reads: BTreeSet::new(),
                installed: 0,
            },
            key: None,
            origin: Origin::File,
        };
        let (rights, hosts, _) = grants(&new, Some(&old), &open);
        assert_eq!(rights, [Right::RuleEvents].into(), "status stays revoked");
        assert_eq!(hosts, ["b.example".to_owned()].into());
        // The policy denies a right: never granted.
        let denied = Policy {
            denied_rights: [Right::RuleEvents, Right::Network].into(),
            ..Policy::unrestricted()
        };
        let (rights, hosts, _) = grants(&new, None, &denied);
        assert_eq!(rights, [Right::Status].into());
        assert!(hosts.is_empty());
    }
}
