// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin repositories the user (or the system policy) chose, and the trusted sources.
//!
//! `plugin-repos.toml` holds the repositories the user added (an address and the **fingerprint**
//! of the repository key, pinned when it was added), the repositories the user switched the daily
//! look on for (none until then) and the
//! trusted sources: repositories and signing keys whose plugins install and update without the
//! rights review (the rights the manifest asks for are granted, as far as the system policy
//! allows them, except those the user took back for the installed version). What trust does not
//! change: the list is still verified with its pinned key and every file against its entry; an
//! unsigned file or a changed signing key always opens the review.
//!
//! There is no repository built in: the user adds one, or the system policy sets it
//! (`[[plugin_repo]]`). Plain Rust without I/O (compiled in the fuzz crate too).

use std::collections::BTreeSet;

use super::install::{Consent, Review};
use super::net::{self, HostEntry};
use super::repo::{one_line, valid_rel_path, RepoError, MAX_REPO_NAME};
use super::sign;
use super::valid_name;
use crate::config::{parse_line, quote, Line, Value};
use crate::policy::{Policy, MAX_POLICY_REPOS};

pub const MAX_USER_REPOS: usize = 16;
/// The most repositories whose last accepted list is remembered (user and policy repositories).
pub const MAX_SEEN: usize = 64;
pub const MAX_URL: usize = 200;
/// The reserved start of the ids of repositories set by the system policy.
pub const POLICY_PREFIX: &str = "policy-";
/// The most trusted repositories and keys that are kept (only against a runaway file).
pub const MAX_TRUSTED_REPOS: usize = 32;
pub const MAX_TRUSTED_KEYS: usize = 64;
/// The longest label of a trusted key (the plugin or author it was trusted from).
pub const MAX_LABEL: usize = 60;

/// A pinned key: the fingerprint of an API 7 signing key (64 hex digits).
pub fn key_ok(key: &str) -> bool {
    sign::fingerprint_ok(key)
}

/// The end of a fingerprint for compact places: `…` and its first 12 characters.
pub fn short_key(key: &str) -> String {
    let start: String = key.chars().take(12).collect();
    format!("{start}…")
}

/// The address of a repository: `https://` + a DNS name (optional port; no IP addresses, no user
/// information) + a path of `[A-Za-z0-9._~/-]` without `.`/`..` segments, query or fragment;
/// always ending with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoUrl {
    url: String,
    host: HostEntry,
}

impl RepoUrl {
    pub fn parse(text: &str) -> Result<RepoUrl, RepoError> {
        let Some(rest) = text.strip_prefix("https://") else {
            let lower = text.to_ascii_lowercase();
            return Err(if lower.starts_with("http://") {
                RepoError::HttpsOnly
            } else {
                RepoError::BadUrl
            });
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => rest.split_at(at),
            None => (rest, ""),
        };
        let host =
            net::parse_host_entry(&authority.to_ascii_lowercase()).ok_or(RepoError::BadUrl)?;
        let segments = path.split('/').count();
        let path_ok = path.split('/').skip(1).enumerate().all(|(at, segment)| {
            // Only the last segment may be empty (the trailing slash).
            if segment.is_empty() {
                return at + 2 == segments;
            }
            segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
        });
        if !path_ok {
            return Err(RepoError::BadUrl);
        }
        let mut url = format!("https://{}{path}", host.id());
        if !url.ends_with('/') {
            url.push('/');
        }
        if url.len() > MAX_URL {
            return Err(RepoError::BadUrl);
        }
        Ok(RepoUrl { url, host })
    }

    pub fn as_str(&self) -> &str {
        &self.url
    }

    /// The server (for the rights check and the log).
    pub fn host(&self) -> HostEntry {
        self.host.clone()
    }

    /// The address of a file of the repository (`rel`: see [`valid_rel_path`]); never another
    /// server or a folder above the repository.
    pub fn join(&self, rel: &str) -> Option<String> {
        valid_rel_path(rel).then(|| format!("{}{rel}", self.url))
    }
}

impl RepoUrl {
    /// The path of a file of the repository on its server (starting with `/`), as the request
    /// needs it; `None` for a `rel` that [`valid_rel_path`] refuses.
    pub fn path_for(&self, rel: &str) -> Option<String> {
        let full = self.join(rel)?;
        full.strip_prefix(&format!("https://{}", self.host.id()))
            .map(str::to_owned)
    }
}

