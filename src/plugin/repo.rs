// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin repositories: static folders (for example on GitHub Pages) with a signed list of
//! plugins.
//!
//! ```text
//! <base>/minisign.pub              the repository key (a minisign public key file)
//! <base>/index.json                the list of plugins
//! <base>/index.json.minisig        its minisign signature, trusted comment "patina-repo index <generated>"
//! <base>/files/<name>-<version>.patina-plugin
//! ```
//!
//! The key is pinned when the user adds a repository; a list signed with another key is refused
//! (`KeyChanged`) until the user removes the repository and adds it again. The trusted comment
//! names the list's `generated` time, so an older list cannot be passed off as the current one
//! (`Rollback`). Every plugin file must match its entry (size, SHA-256, signing key, manifest)
//! before anything is written.
//!
//! Plain Rust without I/O (compiled in the fuzz crate too): the formats, their checks and the
//! comparisons. The network and the files on disk are in `repo_client.rs`.
use std::collections::BTreeSet;

use super::manifest::{self, Manifest};
use super::net::{self, HostEntry};
use super::settings::Kind;
use super::{archive, trust, valid_name, Right};
use crate::config::{parse_line, quote, Line, Value};
use crate::i18n::{fill, tr, Lang};
use crate::policy::Policy;

/// The version of `index.json` this Patina reads.
pub const FORMAT: u32 = 1;
pub const OFFICIAL_ID: &str = "official";
/// The official repository's name in its list (the UI calls it "Official repository").
pub const OFFICIAL_NAME: &str = "Patina examples";
pub const OFFICIAL_URL: &str = "https://chrweiss123.github.io/patina/plugins/";
pub const MAX_INDEX: u64 = 1 << 20;
pub const MAX_SIG: u64 = 4096;
pub const MAX_KEY_FILE: u64 = 4096;
pub const MAX_ENTRIES: usize = 500;
pub const MAX_USER_REPOS: usize = 16;
pub const MAX_REPO_NAME: usize = 60;
pub const MAX_URL: usize = 200;
/// The longest relative path of a plugin file in a repository.
pub const MAX_FILE_PATH: usize = 200;
pub const KEY_FILE: &str = "minisign.pub";
pub const INDEX: &str = "index.json";
pub const INDEX_SIG: &str = "index.json.minisig";
/// The oldest Patina with repositories: every plugin from a repository needs at least this one.
pub const MIN_PATINA: (u64, u64, u64) = (0, 12, 0);
/// The reserved start of the ids of repositories set by the system policy.
pub const POLICY_PREFIX: &str = "policy-";

/// The key of the official repository: the key line of `assets/minisign.pub` (the release key).
pub fn official_key() -> &'static str {
    include_str!("../../assets/minisign.pub")
        .lines()
        .nth(1)
        .unwrap_or_default()
        .trim()
}

/// The version of this Patina for `min_patina`. A build with this module has repositories, so it
/// counts as at least [`MIN_PATINA`], and a build that speaks plugin API [`manifest::API`] as at
/// least the release that brought it (also while the version number of a development build
/// still names the release before).
pub fn running_version() -> (u64, u64, u64) {
    version_for_min_patina(env!("CARGO_PKG_VERSION")).max(api_min_patina(manifest::API))
}

/// `version` (this Patina's) as `min_patina` compares it: a pre-release `X.Y.Z-alpha.N`,
/// `-beta.N` or `-rc.N` counts as its release `X.Y.Z` (plugins for 1.0.0 run on 1.0.0-rc.1,
/// those for 2.0.0 on 2.0.0-alpha.1), never below
/// [`MIN_PATINA`].
fn version_for_min_patina(version: &str) -> (u64, u64, u64) {
    crate::changelog::core_version(version)
        .unwrap_or_default()
        .max(MIN_PATINA)
}

fn version_text((major, minor, patch): (u64, u64, u64)) -> String {
    format!("{major}.{minor}.{patch}")
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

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
        let path_ok = path.split('/').skip(1).enumerate().all(|(at, segment)| {
            // Only the last segment may be empty (the trailing slash).
            let last = at + 2 == path.split('/').count();
            if segment.is_empty() {
                return last;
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

    /// The server (for the action log and the request checks).
    pub fn host(&self) -> HostEntry {
        self.host.clone()
    }

    /// The address of a file of the repository (`rel`: see [`valid_rel_path`]); never another
    /// server or a folder above the repository.
    pub fn join(&self, rel: &str) -> Option<String> {
        valid_rel_path(rel).then(|| format!("{}{rel}", self.url))
    }
}

/// A path below a repository: 1 to 3 segments of `[a-z0-9][a-z0-9._-]{0,99}`, no `..`, at most
/// [`MAX_FILE_PATH`] characters.
pub fn valid_rel_path(rel: &str) -> bool {
    let segments: Vec<&str> = rel.split('/').collect();
    rel.len() <= MAX_FILE_PATH
        && !rel.contains("..")
        && (1..=3).contains(&segments.len())
        && segments.iter().all(|segment| {
            let bytes = segment.as_bytes();
            !bytes.is_empty()
                && bytes.len() <= 100
                && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(b))
        })
}

/// The path of a plugin file in a list: [`valid_rel_path`] ending with `.patina-plugin`.
pub fn valid_file_path(rel: &str) -> bool {
    valid_rel_path(rel) && rel.ends_with(".patina-plugin")
}

/// A minisign key line (what line 2 of `minisign.pub` holds and `minisign -P` takes), or the
/// fingerprint of an API 7 key (`plugin7::sign::fingerprint`): the trusted-source lists hold both.
pub fn key_ok(key: &str) -> bool {
    let minisign = !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        && minisign_verify::PublicKey::from_base64(key).is_ok();
    minisign || crate::plugin7::sign::fingerprint_ok(key)
}

/// The end of a key for compact places: `…` and its last 8 characters.
pub fn short_key(key: &str) -> String {
    let start = key
        .char_indices()
        .rev()
        .nth(7)
        .map_or(0, |(index, _)| index);
    format!("…{}", &key[start..])
}

/// A one-line text: not empty, no white space at either end, nothing hidden, at most `max`
/// characters (the rules of manifest texts).
pub(crate) fn one_line(text: &str, max: usize) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= max
        && !text.chars().any(crate::cleantext::is_hidden)
}

// ---------------------------------------------------------------------------
// The list of repositories (plugin-repos.toml)
// ---------------------------------------------------------------------------

/// Where a repository comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoOrigin {
    /// Built in (the release key).
    Official,
    /// Set by the system policy.
    Policy,
    /// Added by the user.
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoDef {
    /// `valid_name`; `official` and `policy-…` are reserved.
    pub id: String,
    pub name: String,
    pub url: RepoUrl,
    /// The pinned key line.
    pub key: String,
    pub origin: RepoOrigin,
    pub enabled: bool,
    /// Unix seconds.
    pub added: u64,
}

/// `plugin-repos.toml`: the user's settings and repositories (the official and the policy
/// repositories are never stored here).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoFile {
    pub check_daily: bool,
    pub official_enabled: bool,
    /// User repositories only.
    pub repos: Vec<RepoDef>,
    /// The repositories and signing keys the user trusts (`trusted.rs`).
    pub trusted: super::trusted::TrustList,
}

impl Default for RepoFile {
    fn default() -> Self {
        Self {
            check_daily: false,
            official_enabled: true,
            repos: Vec::new(),
            trusted: Default::default(),
        }
    }
}

/// An id the user's repositories may have.
fn user_id_ok(id: &str) -> bool {
    valid_name(id) && id != OFFICIAL_ID && !id.starts_with(POLICY_PREFIX)
}

/// The keys of one `[[repo]]` while it is read.
#[derive(Default)]
struct RepoDraft {
    id: Option<String>,
    name: Option<String>,
    url: Option<String>,
    key: Option<String>,
    enabled: Option<bool>,
    added: Option<u64>,
}

impl RepoDraft {
    /// The finished entry, if it is complete and valid and neither its id nor its address is
    /// taken.
    fn finish(self, file: &RepoFile) -> Option<RepoDef> {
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
            added: self.added.unwrap_or(0),
        })
    }
}