/// Where a repository comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoOrigin {
    /// Set by the system policy.
    Policy,
    /// Added by the user.
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoDef {
    /// `valid_name`; `policy-…` is reserved.
    pub id: String,
    pub name: String,
    pub url: RepoUrl,
    /// The pinned fingerprint.
    pub key: String,
    pub origin: RepoOrigin,
    pub enabled: bool,
    /// Unix seconds.
    pub added: u64,
}

/// A trusted repository: its address and the key pinned for it when it was trusted (a repository
/// added again with another key is not trusted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrustedRepo {
    pub url: String,
    pub key: String,
    /// Unix seconds.
    pub added: u64,
}

/// A trusted signing key (a fingerprint).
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
        if on && !had && self.repos.len() < MAX_TRUSTED_REPOS && key_ok(key) {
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

    /// Marks the signing key `key` trusted (with `label`) or not; false if nothing changed.
    pub fn set_key(&mut self, key: &str, label: &str, on: bool, now: u64) -> bool {
        let had = self.has_key(key);
        if on && !had && self.keys.len() < MAX_TRUSTED_KEYS && key_ok(key) {
            self.keys.push(TrustedKey {
                key: key.to_owned(),
                label: crate::cleantext::one_line_max(label, MAX_LABEL),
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

    fn serialize(&self, out: &mut String) {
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

/// A repository whose list is looked at once a day (the user switched that on for it): its
/// address and the key pinned then, and when it was looked at last (Unix seconds, 0: never).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyRepo {
    pub url: String,
    pub key: String,
    pub checked: u64,
}

/// The shortest time between two daily looks at one repository.
pub const DAILY_EVERY: u64 = 24 * 60 * 60;

/// The newest list accepted from a repository: a later list must not be older.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenList {
    pub url: String,
    /// The key pinned when it was accepted (another key starts again).
    pub key: String,
    /// `generated` of the list, Unix seconds.
    pub generated: u64,
}

/// `plugin-repos.toml`: the user's repositories, the newest list accepted from every repository
/// and trusted sources (the policy's repositories are never stored as repositories here).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepoFile {
    /// The repositories looked at once a day. Nothing is, until the user switches it on for a
    /// repository; an address with another key is not (the key is pinned like for the trust).
    pub daily: Vec<DailyRepo>,
    /// User repositories only.
    pub repos: Vec<RepoDef>,
    pub seen: Vec<SeenList>,
    pub trusted: TrustList,
}

impl RepoFile {
    /// Whether the repository at `url` with the pinned `key` is looked at daily.
    pub fn daily_on(&self, url: &str, key: &str) -> bool {
        self.daily.iter().any(|d| d.url == url && d.key == key)
    }

    /// When the repository was looked at last (Unix seconds), if it is checked daily.
    pub fn checked(&self, url: &str, key: &str) -> Option<u64> {
        self.daily
            .iter()
            .find(|d| d.url == url && d.key == key)
            .map(|d| d.checked)
    }

    /// Switches the daily look at a repository on or off; false if nothing changed (also when
    /// the list is full or the key is no fingerprint).
    pub fn set_daily(&mut self, url: &str, key: &str, on: bool) -> bool {
        let had = self.daily_on(url, key);
        if on && !had && self.daily.len() < MAX_USER_REPOS + MAX_POLICY_REPOS && key_ok(key) {
            self.daily.push(DailyRepo {
                url: url.to_owned(),
                key: key.to_owned(),
                checked: 0,
            });
            return true;
        }
        if !on && had {
            self.daily.retain(|d| d.url != url || d.key != key);
            return true;
        }
        false
    }

    /// Notes that the repository was looked at `now`; false if it is not checked daily.
    pub fn note_checked(&mut self, url: &str, key: &str, now: u64) -> bool {
        match self.daily.iter_mut().find(|d| d.url == url && d.key == key) {
            Some(d) => {
                d.checked = now.min(i64::MAX as u64);
                true
            }
            None => false,
        }
    }

    /// `generated` of the newest list accepted from the repository at `url` with the pinned
    /// `key`.
    pub fn last_generated(&self, url: &str, key: &str) -> Option<u64> {
        self.seen
            .iter()
            .find(|seen| seen.url == url && seen.key == key)
            .map(|seen| seen.generated)
    }

    /// Remembers an accepted list (never lowers what is remembered). False if it cannot be
    /// remembered (the table is full, or the number cannot be written as a TOML integer): the
    /// list is then not used.
    pub fn note_generated(&mut self, url: &str, key: &str, generated: u64) -> bool {
        if generated > i64::MAX as u64 || !key_ok(key) {
            return false;
        }
        if let Some(seen) = self
            .seen
            .iter_mut()
            .find(|seen| seen.url == url && seen.key == key)
        {
            seen.generated = seen.generated.max(generated);
            return true;
        }
        if self.seen.len() >= MAX_SEEN {
            return false;
        }
        self.seen.push(SeenList {
            url: url.to_owned(),
            key: key.to_owned(),
            generated,
        });
        true
    }
}

/// An id the user's repositories may have.
fn user_id_ok(id: &str) -> bool {
    valid_name(id) && !id.starts_with(POLICY_PREFIX)
}

/// The keys of one `[[repo]]`, `[[trusted_repo]]` or `[[trusted_key]]` while it is read.
#[derive(Default)]
struct Draft {
    id: Option<String>,
    name: Option<String>,
    url: Option<String>,
    key: Option<String>,
    label: String,
    enabled: Option<bool>,
    added: u64,
    generated: u64,
    checked: u64,
}

impl Draft {
    fn pair(&mut self, key: &str, value: Value) {
        match (key, value) {
            ("id", Value::Str(text)) => self.id = Some(text),
            ("name", Value::Str(text)) => self.name = Some(text),
            ("url", Value::Str(text)) => self.url = Some(text),
            ("key", Value::Str(text)) => self.key = Some(text),
            ("label", Value::Str(text)) => self.label = text,
            ("enabled", Value::Bool(on)) => self.enabled = Some(on),
            ("added", Value::Int(secs)) => self.added = u64::try_from(secs).unwrap_or(0),
            ("generated", Value::Int(secs)) => self.generated = u64::try_from(secs).unwrap_or(0),
            ("checked", Value::Int(secs)) => self.checked = u64::try_from(secs).unwrap_or(0),
            _ => {}
        }
    }

    /// The finished repository, if it is complete and valid and neither its id nor its address
    /// is taken.
    fn repo(self, file: &RepoFile) -> Option<RepoDef> {
        let id = self.id.filter(|id| user_id_ok(id))?;
        let name = self.name.filter(|name| one_line(name, MAX_REPO_NAME))?;
        let url = RepoUrl::parse(&self.url?).ok()?;
        let key = self.key.filter(|key| key_ok(key))?;
        let taken = file
            .repos
            .iter()
            .any(|repo| repo.id == id || repo.url == url);
        (!taken && file.repos.len() < MAX_USER_REPOS).then_some(RepoDef {
            id,
            name,
            url,
            key,
            origin: RepoOrigin::User,
            enabled: self.enabled.unwrap_or(true),
            added: self.added,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Table {
    Top,
    Repo,
    Seen,
    TrustedRepo,
    TrustedKey,
    Daily,
    Other,
}

/// Reads `plugin-repos.toml`. Lenient like `grants.toml`: unknown keys and broken entries are
/// skipped, the rest is used.
pub fn parse_repo_file(text: &str) -> RepoFile {
    fn finish(file: &mut RepoFile, table: Table, draft: Draft) {
        match table {
            Table::Repo => {
                if let Some(done) = draft.repo(file) {
                    file.repos.push(done);
                }
            }
            Table::Seen => {
                if let (Some(url), Some(key)) = (
                    draft.url.and_then(|url| RepoUrl::parse(&url).ok()),
                    draft.key,
                ) {
                    file.note_generated(url.as_str(), &key, draft.generated);
                }
            }
            Table::TrustedRepo => {
                if let (Some(url), Some(key)) = (
                    draft.url.and_then(|url| RepoUrl::parse(&url).ok()),
                    draft.key,
                ) {
                    file.trusted.set_repo(url.as_str(), &key, true, draft.added);
                }
            }
            Table::TrustedKey => {
                if let Some(key) = draft.key {
                    file.trusted.set_key(&key, &draft.label, true, draft.added);
                }
            }
            Table::Daily => {
                if let (Some(url), Some(key)) = (
                    draft.url.and_then(|url| RepoUrl::parse(&url).ok()),
                    draft.key,
                ) {
                    if file.set_daily(url.as_str(), &key, true) {
                        file.note_checked(url.as_str(), &key, draft.checked);
                    }
                }
            }
            Table::Top | Table::Other => {}
        }
    }
    let mut file = RepoFile::default();
    let mut table = Table::Top;
    let mut draft = Draft::default();
    for line in text.lines() {
        match parse_line(line) {
            Some(Line::Table(_)) => {
                finish(&mut file, table, std::mem::take(&mut draft));
                table = Table::Other;
            }
            Some(Line::TableArray(name)) => {
                finish(&mut file, table, std::mem::take(&mut draft));
                table = match name.as_str() {
                    "repo" => Table::Repo,
                    "seen" => Table::Seen,
                    "trusted_repo" => Table::TrustedRepo,
                    "trusted_key" => Table::TrustedKey,
                    "daily_repo" => Table::Daily,
                    _ => Table::Other,
                };
            }
            Some(Line::Pair(key, value)) => match table {
                // The old switch `check_daily` (for all repositories, never used) is ignored:
                // the daily look is chosen per repository.
                Table::Top | Table::Other => {}
                _ => draft.pair(&key, value),
            },
            _ => {}
        }
    }
    finish(&mut file, table, draft);
    file
}

pub fn serialize_repo_file(file: &RepoFile) -> String {
    let mut out = crate::formats::header_with_version(
        "# Plugin repositories (Patina, Settings → Plugins).\n",
        crate::formats::Kind::PluginRepos,
    );
    for repo in &file.repos {
        out += &format!(
            "\n[[repo]]\nid = {}\nname = {}\nurl = {}\nkey = {}\nenabled = {}\nadded = {}\n",
            quote(&repo.id),
            quote(&repo.name),
            quote(repo.url.as_str()),
            quote(&repo.key),
            repo.enabled,
            // Kept readable as a TOML integer.
            repo.added.min(i64::MAX as u64)
        );
    }
    for seen in &file.seen {
        out += &format!(
            "\n[[seen]]\nurl = {}\nkey = {}\ngenerated = {}\n",
            quote(&seen.url),
            quote(&seen.key),
            seen.generated.min(i64::MAX as u64)
        );
    }
    for daily in &file.daily {
        out += &format!(
            "\n[[daily_repo]]\nurl = {}\nkey = {}\nchecked = {}\n",
            quote(&daily.url),
            quote(&daily.key),
            daily.checked.min(i64::MAX as u64)
        );
    }
    file.trusted.serialize(&mut out);
    out
}

/// An id for a new repository named `name`: its letters and digits in lower case, `-` for the
/// rest, never `policy-…`, with `-2`, `-3`… if `taken`.
pub fn new_id(name: &str, taken: &[&str]) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
        if slug.len() >= 32 {
            break;
        }
    }
    let mut slug = slug.trim_end_matches('-').to_owned();
    if slug.is_empty() {
        slug = "repo".to_owned();
    }
    if !user_id_ok(&slug) || slug == "policy" {
        slug = format!("repo-{slug}");
        slug.truncate(32);
        slug = slug.trim_end_matches('-').to_owned();
    }
    if !taken.contains(&slug.as_str()) {
        return slug;
    }
    let mut n = 2u32;
    loop {
        let id = format!("{slug}-{n}");
        if !taken.contains(&id.as_str()) {
            return id;
        }
        n += 1;
    }
}

/// The id of a repository the system policy sets: `policy-` and a slug of its name, not in
/// `taken`.
fn policy_id(name: &str, taken: &[String]) -> String {
    let mut slug = new_id(name, &[]);
    slug.truncate(28);
    let base = format!("{POLICY_PREFIX}{}", slug.trim_end_matches('-'));
    let mut id = base.clone();
    let mut n = 2u32;
    while taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A repository as Patina uses it: its definition and, if the system policy does not allow
/// it, the reason (then nothing is fetched from it and nothing installed or updated).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoView {
    pub def: RepoDef,
    pub blocked: Option<String>,
}

/// Every repository there is: those of the policy and the user's (a user repository at the
/// address of a policy repository is left out). The ones the policy does not allow are marked.
pub fn effective_repos(file: &RepoFile, policy: &Policy) -> Vec<RepoView> {
    let view = |def: RepoDef| RepoView {
        blocked: policy
            .check_repo(def.origin, def.url.as_str(), &def.key)
            .err(),
        def,
    };
    let mut out = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    for repo in &policy.repos {
        let Ok(url) = RepoUrl::parse(&repo.url) else {
            continue;
        };
        let id = policy_id(&repo.name, &taken);
        taken.push(id.clone());
        out.push(view(RepoDef {
            id,
            name: repo.name.clone(),
            url,
            key: repo.key.clone(),
            origin: RepoOrigin::Policy,
            enabled: true,
            added: 0,
        }));
    }
    for repo in &file.repos {
        let hidden = policy.repos.iter().any(|own| own.url == repo.url.as_str());
        if !hidden {
            out.push(view(RepoDef {
                origin: RepoOrigin::User,
                ..repo.clone()
            }));
        }
    }
    out
}

/// Where a package came from. Only a package from a repository can skip the review; a file the
/// user chose or dropped always opens it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A repository (its id).
    Repo { id: String },
}

/// The trusted source a plugin came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// A trusted repository (its id and name).
    Repo { id: String, name: String },
    /// A trusted signing key (its fingerprint).
    Key { key: String },
}

impl Via {
    /// How the log writes it: `repo.<id>` or `key.<fingerprint>`.
    pub fn log_id(&self) -> String {
        match self {
            Via::Repo { id, .. } => format!("repo.{id}"),
            Via::Key { key } => format!("key.{key}"),
        }
    }

    /// For the user: the repository's name or the start of the key.
    pub fn shown(&self) -> String {
        match self {
            Via::Repo { name, .. } => name.clone(),
            Via::Key { key } => short_key(key),
        }
    }
}

/// Whether the repository at `url` with the pinned `key` is trusted now (marked and allowed).
pub fn repo_trusted(list: &TrustList, policy: &Policy, url: &str, key: &str) -> bool {
    policy.repo_trust_allowed(url) && list.has_repo(url, key)
}

/// Whether the signing key `key` is trusted now (marked and allowed).
pub fn key_trusted(list: &TrustList, policy: &Policy, key: &str) -> bool {
    policy.key_trust_allowed(key) && list.has_key(key)
}

/// The trusted source of a reviewed package from `origin`, if it may skip the review: from a
/// trusted repository the policy allows, or signed with a trusted key. Never for a danger (a
/// changed key, an unsigned file where a signed one was) or an unsigned file.
pub fn via(
    list: &TrustList,
    policy: &Policy,
    views: &[RepoView],
    origin: &Origin,
    review: &Review,
) -> Option<Via> {
    if !policy.trust_allowed() || review.danger() {
        return None;
    }
    let Origin::Repo { id } = origin;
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
    let key = review.trust.key()?;
    key_trusted(list, policy, key).then(|| Via::Key {
        key: key.to_owned(),
    })
}

/// Whether a package may be installed without the review although its source is trusted:
/// only when it asks for nothing new that is risky. `rights` and `targets` are what
/// [`trusted_grants`] chose; `risky(right)` says that a right is one the review marks (a
/// powerful one, or one that reads what panes show). A right the installed version had
/// already, and a server it was already allowed to contact, need no new answer; everything
/// else new opens the review, so an update never gains a risky right unseen.
pub fn quiet_trust(
    review: &Review,
    rights: &BTreeSet<String>,
    targets: &BTreeSet<String>,
    risky: impl Fn(&str) -> bool,
) -> bool {
    let known_right = |right: &String| {
        review
            .previous
            .as_ref()
            .is_some_and(|c| c.granted.contains(right))
    };
    let known_target = |target: &String| {
        review
            .previous
            .as_ref()
            .is_some_and(|c| c.targets.contains(target))
    };
    // An update that lists a Patina command the user never saw on the plugin's list is a new
    // question (`install::added_by`), whoever offers it.
    let known_commands = review.previous.as_ref().is_none_or(|c| {
        (review.package.manifest.patina_commands.iter()).all(|id| c.commands.contains(id))
    });
    rights
        .iter()
        .filter(|right| !known_right(right))
        .all(|right| !risky(right))
        && targets.iter().all(known_target)
        && known_commands
}

/// What a trusted source grants without a review: every right and target the manifest asks for
/// and the policy allows, except what the user took back for the installed version (asked at
/// that time, not granted). `allowed`: the policy's answer for a right (and a target for
/// `net.fetch`).
pub fn trusted_grants(
    review: &Review,
    previous: Option<&Consent>,
    allowed: impl Fn(&str, Option<&str>) -> bool,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let m = &review.package.manifest;
    let taken_back = |right: &str| {
        previous.is_some_and(|c| c.asked.contains(right) && !c.granted.contains(right))
    };
    let rights: BTreeSet<String> = m
        .rights
        .iter()
        .map(|r| r.id.clone())
        .filter(|r| !taken_back(r) && allowed(r, None))
        .collect();
    let targets: BTreeSet<String> = if rights.contains("net.fetch") {
        m.consent_targets()
            .into_iter()
            .filter(|t| {
                // The schema of a typed address has no host yet: the policy is asked when one is used.
                let host = t
                    .split_once('=')
                    .map(|(_, host)| host)
                    .filter(|h| !h.starts_with('~'));
                !previous.is_some_and(|c| c.asked_targets.contains(t) && !c.targets.contains(t))
                    && allowed("net.fetch", host)
            })
            .collect()
    } else {
        BTreeSet::new()
    };
    (rights, targets)
}