/// Reads `plugin-repos.toml`. Lenient like `grants.toml`: unknown keys and broken entries are
/// skipped, the rest is used.
pub fn parse_repo_file(text: &str) -> RepoFile {
    use super::trusted::{Draft as TrustDraft, Table as TrustTable};
    enum In {
        Top,
        Official,
        Repo,
        Trusted,
        Other,
    }
    let mut file = RepoFile::default();
    let mut draft: Option<RepoDraft> = None;
    let mut trust_draft: Option<TrustDraft> = None;
    let mut place = In::Top;
    for line in text.lines() {
        let line = parse_line(line);
        if matches!(line, Some(Line::Table(_) | Line::TableArray(_))) {
            if let Some(done) = draft.take().and_then(|draft| draft.finish(&file)) {
                file.repos.push(done);
            }
            if let Some(done) = trust_draft.take() {
                done.finish(&mut file.trusted);
            }
        }
        match line {
            Some(Line::Table(name)) => {
                place = if name == "official" {
                    In::Official
                } else {
                    In::Other
                };
            }
            Some(Line::TableArray(name)) => {
                place = match name.as_str() {
                    "repo" => {
                        draft = Some(RepoDraft::default());
                        In::Repo
                    }
                    "trusted_repo" => {
                        trust_draft = Some(TrustDraft::new(TrustTable::Repo));
                        In::Trusted
                    }
                    "trusted_key" => {
                        trust_draft = Some(TrustDraft::new(TrustTable::Key));
                        In::Trusted
                    }
                    _ => In::Other,
                };
            }
            Some(Line::Pair(key, value)) => match (&place, key.as_str(), value) {
                (In::Top, "check_daily", Value::Bool(on)) => file.check_daily = on,
                (In::Official, "enabled", Value::Bool(on)) => file.official_enabled = on,
                (In::Trusted, key, value) => {
                    if let Some(draft) = trust_draft.as_mut() {
                        draft.pair(key, value);
                    }
                }
                (In::Repo, key, value) => {
                    if let Some(draft) = draft.as_mut() {
                        match (key, value) {
                            ("id", Value::Str(text)) => draft.id = Some(text),
                            ("name", Value::Str(text)) => draft.name = Some(text),
                            ("url", Value::Str(text)) => draft.url = Some(text),
                            ("key", Value::Str(text)) => draft.key = Some(text),
                            ("enabled", Value::Bool(on)) => draft.enabled = Some(on),
                            ("added", Value::Int(secs)) => {
                                draft.added = Some(u64::try_from(secs).unwrap_or(0));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    if let Some(done) = draft.and_then(|draft| draft.finish(&file)) {
        file.repos.push(done);
    }
    if let Some(done) = trust_draft {
        done.finish(&mut file.trusted);
    }
    file
}

pub fn serialize_repo_file(file: &RepoFile) -> String {
    let mut out = crate::formats::header_with_version(
        "# Plugin repositories (Patina, Settings → Plugins).\n",
        crate::formats::Kind::PluginRepos,
    );
    out += &format!(
        "check_daily = {}\n\n[official]\nenabled = {}\n",
        file.check_daily, file.official_enabled
    );
    for repo in file
        .repos
        .iter()
        .filter(|repo| repo.origin == RepoOrigin::User)
    {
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
    file.trusted.serialize(&mut out);
    out
}

/// An id for a new repository named `name`: its letters and digits in lower case, `-` for the
/// rest, never `official` or `policy-…`, with `-2`, `-3`… if `taken`.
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

/// Every repository there is: the official one (unless the policy switched it off), those of
/// the policy, and the user's (a user repository at the address of a policy repository is left
/// out). The ones the policy does not allow are marked.
pub fn effective_repos(file: &RepoFile, policy: &Policy) -> Vec<RepoView> {
    let view = |def: RepoDef| RepoView {
        blocked: policy
            .check_repo(def.origin, def.url.as_str(), &def.key)
            .err(),
        def,
    };
    let mut out = Vec::new();
    if policy.repos.official {
        if let Ok(url) = RepoUrl::parse(OFFICIAL_URL) {
            out.push(view(RepoDef {
                id: OFFICIAL_ID.to_owned(),
                name: OFFICIAL_NAME.to_owned(),
                url,
                key: official_key().to_owned(),
                origin: RepoOrigin::Official,
                enabled: file.official_enabled,
                added: 0,
            }));
        }
    }
    let mut taken: Vec<String> = Vec::new();
    for repo in &policy.repos.repos {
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
        let hidden = policy
            .repos
            .repos
            .iter()
            .any(|own| own.url == repo.url.as_str());
        if !hidden {
            out.push(view(RepoDef {
                origin: RepoOrigin::User,
                ..repo.clone()
            }));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// index.json
// ---------------------------------------------------------------------------

/// One plugin of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub name: String,
    /// Plain `X.Y.Z`.
    pub version: String,
    pub title: String,
    pub title_de: Option<String>,
    pub description: String,
    pub description_de: Option<String>,
    pub author: String,
    pub api: u32,
    /// The known rights, in the order of the list.
    pub rights: Vec<Right>,
    /// The list names a right this Patina does not know: shown, never installable.
    pub unknown_rights: bool,
    /// Server ids (`HostEntry::id`).
    pub network: Vec<String>,
    /// Plain `X.Y.Z`.
    pub min_patina: String,
    /// Relative to the repository (`valid_file_path`).
    pub file: String,
    pub size: u64,
    /// SHA-256 of the whole file, 64 lower-case hex digits.
    pub sha256: String,
    /// The key line the plugin is signed with.
    pub key: String,
}

impl IndexEntry {
    pub fn title_in(&self, lang: Lang) -> &str {
        manifest::localized(&self.title, self.title_de.as_deref(), lang)
    }

    pub fn description_in(&self, lang: Lang) -> &str {
        manifest::localized(&self.description, self.description_de.as_deref(), lang)
    }

    pub fn powerful(&self) -> bool {
        super::powerful(self.api, &self.rights)
    }
}

/// A list of plugins, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    /// Unix seconds; never lower than the last accepted list of the repository.
    pub generated: u64,
    pub entries: Vec<IndexEntry>,
    /// Entries left out because one of their fields broke a rule.
    pub skipped: usize,
}

type Object = serde_json::Map<String, serde_json::Value>;

/// A text member: `Ok(None)` if absent, `Err` if present but not a valid one-line text.
fn text_member(
    entry: &Object,
    key: &'static str,
    max: usize,
) -> Result<Option<String>, &'static str> {
    match entry.get(key) {
        None => Ok(None),
        Some(serde_json::Value::String(text)) if one_line(text, max) => Ok(Some(text.clone())),
        Some(_) => Err(key),
    }
}

fn required_text(entry: &Object, key: &'static str, max: usize) -> Result<String, &'static str> {
    text_member(entry, key, max)?.ok_or(key)
}

/// A plain `X.Y.Z` member.
fn version_member(entry: &Object, key: &'static str) -> Result<String, &'static str> {
    let text = required_text(entry, key, manifest::MAX_VERSION)?;
    crate::updater::parse_version(&text)
        .map(|_| text)
        .ok_or(key)
}

fn strings(entry: &Object, key: &'static str, max: usize) -> Result<Vec<String>, &'static str> {
    match entry.get(key) {
        None => Ok(Vec::new()),
        Some(serde_json::Value::Array(items)) if items.len() <= max => items
            .iter()
            .map(|item| item.as_str().map(str::to_owned).ok_or(key))
            .collect(),
        Some(_) => Err(key),
    }
}

/// One entry of the list; `Err` names the first field that breaks a rule.
fn parse_entry(entry: &Object) -> Result<IndexEntry, &'static str> {
    let name = required_text(entry, "name", super::MAX_NAME)?;
    if !valid_name(&name) {
        return Err("name");
    }
    let version = version_member(entry, "version")?;
    let title = required_text(entry, "title", manifest::MAX_TITLE)?;
    let title_de = text_member(entry, "title_de", manifest::MAX_TITLE)?;
    let description = required_text(entry, "description", manifest::MAX_DESCRIPTION)?;
    let description_de = text_member(entry, "description_de", manifest::MAX_DESCRIPTION)?;
    let author = required_text(entry, "author", manifest::MAX_AUTHOR)?;
    // A newer API than this Patina's stays listed: `offer` says it needs a newer Patina.
    let api = match entry.get("api").and_then(serde_json::Value::as_u64) {
        Some(api) if api >= 1 => u32::try_from(api).map_err(|_| "api")?,
        _ => return Err("api"),
    };
    let mut rights = Vec::new();
    let mut unknown_rights = false;
    for id in strings(entry, "rights", 2 * Right::ALL.len())? {
        match Right::from_id(&id) {
            Some(right) if rights.contains(&right) => return Err("rights"),
            Some(right) => rights.push(right),
            None => unknown_rights = true,
        }
    }
    let mut network: Vec<String> = Vec::new();
    for id in strings(entry, "network", net::MAX_HOSTS)? {
        let canonical = net::parse_host_entry(&id).is_some_and(|host| host.id() == id);
        if !canonical || network.contains(&id) {
            return Err("network");
        }
        network.push(id);
    }
    let min_patina = version_member(entry, "min_patina")?;
    let file = match entry.get("file") {
        Some(serde_json::Value::String(file)) if valid_file_path(file) => file.clone(),
        _ => return Err("file"),
    };
    let size = match entry.get("size").and_then(serde_json::Value::as_u64) {
        Some(size) if (1..=archive::MAX_ARCHIVE).contains(&size) => size,
        _ => return Err("size"),
    };
    let sha256 = match entry.get("sha256") {
        Some(serde_json::Value::String(hex))
            if hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) =>
        {
            hex.clone()
        }
        _ => return Err("sha256"),
    };
    let key = match entry.get("key") {
        Some(serde_json::Value::String(key)) if key_ok(key) => key.clone(),
        _ => return Err("key"),
    };
    Ok(IndexEntry {
        name,
        version,
        title,
        title_de,
        description,
        description_de,
        author,
        api,
        rights,
        unknown_rights,
        network,
        min_patina,
        file,
        size,
        sha256,
        key,
    })
}

/// Reads `index.json`. Unknown members are ignored (newer lists stay readable); a broken
/// structure refuses the whole list, an entry with a broken field is skipped and counted.
pub fn parse_index(bytes: &[u8]) -> Result<Index, RepoError> {
    if bytes.len() as u64 > MAX_INDEX {
        return Err(RepoError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| RepoError::NotUtf8)?;
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| RepoError::BadJson(error.to_string()))?;
    let top = value.as_object().ok_or(RepoError::Invalid("index"))?;
    match top.get("format").and_then(serde_json::Value::as_u64) {
        Some(format) if format == u64::from(FORMAT) => {}
        Some(format) if format > u64::from(FORMAT) => {
            return Err(RepoError::NewerFormat(
                u32::try_from(format).unwrap_or(u32::MAX),
            ));
        }
        _ => return Err(RepoError::Invalid("format")),
    }
    let name = match top.get("name") {
        Some(serde_json::Value::String(name)) if one_line(name, MAX_REPO_NAME) => name.clone(),
        _ => return Err(RepoError::Invalid("name")),
    };
    let generated = top
        .get("generated")
        .and_then(serde_json::Value::as_u64)
        .ok_or(RepoError::Invalid("generated"))?;
    let plugins = match top.get("plugins") {
        Some(serde_json::Value::Array(plugins)) if plugins.len() <= MAX_ENTRIES => plugins,
        _ => return Err(RepoError::Invalid("plugins")),
    };
    let mut entries = Vec::with_capacity(plugins.len());
    let mut names = BTreeSet::new();
    let mut skipped = 0;
    for plugin in plugins {
        let object = plugin.as_object().ok_or(RepoError::Invalid("plugins"))?;
        // A name twice refuses the list, even if one of the entries is broken otherwise.
        if let Some(name) = object.get("name").and_then(serde_json::Value::as_str) {
            if valid_name(name) && !names.insert(name.to_owned()) {
                return Err(RepoError::Duplicate(name.to_owned()));
            }
        }
        match parse_entry(object) {
            Ok(entry) => entries.push(entry),
            Err(_) => skipped += 1,
        }
    }
    Ok(Index {
        name,
        generated,
        entries,
        skipped,
    })
}

/// A JSON string literal.
fn json_text(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn json_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items.into_iter().map(json_text).collect();
    format!("[{}]", items.join(", "))
}

/// Writes `index.json`: entries sorted by name, members in a fixed order, a line break at the
/// end; the same entries always give the same bytes. Only the known rights are written.
pub fn index_json(name: &str, generated: u64, entries: &[IndexEntry]) -> String {
    let mut sorted: Vec<&IndexEntry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = format!(
        "{{\n  \"format\": {FORMAT},\n  \"name\": {},\n  \"generated\": {generated},\n  \"plugins\": [",
        json_text(name)
    );
    for (at, entry) in sorted.iter().enumerate() {
        let mut members = vec![
            format!("\"name\": {}", json_text(&entry.name)),
            format!("\"version\": {}", json_text(&entry.version)),
            format!("\"title\": {}", json_text(&entry.title)),
        ];
        if let Some(text) = &entry.title_de {
            members.push(format!("\"title_de\": {}", json_text(text)));
        }
        members.push(format!(
            "\"description\": {}",
            json_text(&entry.description)
        ));
        if let Some(text) = &entry.description_de {
            members.push(format!("\"description_de\": {}", json_text(text)));
        }
        members.extend([
            format!("\"author\": {}", json_text(&entry.author)),
            format!("\"api\": {}", entry.api),
            format!(
                "\"rights\": {}",
                json_list(entry.rights.iter().map(|right| right.id()))
            ),
            format!(
                "\"network\": {}",
                json_list(entry.network.iter().map(String::as_str))
            ),
            format!("\"min_patina\": {}", json_text(&entry.min_patina)),
            format!("\"file\": {}", json_text(&entry.file)),
            format!("\"size\": {}", entry.size),
            format!("\"sha256\": {}", json_text(&entry.sha256)),
            format!("\"key\": {}", json_text(&entry.key)),
        ]);
        out += if at == 0 { "\n" } else { ",\n" };
        out += "    {\n      ";
        out += &members.join(",\n      ");
        out += "\n    }";
    }
    out += if sorted.is_empty() {
        "]\n}\n"
    } else {
        "\n  ]\n}\n"
    };
    out
}

/// The trusted comment of the list's signature.
pub fn index_comment(generated: u64) -> String {
    format!("patina-repo index {generated}")
}

/// Checks a downloaded list: signed with the pinned key, the signature made for this list
/// (trusted comment), readable, and not older than the last accepted one.
pub fn verify_index(
    bytes: &[u8],
    sig: &str,
    pinned_key: &str,
    last_generated: Option<u64>,
) -> Result<Index, RepoError> {
    if bytes.len() as u64 > MAX_INDEX || sig.len() as u64 > MAX_SIG {
        return Err(RepoError::TooLarge);
    }
    let key = minisign_verify::PublicKey::from_base64(pinned_key)
        .map_err(|_| RepoError::Invalid("key"))?;
    let signature = minisign_verify::Signature::decode(sig).map_err(|_| RepoError::BadSignature)?;
    match key.verify(bytes, &signature, true) {
        Ok(()) => {}
        Err(minisign_verify::Error::UnexpectedKeyId) => return Err(RepoError::KeyChanged),
        Err(_) => return Err(RepoError::BadSignature),
    }
    let index = parse_index(bytes)?;
    if signature.trusted_comment() != index_comment(index.generated) {
        return Err(RepoError::BadComment);
    }
    if let Some(seen) = last_generated {
        if index.generated < seen {
            return Err(RepoError::Rollback {
                seen,
                got: index.generated,
            });
        }
    }
    Ok(index)
}

/// SHA-256 of `bytes` in lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest.as_ref() {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// The oldest Patina a plugin from a repository needs: [`MIN_PATINA`] (repositories exist since
/// then); a later manifest feature raises it here: the right `pane.git` and plugin API 3 (and
/// with it the right `notify`) came with 2.0.0, plugin API 4 with 2.2.0, plugin API 5 with 2.3.1,
/// plugin API 6 (and with it the right `ioc.enrich`) with 2.6.0. Pre-releases count as
/// their release; an older pre-release refuses a newer manifest itself.
pub fn min_patina(manifest: &Manifest) -> (u64, u64, u64) {
    let git = if manifest.requests(super::Right::PaneGit) {
        (2, 0, 0)
    } else {
        MIN_PATINA
    };
    api_min_patina(manifest.api).max(git)
}

/// The release that brought plugin API `api`.
fn api_min_patina(api: u32) -> (u64, u64, u64) {
    match api {
        6.. => (2, 6, 0),
        5 => (2, 3, 1),
        4 => (2, 2, 0),
        3 => (2, 0, 0),
        _ => MIN_PATINA,
    }
}

/// The verified archive, its key line and its manifest.
fn open_signed(bytes: &[u8]) -> Result<(String, Manifest), RepoError> {
    let plugin = archive::parse(bytes).map_err(|error| RepoError::Archive(error.message()))?;
    let sig = plugin.signature.as_ref().ok_or(RepoError::Unsigned)?;
    let key = trust::verify(sig, plugin.manifest.as_bytes(), &plugin.wasm)
        .map_err(RepoError::PluginSignature)?;
    let manifest =
        manifest::parse(&plugin.manifest).map_err(|error| RepoError::Archive(error.message()))?;
    Ok((key, manifest))
}

/// The list entry for a plugin file at `file` (the author tool's `index`): signed, a plain
/// version, every rule of a list entry.
pub fn entry_for(bytes: &[u8], file: &str) -> Result<IndexEntry, RepoError> {
    if !valid_file_path(file) {
        return Err(RepoError::Invalid("file"));
    }
    if bytes.len() as u64 > archive::MAX_ARCHIVE {
        return Err(RepoError::TooLarge);
    }
    let (key, manifest) = open_signed(bytes)?;
    if crate::updater::parse_version(&manifest.version).is_none() {
        return Err(RepoError::Invalid("version"));
    }
    Ok(IndexEntry {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        title: manifest.title.clone(),
        title_de: manifest.title_de.clone(),
        description: manifest.description.clone(),
        description_de: manifest.description_de.clone(),
        author: manifest.author.clone(),
        api: manifest.api,
        rights: manifest.rights.clone(),
        unknown_rights: false,
        network: manifest.network.iter().map(HostEntry::id).collect(),
        min_patina: version_text(min_patina(&manifest)),
        file: file.to_owned(),
        size: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        key,
    })
}

fn sorted<T: Ord + Clone>(items: &[T]) -> Vec<T> {
    let mut items = items.to_vec();
    items.sort();
    items
}

/// Checks a downloaded plugin file against its entry: size, checksum, signature and key, the
/// manifest equal to the entry, a Patina new enough. The system policy, the remembered keys and
/// the installed version are checked by the caller.
pub fn check_download(entry: &IndexEntry, bytes: &[u8]) -> Result<(), RepoError> {
    if bytes.len() as u64 != entry.size {
        return Err(RepoError::Size);
    }
    if sha256_hex(bytes) != entry.sha256 {
        return Err(RepoError::Checksum);
    }
    let (key, manifest) = open_signed(bytes)?;
    if key != entry.key {
        return Err(RepoError::PluginKey);
    }
    let hosts: Vec<String> = manifest.network.iter().map(HostEntry::id).collect();
    let mismatch = [
        ("name", manifest.name == entry.name),
        ("version", manifest.version == entry.version),
        ("title", manifest.title == entry.title),
        ("title_de", manifest.title_de == entry.title_de),
        ("description", manifest.description == entry.description),
        (
            "description_de",
            manifest.description_de == entry.description_de,
        ),
        ("author", manifest.author == entry.author),
        ("api", manifest.api == entry.api),
        (
            "rights",
            !entry.unknown_rights && sorted(&manifest.rights) == sorted(&entry.rights),
        ),
        ("network", sorted(&hosts) == sorted(&entry.network)),
    ]
    .into_iter()
    .find(|(_, same)| !same);
    if let Some((field, _)) = mismatch {
        return Err(RepoError::ManifestMismatch(field));
    }
    let needs = crate::updater::parse_version(&entry.min_patina).unwrap_or((u64::MAX, 0, 0));
    if needs > running_version() {
        return Err(RepoError::NeedsPatina(entry.min_patina.clone()));
    }
    Ok(())
}

/// What the list can do for a plugin, given the installed version (if any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    Install,
    Update {
        from: String,
    },
    /// The installed version is not a plain `X.Y.Z` (an old file install): may be replaced.
    Replace {
        from: String,
    },
    Installed,
    /// The list has an older version than the installed one: never installed from it.
    Older {
        installed: String,
    },
    NeedsPatina(String),
    /// Unknown rights or a newer plugin API.
    NeedsNewer,
}

pub fn offer(entry: &IndexEntry, installed_version: Option<&str>) -> Offer {
    if entry.unknown_rights || entry.api > manifest::API {
        return Offer::NeedsNewer;
    }
    let needs = crate::updater::parse_version(&entry.min_patina).unwrap_or((u64::MAX, 0, 0));
    if needs > running_version() {
        return Offer::NeedsPatina(entry.min_patina.clone());
    }
    let Some(installed) = installed_version else {
        return Offer::Install;
    };
    let from = installed.to_owned();
    match (
        crate::updater::parse_version(installed),
        crate::updater::parse_version(&entry.version),
    ) {
        (Some(old), Some(new)) if new > old => Offer::Update { from },
        (Some(old), Some(new)) if new == old => Offer::Installed,
        (Some(_), Some(_)) => Offer::Older { installed: from },
        _ => Offer::Replace { from },
    }
}

/// What an update asks for that the installed version did not, and what it no longer asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RightsDiff {
    pub added: Vec<Right>,
    pub removed: Vec<Right>,
    pub added_hosts: Vec<String>,
    pub removed_hosts: Vec<String>,
    pub added_reads: Vec<String>,
    /// The labels of new token fields (`[secret]` and secret settings fields).
    pub added_secrets: Vec<String>,
    /// Settings fields were added or removed or changed their type.
    pub settings_changed: bool,
}

impl RightsDiff {
    pub fn is_empty(&self) -> bool {
        !self.needs_attention()
            && self.removed.is_empty()
            && self.removed_hosts.is_empty()
            && !self.settings_changed
    }

    /// The update asks for something new: the review calls it out.
    pub fn needs_attention(&self) -> bool {
        !self.added.is_empty()
            || !self.added_hosts.is_empty()
            || !self.added_reads.is_empty()
            || !self.added_secrets.is_empty()
    }
}

/// The items of `new` that are not in `old`, in the order of `new`.
fn missing<T: PartialEq + Clone>(new: &[T], old: &[T]) -> Vec<T> {
    new.iter()
        .filter(|item| !old.contains(item))
        .cloned()
        .collect()
}

pub fn rights_diff(old: &Manifest, new: &Manifest) -> RightsDiff {
    let old_hosts: Vec<String> = old.network.iter().map(HostEntry::id).collect();
    let new_hosts: Vec<String> = new.network.iter().map(HostEntry::id).collect();
    let mut added_secrets = match (&old.secret, &new.secret) {
        (None, Some(spec)) => vec![spec.label_in(crate::i18n::language()).to_owned()],
        _ => Vec::new(),
    };
    let old_secret_keys: Vec<&str> = old.secret_settings().map(|(key, _)| key).collect();
    added_secrets.extend(
        new.secret_settings()
            .filter(|(key, _)| !old_secret_keys.contains(key))
            .map(|(_, spec)| spec.label_in(crate::i18n::language()).to_owned()),
    );
    // A field is its key and its type.
    let fields = |manifest: &Manifest| -> Vec<(String, std::mem::Discriminant<Kind>)> {
        manifest
            .settings
            .iter()
            .map(|def| (def.key.clone(), std::mem::discriminant(&def.kind)))
            .collect()
    };
    let (old_fields, new_fields) = (fields(old), fields(new));
    let settings_changed = !missing(&new_fields, &old_fields).is_empty()
        || !missing(&old_fields, &new_fields).is_empty();
    RightsDiff {
        added: missing(&new.rights, &old.rights),
        removed: missing(&old.rights, &new.rights),
        added_hosts: missing(&new_hosts, &old_hosts),
        removed_hosts: missing(&old_hosts, &new_hosts),
        added_reads: missing(&new.reads, &old.reads),
        added_secrets,
        settings_changed,
    }
}

/// How a repository stands, for the settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoState {
    NotFetched,
    Fetched {
        at: u64,
        plugins: usize,
        skipped: usize,
    },
    Failed(RepoError),
    /// The system policy does not allow it (the reason).
    Blocked(String),
}

/// What the "Check" of a new repository found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Probe {
    /// The key line of its `minisign.pub`.
    pub key: String,
    /// The name in its list.
    pub name: String,
    pub plugins: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RepoError {
    BadUrl,
    HttpsOnly,
    Network(String),
    Timeout,
    Http(u16),
    /// A redirect to this address (never followed).
    Redirect(String),
    TooLarge,
    NotUtf8,
    BadJson(String),
    NewerFormat(u32),
    /// A field that breaks a rule.
    Invalid(&'static str),
    /// A plugin listed twice.
    Duplicate(String),
    /// Signed with another key than the pinned one.
    KeyChanged,
    BadSignature,
    /// The trusted comment does not name this list.
    BadComment,
    /// The list is older than the last accepted one.
    Rollback {
        seen: u64,
        got: u64,
    },
    /// The repository's key differs from the key the user typed.
    KeyMismatch,
    Size,
    Checksum,
    Unsigned,
    PluginSignature(String),
    /// The plugin is signed with another key than its entry names.
    PluginKey,
    /// The plugin is signed with another key than the remembered one.
    PluginKeyChanged,
    ManifestMismatch(&'static str),
    Archive(String),
    Downgrade,
    NeedsPatina(String),
    /// The system policy does not allow it (the reason).
    Policy(String),
    TooManyRepos,
    NameTaken,
    UrlTaken,
    /// The plugin is not (any more) in the list.
    NotFound,
    Io(String),
}

impl RepoError {
    pub fn message(&self) -> String {
        match self {
            RepoError::BadUrl => {
                tr("This is not a valid repository address (https://name/path/).").to_owned()
            }
            RepoError::HttpsOnly => tr("Repository addresses must start with https://.").to_owned(),
            RepoError::Network(error) => fill(
                tr("The repository could not be reached: {error}"),
                &[("error", &super::shown(error, 160))],
            ),
            RepoError::Timeout => tr("The repository did not answer in time.").to_owned(),
            RepoError::Http(status) => fill(
                tr("The repository answered with status {status}."),
                &[("status", &status.to_string())],
            ),
            RepoError::Redirect(url) => fill(
                tr("The repository moved to {url}; add that address instead."),
                &[("url", &super::shown(url, 120))],
            ),
            RepoError::TooLarge => tr("The repository sent more data than allowed.").to_owned(),
            RepoError::NotUtf8 => tr("The plugin list is not UTF-8 text.").to_owned(),
            RepoError::BadJson(error) => fill(
                tr("The plugin list is not valid JSON: {error}"),
                &[("error", &super::shown(error, 120))],
            ),
            RepoError::NewerFormat(_) => {
                tr("The plugin list needs a newer version of Patina.").to_owned()
            }
            RepoError::Invalid(field) => fill(
                tr("The plugin list is not valid (“{field}”)."),
                &[("field", field)],
            ),
            RepoError::Duplicate(name) => fill(
                tr("The plugin list names “{name}” twice."),
                &[("name", &super::shown(name, 40))],
            ),
            RepoError::KeyChanged => tr("The repository is now signed with a different key. Patina does not use it. If its owner announced a new key, remove the repository and add it again.").to_owned(),
            RepoError::BadSignature => {
                tr("The signature of the plugin list is not valid.").to_owned()
            }
            RepoError::BadComment => {
                tr("The signature was made for another plugin list.").to_owned()
            }
            RepoError::Rollback { .. } => tr(
                "The repository sent an older plugin list than before; it is not used.",
            )
            .to_owned(),
            RepoError::KeyMismatch => {
                tr("The repository's key differs from the key you entered.").to_owned()
            }
            RepoError::Size => {
                tr("The plugin file has another size than the list says.").to_owned()
            }
            RepoError::Checksum => {
                tr("The checksum of the plugin file does not match the list.").to_owned()
            }
            RepoError::Unsigned => tr("Plugins from repositories must be signed.").to_owned(),
            RepoError::PluginSignature(error) => fill(
                tr("The plugin's signature is not valid: {error}"),
                &[("error", error)],
            ),
            RepoError::PluginKey => {
                tr("The plugin is signed with another key than the list says.").to_owned()
            }
            RepoError::PluginKeyChanged => tr("The plugin is signed with another key than the version you installed before. Install it from a file if you trust the new key.").to_owned(),
            RepoError::ManifestMismatch(field) => fill(
                tr("The plugin's manifest does not match the list (“{field}”)."),
                &[("field", field)],
            ),
            RepoError::Archive(error) | RepoError::Policy(error) => error.clone(),
            RepoError::Downgrade => {
                tr("This is an older version than the one installed.").to_owned()
            }
            RepoError::NeedsPatina(version) => fill(
                tr("This plugin needs Patina {version} or newer."),
                &[("version", &super::shown(version, 20))],
            ),
            RepoError::TooManyRepos => fill(
                tr("At most {count} repositories can be added."),
                &[("count", &MAX_USER_REPOS.to_string())],
            ),
            RepoError::NameTaken => tr("A repository with this name already exists.").to_owned(),
            RepoError::UrlTaken => {
                tr("A repository with this address already exists.").to_owned()
            }
            RepoError::NotFound => tr("The repository no longer lists this plugin.").to_owned(),
            RepoError::Io(error) => fill(
                tr("Could not save the repository data: {error}"),
                &[("error", error)],
            ),
        }
    }

    /// A danger: the repository is not used until the user acts (another key, a bad signature,
    /// an older list).
    pub fn blocks(&self) -> bool {
        matches!(
            self,
            RepoError::KeyChanged | RepoError::BadSignature | RepoError::Rollback { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_sign::TestKey;
    use super::*;

    const MANIFEST: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"0.2.0\"\ntitle = \"Alarm feed\"\ntitle_de = \"Alarm-Feed\"\nauthor = \"Patina examples\"\ndescription = \"Fetches alarms.\"\nrights = [\"network\", \"status\"]\nstatus_interval = 60\n\n[network]\nhosts = [\"alarms.example.com\"]\n";

    fn wasm() -> Vec<u8> {
        archive::WASM_MAGIC.to_vec()
    }

    fn entry(key: &TestKey) -> (IndexEntry, Vec<u8>) {
        let bytes = key.plugin(MANIFEST, &wasm());
        let entry = entry_for(&bytes, "files/alarm-feed-0.2.0.patina-plugin").unwrap();
        (entry, bytes)
    }

    #[test]
    fn urls_are_https_dns_names_with_a_clean_path() {
        for (text, normalized) in [
            (
                "https://plugins.example.com",
                "https://plugins.example.com/",
            ),
            (
                "https://plugins.example.com/",
                "https://plugins.example.com/",
            ),
            (
                "https://chrweiss123.github.io/patina/plugins",
                "https://chrweiss123.github.io/patina/plugins/",
            ),
            ("https://Example.COM/a/b/", "https://example.com/a/b/"),
            ("https://x.test:8443/r/", "https://x.test:8443/r/"),
            ("https://x.test:443/r", "https://x.test/r/"),
            (
                "https://localhost:4443/repo/",
                "https://localhost:4443/repo/",
            ),
            ("https://x.test/a_b~c.d-e/", "https://x.test/a_b~c.d-e/"),
        ] {
            let url = RepoUrl::parse(text).unwrap();
            assert_eq!(url.as_str(), normalized, "{text}");
            assert_eq!(RepoUrl::parse(url.as_str()).unwrap(), url, "stable");
        }
        assert_eq!(
            RepoUrl::parse("https://x.test:8443/r/")
                .unwrap()
                .host()
                .id(),
            "x.test:8443"
        );
        assert_eq!(
            RepoUrl::parse("http://plugins.example.com/"),
            Err(RepoError::HttpsOnly)
        );
        assert_eq!(RepoUrl::parse("HTTP://x.test/"), Err(RepoError::HttpsOnly));
        let long = format!("https://x.test/{}/", "a".repeat(MAX_URL));
        for bad in [
            "",
            "ftp://x.test/",
            "plugins.example.com",
            "https://",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://user@x.test/",
            "https://user:pw@x.test/",
            "https://x.test/a/../b/",
            "https://x.test/./",
            "https://x.test/a//b/",
            "https://x.test/?q=1",
            "https://x.test/#top",
            "https://x.test/a%2e%2e/",
            "https://x.test/a b/",
            "https://x.test:0/",
            "https://x.test:99999/",
            "https://*.x.test/",
            " https://x.test/",
            long.as_str(),
        ] {
            assert!(RepoUrl::parse(bad).is_err(), "{bad}");
        }
        let url = RepoUrl::parse("https://x.test/r/").unwrap();
        assert_eq!(
            url.join("files/a-1.0.0.patina-plugin").as_deref(),
            Some("https://x.test/r/files/a-1.0.0.patina-plugin")
        );
        assert_eq!(
            url.join(INDEX).as_deref(),
            Some("https://x.test/r/index.json")
        );
        for bad in [
            "",
            "../x",
            "/abs",
            "a/../b",
            "https://evil.test/x",
            "//evil.test/x",
            "a/b/c/d",
            "A.json",
            ".hidden",
            "a?b",
            "a/",
        ] {
            assert_eq!(url.join(bad), None, "{bad}");
        }
        assert!(valid_file_path("files/a-1.0.0.patina-plugin"));
        assert!(!valid_file_path("files/a-1.0.0.tar"));
        assert!(!valid_file_path(&format!(
            "{}.patina-plugin",
            "a".repeat(200)
        )));
    }

    #[test]
    fn the_official_repository_uses_the_release_key() {
        assert!(key_ok(official_key()), "{}", official_key());
        assert_eq!(
            official_key(),
            include_str!("../../assets/minisign.pub")
                .lines()
                .nth(1)
                .unwrap()
        );
        assert!(RepoUrl::parse(OFFICIAL_URL).is_ok());
        assert_eq!(RepoUrl::parse(OFFICIAL_URL).unwrap().as_str(), OFFICIAL_URL);
        assert!(running_version() >= MIN_PATINA);
    }

    #[test]
    fn the_right_pane_git_needs_patina_2() {
        let plain = super::super::fixtures::manifest("plain", &["status"], &[])
            .replace("api = 1", "api = 2");
        let git = super::super::fixtures::manifest("git", &["status", "pane.git"], &[])
            .replace("api = 1", "api = 2");
        let plain = manifest::parse(&plain).unwrap();
        let git = manifest::parse(&git).unwrap();
        assert_eq!(min_patina(&plain), MIN_PATINA);
        assert_eq!(min_patina(&git), (2, 0, 0));
        let api3 = super::super::fixtures::manifest("three", &["status"], &[])
            .replace("api = 1", "api = 3");
        assert_eq!(min_patina(&manifest::parse(&api3).unwrap()), (2, 0, 0));
        let api4 = api3.replace("api = 3", "api = 4");
        assert_eq!(min_patina(&manifest::parse(&api4).unwrap()), (2, 2, 0));
        // An API 1 manifest cannot ask for it.
        let old = super::super::fixtures::manifest("old", &["pane.git"], &[]);
        assert!(manifest::parse(&old).is_err());
    }

    #[test]
    fn a_release_candidate_counts_as_its_release_for_min_patina() {
        assert_eq!(version_for_min_patina("1.0.0-rc.1"), (1, 0, 0));
        assert_eq!(version_for_min_patina("1.0.0"), (1, 0, 0));
        assert_eq!(version_for_min_patina("0.13.0"), (0, 13, 0));
        // Never below the first version with repositories, also when unreadable.
        assert_eq!(version_for_min_patina("0.11.0"), MIN_PATINA);
        assert_eq!(version_for_min_patina("garbage"), MIN_PATINA);
        // A plugin that needs 1.0.0 (or less) runs on 1.0.0-rc.1; one for 1.0.1 does not.
        let running = version_for_min_patina("1.0.0-rc.1");
        assert!((1, 0, 0) <= running);
        assert!((1, 0, 1) > running);
        // The same for an alpha or beta: a plugin for 2.0.0 runs on 2.0.0-alpha.1.
        for version in ["2.0.0-alpha.1", "2.0.0-beta.2"] {
            let running = version_for_min_patina(version);
            assert_eq!(running, (2, 0, 0), "{version}");
            assert!((2, 0, 1) > running, "{version}");
        }
        assert!(running_version() >= version_for_min_patina(env!("CARGO_PKG_VERSION")));
        // A build that speaks API 4 takes plugins for 2.2.0, whatever its version number says.
        assert!(running_version() >= (2, 2, 0));
    }

    #[test]
    fn keys_are_minisign_key_lines() {
        let key = TestKey::new(1);
        assert!(key_ok(&key.key_line()));
        assert!(!key_ok(""));
        assert!(!key_ok("RWQ"));
        assert!(!key_ok(&format!(" {}", key.key_line())));
        assert!(!key_ok(&key.pub_file()));
        assert_eq!(short_key("RWQabcdefgh12345678"), "…12345678");
        assert_eq!(short_key("abc"), "…abc");
    }

    fn user_repo(id: &str, url: &str, key: &str) -> RepoDef {
        RepoDef {
            id: id.into(),
            name: format!("Repo “{id}”"),
            url: RepoUrl::parse(url).unwrap(),
            key: key.into(),
            origin: RepoOrigin::User,
            enabled: true,
            added: 1_767_225_600,
        }
    }

    #[test]
    fn the_repo_file_reads_back_and_skips_broken_entries() {
        let key = TestKey::new(1).key_line();
        let mut file = RepoFile {
            check_daily: true,
            official_enabled: false,
            repos: vec![
                user_repo("company", "https://plugins.example.com/patina/", &key),
                user_repo("other", "https://x.test:8443/", &key),
            ],
            trusted: Default::default(),
        };
        file.repos[1].enabled = false;
        file.trusted
            .set_repo("https://plugins.example.com/patina/", &key, true, 7);
        file.trusted.set_key(&key, "Example GmbH", true, 8);
        let text = serialize_repo_file(&file);
        assert_eq!(parse_repo_file(&text), file);
        assert_eq!(parse_repo_file(""), RepoFile::default());
        assert!(RepoFile::default().official_enabled && !RepoFile::default().check_daily);
        let broken = format!(
            "check_daily = \"yes\"\nunknown = 1\n[official]\nenabled = 3\n\
             [[repo]]\nid = \"official\"\nname = \"x\"\nurl = \"https://a.test/\"\nkey = \"{key}\"\n\
             [[repo]]\nid = \"policy-x\"\nname = \"x\"\nurl = \"https://a.test/\"\nkey = \"{key}\"\n\
             [[repo]]\nid = \"ok\"\nname = \"x\"\nurl = \"http://a.test/\"\nkey = \"{key}\"\n\
             [[repo]]\nid = \"ok\"\nname = \"\"\nurl = \"https://a.test/\"\nkey = \"{key}\"\n\
             [[repo]]\nid = \"ok\"\nname = \"x\"\nurl = \"https://a.test/\"\nkey = \"nope\"\n\
             [[repo]]\nid = \"ok\"\nname = \"x\"\nurl = \"https://a.test/\"\n\
             [[repo]]\nid = \"good\"\nname = \"Good\"\nurl = \"https://a.test\"\nkey = \"{key}\"\nadded = -5\nmystery = true\n\
             [[repo]]\nid = \"good\"\nname = \"Twice\"\nurl = \"https://b.test/\"\nkey = \"{key}\"\n\
             [[repo]]\nid = \"same-url\"\nname = \"Same\"\nurl = \"https://a.test/\"\nkey = \"{key}\"\n\
             [elsewhere]\nenabled = false\n"
        );
        let file = parse_repo_file(&broken);
        assert!(!file.check_daily && file.official_enabled);
        assert_eq!(file.repos.len(), 1);
        let good = &file.repos[0];
        assert_eq!(
            (
                good.id.as_str(),
                good.url.as_str(),
                good.added,
                good.enabled
            ),
            ("good", "https://a.test/", 0, true)
        );
        // At most MAX_USER_REPOS.
        let many: String = (0..MAX_USER_REPOS + 3)
            .map(|n| {
                format!("[[repo]]\nid = \"r{n}\"\nname = \"R\"\nurl = \"https://r{n}.test/\"\nkey = \"{key}\"\n")
            })
            .collect();
        assert_eq!(parse_repo_file(&many).repos.len(), MAX_USER_REPOS);
    }

    #[test]
    fn effective_repos_follow_the_policy() {
        use crate::policy::{PolicyRepo, RepoPolicy};
        let key = TestKey::new(1).key_line();
        let other = TestKey::new(2).key_line();
        let file = RepoFile {
            check_daily: false,
            official_enabled: false,
            repos: vec![
                user_repo("mine", "https://mine.test/", &key),
                user_repo("shadowed", "https://company.test/patina/", &key),
                user_repo("foreign", "https://foreign.test/", &other),
            ],
            trusted: Default::default(),
        };
        let ids = |views: &[RepoView]| -> Vec<String> {
            views.iter().map(|view| view.def.id.clone()).collect()
        };
        let open = effective_repos(&file, &Policy::unrestricted());
        assert_eq!(ids(&open), ["official", "mine", "shadowed", "foreign"]);
        assert!(open.iter().all(|view| view.blocked.is_none()));
        assert_eq!(open[0].def.origin, RepoOrigin::Official);
        assert!(!open[0].def.enabled, "the user switched it off");
        assert_eq!(open[0].def.key, official_key());
        let company = PolicyRepo {
            name: "Company plugins".into(),
            url: "https://company.test/patina/".into(),
            key: other.clone(),
        };
        let policy = Policy {
            repos: RepoPolicy {
                official: false,
                allowed_keys: Some(vec![key.clone()]),
                repos: vec![
                    company.clone(),
                    PolicyRepo {
                        url: "https://company2.test/".into(),
                        ..company.clone()
                    },
                ],
                ..RepoPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        let views = effective_repos(&file, &policy);
        assert_eq!(
            ids(&views),
            [
                "policy-company-plugins",
                "policy-company-plugins-2",
                "mine",
                "foreign"
            ]
        );
        assert_eq!(views[0].def.origin, RepoOrigin::Policy);
        assert!(views[0].def.enabled && views[0].blocked.is_none());
        assert!(views[2].blocked.is_none());
        assert!(
            views[3].blocked.is_some(),
            "a key the policy does not allow"
        );
        for view in &views {
            assert!(valid_name(&view.def.id), "{}", view.def.id);
        }
        // No user repositories: listed, but blocked.
        let no_own = Policy {
            repos: RepoPolicy {
                user_repos: false,
                ..RepoPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        let views = effective_repos(&file, &no_own);
        assert!(views[0].blocked.is_none());
        assert!(views[1..].iter().all(|view| view.blocked.is_some()));
        // Plugins or repositories off: everything is blocked.
        for policy in [
            Policy {
                plugins: crate::policy::PluginAccess::Off,
                ..Policy::unrestricted()
            },
            Policy {
                repos: RepoPolicy {
                    enabled: false,
                    ..RepoPolicy::unrestricted()
                },
                ..Policy::unrestricted()
            },
        ] {
            assert!(effective_repos(&file, &policy)
                .iter()
                .all(|view| view.blocked.is_some()));
        }
        assert!(effective_repos(&RepoFile::default(), &Policy::strictest()).is_empty());
        let long = policy_id(&"x".repeat(60), &[]);
        assert!(valid_name(&long), "{long}");
    }

    #[test]
    fn new_ids_are_free_valid_names() {
        assert_eq!(new_id("Company plugins", &[]), "company-plugins");
        assert_eq!(new_id("  Ünïcode!! repo  ", &[]), "n-code-repo");
        assert_eq!(new_id("!!!", &[]), "repo");
        assert_eq!(new_id("Official", &[]), "repo-official");
        assert_eq!(new_id("policy", &[]), "repo-policy");
        assert_eq!(new_id("Policy X", &[]), "repo-policy-x");
        assert_eq!(new_id("a", &["a", "a-2"]), "a-3");
        let long = new_id(&"x".repeat(100), &[]);
        assert!(valid_name(&long) && long.len() <= 32, "{long}");
        for name in ["", "-", "Ä", "a-b-", "policy-", "official"] {
            let id = new_id(name, &["repo"]);
            assert!(user_id_ok(&id), "{name:?} → {id}");
        }
    }

    #[test]
    fn index_entries_come_from_signed_plugins() {
        let key = TestKey::new(3);
        let (entry, bytes) = entry(&key);
        assert_eq!(entry.name, "alarm-feed");
        assert_eq!(entry.version, "0.2.0");
        assert_eq!(entry.title_de.as_deref(), Some("Alarm-Feed"));
        assert_eq!(entry.rights, vec![Right::Network, Right::Status]);
        assert_eq!(entry.network, vec!["alarms.example.com".to_owned()]);
        assert_eq!(entry.min_patina, "0.12.0");
        assert_eq!(entry.size, bytes.len() as u64);
        assert_eq!(entry.sha256, sha256_hex(&bytes));
        assert_eq!(entry.key, key.key_line());
        assert!(offer(&entry, None) == Offer::Install && !entry.powerful());
        assert_eq!(entry.title_in(Lang::De), "Alarm-Feed");
        assert_eq!(entry.description_in(Lang::De), "Fetches alarms.");
        // Unsigned, not a plain version, a bad path.
        let unsigned = archive::write(&[
            (archive::MANIFEST, MANIFEST.as_bytes()),
            (archive::WASM, archive::WASM_MAGIC),
        ]);
        assert_eq!(
            entry_for(&unsigned, "files/a.patina-plugin"),
            Err(RepoError::Unsigned)
        );
        let beta = key.plugin(&MANIFEST.replace("0.2.0", "0.2.0-beta"), &wasm());
        assert_eq!(
            entry_for(&beta, "files/a.patina-plugin"),
            Err(RepoError::Invalid("version"))
        );
        assert_eq!(
            entry_for(&bytes, "../a.patina-plugin"),
            Err(RepoError::Invalid("file"))
        );
        assert!(matches!(
            entry_for(b"not a tar", "files/a.patina-plugin"),
            Err(RepoError::Archive(_))
        ));
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn an_index_reads_back_as_written() {
        let key = TestKey::new(3);
        let (first, _) = entry(&key);
        let second = IndexEntry {
            name: "demo".into(),
            title_de: None,
            description_de: Some("Ein \"Test\" \\ mit Umlauten: äöü".into()),
            rights: Vec::new(),
            network: Vec::new(),
            api: 1,
            ..first.clone()
        };
        let text = index_json(
            "Patina examples",
            1_767_225_600,
            &[first.clone(), second.clone()],
        );
        assert!(text.ends_with("}\n"));
        let index = parse_index(text.as_bytes()).unwrap();
        assert_eq!(index.name, "Patina examples");
        assert_eq!(index.generated, 1_767_225_600);
        assert_eq!(index.entries, vec![first.clone(), second.clone()]);
        assert_eq!(index.skipped, 0);
        // Sorted by name: the same entries in another order give the same bytes.
        assert_eq!(
            index_json("Patina examples", 1_767_225_600, &[second, first]),
            text
        );
        let empty = index_json("Empty", 0, &[]);
        assert!(parse_index(empty.as_bytes()).unwrap().entries.is_empty());
    }

    /// The JSON of one entry with `change` applied to its members.
    fn index_with(change: impl Fn(&mut Object)) -> Vec<u8> {
        let (entry, _) = entry(&TestKey::new(3));
        let text = index_json("R", 5, &[entry]);
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let plugin = value["plugins"][0].as_object_mut().unwrap();
        change(plugin);
        value.to_string().into_bytes()
    }

    #[test]
    fn entries_of_every_known_api_are_listed() {
        for api in 1..=manifest::API {
            let bytes = index_with(|plugin| {
                plugin.insert("api".to_owned(), serde_json::json!(api));
            });
            let index = parse_index(&bytes).unwrap();
            assert_eq!((index.entries.len(), index.skipped), (1, 0), "api {api}");
            assert_eq!(index.entries[0].api, api);
        }
    }

    #[test]
    fn broken_entries_are_skipped_and_counted() {
        use serde_json::json;
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("name", json!("Alarm Feed")),
            ("name", json!(7)),
            ("version", json!("1.0")),
            ("version", json!("1.0.0-rc1")),
            ("title", json!("")),
            ("title", json!("a\u{202e}b")),
            ("title", json!("x".repeat(61))),
            ("title_de", json!(null)),
            ("description", json!("line\nbreak")),
            ("author", json!(" padded ")),
            ("api", json!(0)),
            ("api", json!("2")),
            ("rights", json!(["network", "network"])),
            ("rights", json!("network")),
            ("rights", json!([1])),
            ("network", json!(["alarms.example.com:443"])),
            ("network", json!(["10.0.0.1"])),
            ("network", json!(["a.test", "a.test"])),
            ("min_patina", json!("0.12")),
            ("file", json!("../x.patina-plugin")),
            ("file", json!("https://evil.test/x.patina-plugin")),
            ("file", json!("files/x.zip")),
            ("size", json!(0)),
            ("size", json!(archive::MAX_ARCHIVE + 1)),
            ("size", json!(-1)),
            ("sha256", json!("ABCDEF")),
            ("sha256", json!("A".repeat(64))),
            ("key", json!("not a key")),
        ];
        for (member, value) in cases {
            let bytes = index_with(|plugin| {
                plugin.insert(member.to_owned(), value.clone());
            });
            let index = parse_index(&bytes).unwrap();
            assert_eq!(
                (index.entries.len(), index.skipped),
                (0, 1),
                "{member} = {value}"
            );
        }
        for member in [
            "name",
            "version",
            "title",
            "author",
            "description",
            "api",
            "min_patina",
            "file",
            "size",
            "sha256",
            "key",
        ] {
            let index = parse_index(&index_with(|plugin| {
                plugin.remove(member);
            }))
            .unwrap();
            assert_eq!(index.skipped, 1, "{member} missing");
        }
        // Optional members and unknown ones.
        for member in ["title_de", "description_de", "rights", "network"] {
            let index = parse_index(&index_with(|plugin| {
                plugin.remove(member);
                plugin.insert("from_the_future".into(), json!({"x": [1, 2]}));
            }))
            .unwrap();
            assert_eq!(index.entries.len(), 1, "{member} absent");
        }
        // An unknown right keeps the entry, but it is never installable.
        let index = parse_index(&index_with(|plugin| {
            plugin.insert("rights".into(), json!(["network", "status", "teleport"]));
        }))
        .unwrap();
        let entry = &index.entries[0];
        assert!(entry.unknown_rights);
        assert_eq!(offer(entry, None), Offer::NeedsNewer);
    }

    #[test]
    fn an_api_3_plugin_is_listed_and_a_newer_api_needs_a_newer_patina() {
        let key = TestKey::new(3);
        let bytes = key.plugin(&MANIFEST.replace("api = 2", "api = 3"), &wasm());
        let entry = entry_for(&bytes, "files/alarm-feed-0.2.0.patina-plugin").unwrap();
        let index =
            parse_index(index_json("R", 5, std::slice::from_ref(&entry)).as_bytes()).unwrap();
        assert_eq!((index.entries.len(), index.skipped), (1, 0));
        assert_eq!(index.entries[0].api, 3);
        assert_eq!(offer(&index.entries[0], None), Offer::Install);
        assert_eq!(check_download(&index.entries[0], &bytes), Ok(()));
        // A plugin API this Patina does not know yet: listed, but never installable.
        let index = parse_index(&index_with(|plugin| {
            plugin.insert("api".into(), serde_json::json!(manifest::API + 1));
        }))
        .unwrap();
        assert_eq!(index.entries.len(), 1);
        assert_eq!(offer(&index.entries[0], None), Offer::NeedsNewer);
    }

    #[test]
    fn a_broken_structure_refuses_the_whole_list() {
        let (entry, _) = entry(&TestKey::new(3));
        let good = index_json("R", 5, std::slice::from_ref(&entry));
        assert!(parse_index(good.as_bytes()).is_ok());
        let twice = index_json("R", 5, &[entry.clone(), entry.clone()]);
        assert_eq!(
            parse_index(twice.as_bytes()),
            Err(RepoError::Duplicate("alarm-feed".into()))
        );
        let newer = good.replace("\"format\": 1", "\"format\": 2");
        assert_eq!(
            parse_index(newer.as_bytes()),
            Err(RepoError::NewerFormat(2))
        );
        for (bad, error) in [
            (
                good.replace("\"format\": 1", "\"format\": 0"),
                RepoError::Invalid("format"),
            ),
            (
                good.replace("\"format\": 1,", ""),
                RepoError::Invalid("format"),
            ),
            (
                good.replace("\"name\": \"R\"", "\"name\": \"\""),
                RepoError::Invalid("name"),
            ),
            (
                good.replace("\"generated\": 5", "\"generated\": -5"),
                RepoError::Invalid("generated"),
            ),
            ("[]".to_owned(), RepoError::Invalid("index")),
            (
                "{\"format\": 1, \"name\": \"R\", \"generated\": 1, \"plugins\": {}}".to_owned(),
                RepoError::Invalid("plugins"),
            ),
            (
                "{\"format\": 1, \"name\": \"R\", \"generated\": 1, \"plugins\": [1]}".to_owned(),
                RepoError::Invalid("plugins"),
            ),
        ] {
            assert_eq!(parse_index(bad.as_bytes()), Err(error), "{bad}");
        }
        assert_eq!(parse_index(b"\xff"), Err(RepoError::NotUtf8));
        assert!(matches!(parse_index(b"{"), Err(RepoError::BadJson(_))));
        let huge = vec![b' '; MAX_INDEX as usize + 1];
        assert_eq!(parse_index(&huge), Err(RepoError::TooLarge));
        let many: Vec<IndexEntry> = (0..=MAX_ENTRIES)
            .map(|n| IndexEntry {
                name: format!("p{n}"),
                ..entry.clone()
            })
            .collect();
        assert_eq!(
            parse_index(index_json("R", 1, &many).as_bytes()),
            Err(RepoError::Invalid("plugins"))
        );
        assert_eq!(
            parse_index(index_json("R", 1, &many[..MAX_ENTRIES]).as_bytes())
                .unwrap()
                .entries
                .len(),
            MAX_ENTRIES
        );
    }

    #[test]
    fn a_list_must_be_signed_with_the_pinned_key_for_this_list() {
        let key = TestKey::new(3);
        let other = TestKey::new(4);
        let (entry, _) = entry(&key);
        let text = index_json("R", 100, &[entry]);
        let sig = key.sign(text.as_bytes(), &index_comment(100));
        let index = verify_index(text.as_bytes(), &sig, &key.key_line(), None).unwrap();
        assert_eq!(index.entries.len(), 1);
        assert!(verify_index(text.as_bytes(), &sig, &key.key_line(), Some(100)).is_ok());
        // Another key (the owner changed it, or someone else signed).
        let foreign = other.sign(text.as_bytes(), &index_comment(100));
        assert_eq!(
            verify_index(text.as_bytes(), &foreign, &key.key_line(), None),
            Err(RepoError::KeyChanged)
        );
        assert!(RepoError::KeyChanged.blocks());
        // Tampered list or signature.
        let tampered = text.replace("\"R\"", "\"S\"");
        assert_eq!(
            verify_index(tampered.as_bytes(), &sig, &key.key_line(), None),
            Err(RepoError::BadSignature)
        );
        assert_eq!(
            verify_index(text.as_bytes(), "garbage", &key.key_line(), None),
            Err(RepoError::BadSignature)
        );
        // A signature for another list (another trusted comment).
        let reused = key.sign(text.as_bytes(), &index_comment(99));
        assert_eq!(
            verify_index(text.as_bytes(), &reused, &key.key_line(), None),
            Err(RepoError::BadComment)
        );
        // An older list than the last accepted one.
        assert_eq!(
            verify_index(text.as_bytes(), &sig, &key.key_line(), Some(101)),
            Err(RepoError::Rollback {
                seen: 101,
                got: 100
            })
        );
        assert!(RepoError::Rollback { seen: 1, got: 0 }.blocks());
        assert!(!RepoError::Checksum.blocks());
        // A bad pinned key and oversized input.
        assert_eq!(
            verify_index(text.as_bytes(), &sig, "nope", None),
            Err(RepoError::Invalid("key"))
        );
        let long_sig = "x".repeat(MAX_SIG as usize + 1);
        assert_eq!(
            verify_index(text.as_bytes(), &long_sig, &key.key_line(), None),
            Err(RepoError::TooLarge)
        );
    }

    #[test]
    fn downloads_must_match_their_entry() {
        let key = TestKey::new(3);
        let (entry, bytes) = entry(&key);
        assert_eq!(check_download(&entry, &bytes), Ok(()));
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(check_download(&entry, &longer), Err(RepoError::Size));
        let mut flipped = bytes.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert_eq!(check_download(&entry, &flipped), Err(RepoError::Checksum));
        // A file that matches size and checksum of its entry but breaks another rule.
        let fitted = |bytes: Vec<u8>| IndexEntry {
            size: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
            ..entry.clone()
        };
        let other = TestKey::new(4).plugin(MANIFEST, &wasm());
        assert_eq!(
            check_download(&fitted(other.clone()), &other),
            Err(RepoError::PluginKey)
        );
        let unsigned = archive::write(&[
            (archive::MANIFEST, MANIFEST.as_bytes()),
            (archive::WASM, archive::WASM_MAGIC),
        ]);
        assert_eq!(
            check_download(&fitted(unsigned.clone()), &unsigned),
            Err(RepoError::Unsigned)
        );
        for (from, to, field) in [
            ("version = \"0.2.0\"", "version = \"0.2.1\"", "version"),
            ("title = \"Alarm feed\"", "title = \"Alarm Feed\"", "title"),
            (
                "author = \"Patina examples\"",
                "author = \"Someone\"",
                "author",
            ),
            (
                "description = \"Fetches alarms.\"",
                "description = \"Other.\"",
                "description",
            ),
            (
                "rights = [\"network\", \"status\"]",
                "rights = [\"network\", \"status\", \"pane.send\"]",
                "rights",
            ),
            (
                "hosts = [\"alarms.example.com\"]",
                "hosts = [\"alarms.example.com\", \"b.test\"]",
                "network",
            ),
        ] {
            let changed = key.plugin(&MANIFEST.replace(from, to), &wasm());
            assert_eq!(
                check_download(&fitted(changed.clone()), &changed),
                Err(RepoError::ManifestMismatch(field)),
                "{field}"
            );
        }
        // The rights in another order are the same rights.
        let reordered = key.plugin(
            &MANIFEST.replace("[\"network\", \"status\"]", "[\"status\", \"network\"]"),
            &wasm(),
        );
        assert_eq!(
            check_download(&fitted(reordered.clone()), &reordered),
            Ok(())
        );
        let future = IndexEntry {
            min_patina: "99.0.0".into(),
            ..entry.clone()
        };
        assert_eq!(
            check_download(&future, &bytes),
            Err(RepoError::NeedsPatina("99.0.0".into()))
        );
        assert_eq!(offer(&future, None), Offer::NeedsPatina("99.0.0".into()));
    }

    #[test]
    fn offers_follow_the_versions() {
        let (entry, _) = entry(&TestKey::new(3));
        let at = |version: &str| IndexEntry {
            version: version.into(),
            ..entry.clone()
        };
        assert_eq!(offer(&at("1.0.0"), None), Offer::Install);
        assert_eq!(
            offer(&at("1.0.0"), Some("0.9.9")),
            Offer::Update {
                from: "0.9.9".into()
            }
        );
        assert_eq!(
            offer(&at("1.10.0"), Some("1.9.0")),
            Offer::Update {
                from: "1.9.0".into()
            },
            "numbers, not text"
        );
        assert_eq!(offer(&at("1.0.0"), Some("1.0.0")), Offer::Installed);
        assert_eq!(
            offer(&at("0.9.0"), Some("1.0.0")),
            Offer::Older {
                installed: "1.0.0".into()
            }
        );
        assert_eq!(
            offer(&at("1.0.0"), Some("1.0.0-beta")),
            Offer::Replace {
                from: "1.0.0-beta".into()
            }
        );
        let future = IndexEntry {
            min_patina: "99.0.0".into(),
            ..entry.clone()
        };
        assert_eq!(offer(&future, None), Offer::NeedsPatina("99.0.0".into()));
        let newer_api = IndexEntry {
            api: manifest::API + 1,
            ..entry.clone()
        };
        assert_eq!(offer(&newer_api, Some("0.1.0")), Offer::NeedsNewer);
    }

    #[test]
    fn rights_diff_names_what_an_update_adds_and_drops() {
        let old = manifest::parse(
            "api = 2\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"A\"\ndescription = \"D\"\nrights = [\"hosts\", \"status\"]\nstatus_interval = 60\n",
        )
        .unwrap();
        let new = manifest::parse(
            "api = 2\nname = \"p\"\nversion = \"2.0.0\"\nauthor = \"A\"\ndescription = \"D\"\nrights = [\"hosts\", \"network\", \"channel.read\"]\nreads = [\"other.alarms\"]\n\n[network]\nhosts = [\"a.test\", \"b.test:8443\"]\n\n[secret]\nlabel = \"Token\"\nheader = \"X-Token\"\n",
        )
        .unwrap();
        let diff = rights_diff(&old, &new);
        assert_eq!(diff.added, vec![Right::Network, Right::ChannelRead]);
        assert_eq!(diff.removed, vec![Right::Status]);
        assert_eq!(
            diff.added_hosts,
            vec!["a.test".to_owned(), "b.test:8443".to_owned()]
        );
        assert_eq!(diff.added_reads, vec!["other.alarms".to_owned()]);
        assert_eq!(diff.added_secrets, vec!["Token".to_owned()]);
        assert!(diff.needs_attention() && !diff.is_empty());
        let back = rights_diff(&new, &old);
        assert_eq!(back.added, vec![Right::Status]);
        assert_eq!(back.removed, vec![Right::Network, Right::ChannelRead]);
        assert_eq!(back.removed_hosts.len(), 2);
        assert!(back.added_secrets.is_empty());
        // Only dropping something is not called out, but it is a change.
        let dropped = RightsDiff {
            added: Vec::new(),
            ..back
        };
        assert!(!dropped.needs_attention() && !dropped.is_empty());
        let same = rights_diff(&old, &old);
        assert!(same.is_empty() && same == RightsDiff::default());
    }

    #[test]
    fn rights_diff_names_new_token_fields_and_changed_settings() {
        let base = "api = 2\nname = \"p\"\nversion = \"1.0.0\"\nauthor = \"A\"\ndescription = \"D\"\nrights = [\"network\"]\n\n[network]\nhosts = [\"a.test\"]\n";
        let text = "\n[[setting]]\nkey = \"path\"\ntype = \"text\"\nlabel = \"Path\"\n";
        let number = "\n[[setting]]\nkey = \"path\"\ntype = \"number\"\nlabel = \"Path\"\nmin = 0\nmax = 10\ndefault = 1\n";
        let relabelled = "\n[[setting]]\nkey = \"path\"\ntype = \"text\"\nlabel = \"Where\"\n";
        let token = "\n[[setting]]\nkey = \"token\"\ntype = \"secret\"\nlabel = \"Second token\"\nheader = \"X-Key\"\n";
        let parse = |extra: &str| manifest::parse(&format!("{base}{extra}")).unwrap();
        let plain = parse("");
        let with_text = parse(text);
        let added = rights_diff(&plain, &with_text);
        assert!(added.settings_changed && !added.is_empty());
        assert!(!added.needs_attention(), "a plain field asks for nothing");
        assert!(rights_diff(&with_text, &plain).settings_changed);
        assert!(rights_diff(&with_text, &parse(number)).settings_changed);
        assert!(!rights_diff(&with_text, &parse(relabelled)).settings_changed);
        let with_token = parse(&format!("{text}{token}"));
        let diff = rights_diff(&with_text, &with_token);
        assert_eq!(diff.added_secrets, ["Second token".to_owned()]);
        assert!(diff.needs_attention() && diff.settings_changed);
        let same = rights_diff(&with_token, &with_token);
        assert!(same.is_empty() && same.added_secrets.is_empty());
        assert!(rights_diff(&with_token, &with_text)
            .added_secrets
            .is_empty());
    }

    #[test]
    fn every_error_has_a_one_line_message() {
        let errors = [
            RepoError::BadUrl,
            RepoError::HttpsOnly,
            RepoError::Network("refused\nagain".into()),
            RepoError::Timeout,
            RepoError::Http(404),
            RepoError::Redirect("https://evil.test/\u{202e}x".into()),
            RepoError::TooLarge,
            RepoError::NotUtf8,
            RepoError::BadJson("eof".into()),
            RepoError::NewerFormat(2),
            RepoError::Invalid("plugins"),
            RepoError::Duplicate("a".into()),
            RepoError::KeyChanged,
            RepoError::BadSignature,
            RepoError::BadComment,
            RepoError::Rollback { seen: 2, got: 1 },
            RepoError::KeyMismatch,
            RepoError::Size,
            RepoError::Checksum,
            RepoError::Unsigned,
            RepoError::PluginSignature("bad".into()),
            RepoError::PluginKey,
            RepoError::PluginKeyChanged,
            RepoError::ManifestMismatch("rights"),
            RepoError::Archive("damaged".into()),
            RepoError::Downgrade,
            RepoError::NeedsPatina("1.0.0".into()),
            RepoError::Policy("no".into()),
            RepoError::TooManyRepos,
            RepoError::NameTaken,
            RepoError::UrlTaken,
            RepoError::NotFound,
            RepoError::Io("disk full".into()),
        ];
        for lang in [Lang::En, Lang::De] {
            crate::i18n::set_language(lang);
            for error in &errors {
                let message = error.message();
                assert!(!message.is_empty(), "{error:?}");
                assert!(!message.contains('\n'), "{message}");
                assert!(
                    !message.chars().any(crate::cleantext::is_hidden),
                    "{message:?}"
                );
            }
        }
        crate::i18n::set_language(Lang::En);
        assert!(RepoError::Http(404).message().contains("404"));
    }
}
