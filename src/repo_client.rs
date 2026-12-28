// SPDX-License-Identifier: GPL-3.0-or-later
//! The client of plugin repositories (`plugin::repo` has the format and the checks): fetches the
//! signed lists and plugin files, keeps the lists in a cache, adds and removes the user's
//! repositories. Runs on background threads only; requests happen only when the user asks for
//! them (Fetch, Check, Install or Update) or turned on the daily check.
//!
//! HTTPS only, the system's trusted certificates, no redirects followed (a 3xx is an error that
//! names the new address), no cookies, no compression, timeouts and size limits for every file.
//! Every request is one line in the action log (repository id, what, server, status, size),
//! also one the system policy refused before any request was made.
//!
//! The cache (`<data>/repos/<id>/`) holds the last accepted list with its signature and
//! `state.toml`; it is checked with the pinned key again whenever it is read.

#[cfg(test)]
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Mutex;
use std::time::Duration;

use ureq::tls::RootCerts;

use crate::config::{parse_line, Line, Value};
use crate::i18n::tr;
use crate::plugin::actlog::{self, Outcome, RepoWhat};
use crate::plugin::net::HostEntry;
use crate::plugin::repo::{
    self, Index, IndexEntry, Offer, Probe, RepoDef, RepoError, RepoFile, RepoOrigin, RepoState,
    RepoUrl, RepoView,
};
#[cfg(test)]
use crate::plugin::test_sign::TestKey;
use crate::policy::Policy;
use crate::updater::{tls_config, Timeouts};

/// The name of the user's repository file in Patina's configuration folder.
pub const REPO_FILE: &str = "plugin-repos.toml";
/// A larger repository file is not read.
pub const MAX_REPO_FILE: u64 = 64 << 10;
/// The cache folder (below the data folder): one sub-folder per repository.
const CACHE: &str = "repos";
const STATE: &str = "state.toml";
const MAX_STATE: u64 = 4096;
/// The id the action log uses for the requests of a repository that is being added.
pub const PROBE_ID: &str = "new-repository";

/// Timeouts of a request for a key, a list or a signature.
const SMALL: Timeouts = Timeouts {
    connect: Duration::from_secs(10),
    read: Duration::from_secs(15),
    total: Duration::from_secs(30),
};
/// The whole request for a plugin file may take this long.
const PLUGIN_TOTAL: Duration = Duration::from_secs(120);
const MAX_HEADER: usize = 16 << 10;

/// The answer to a request: its status, its body (only for 200) and, for a 3xx, where it points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Got {
    pub status: u16,
    pub body: Vec<u8>,
    pub location: Option<String>,
}

/// The network as the client sees it (the tests put files in memory or on a local server).
pub trait RepoNet: Send + Sync {
    /// A GET of `url` that may take `total` in all; a body over `limit` bytes is `TooLarge`.
    fn get(&self, url: &str, limit: u64, total: Duration) -> Result<Got, RepoError>;
}

/// The HTTPS client for repositories.
pub struct HttpsRepoNet {
    agent: ureq::Agent,
}

impl HttpsRepoNet {
    /// The system's trusted certificates and the proxy of the environment. Reads the CA bundle:
    /// not on the UI thread.
    pub fn new() -> Self {
        let roots = crate::plugin_net::system_roots().unwrap_or(RootCerts::WebPki);
        Self::build(
            roots,
            ureq::Proxy::try_from_env(),
            ureq::config::IpFamily::Any,
        )
    }

    /// A client that trusts only `ca` (DER), uses no proxy and IPv4 only (the local test server).
    #[cfg(test)]
    pub fn for_tests(ca: &[u8]) -> Self {
        let roots = RootCerts::new_with_certs(&[ureq::tls::Certificate::from_der(ca).to_owned()]);
        Self::build(roots, None, ureq::config::IpFamily::Ipv4Only)
    }

    fn build(roots: RootCerts, proxy: Option<ureq::Proxy>, family: ureq::config::IpFamily) -> Self {
        let builder = ureq::Agent::config_builder()
            .tls_config(tls_config(roots))
            .https_only(true)
            .ip_family(family)
            .proxy(proxy)
            .max_redirects(0)
            .save_redirect_history(false)
            .http_status_as_error(false)
            .max_response_header_size(MAX_HEADER);
        let timeouts = Timeouts {
            total: PLUGIN_TOTAL,
            ..SMALL
        };
        let agent = timeouts
            .apply(builder)
            .user_agent(format!("patina/{} plugin-repo", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }
}

/// What a failed request means for the user.
fn net_error(error: &ureq::Error) -> RepoError {
    match error {
        ureq::Error::Timeout(_) => RepoError::Timeout,
        ureq::Error::Io(inner) if inner.kind() == io::ErrorKind::TimedOut => RepoError::Timeout,
        ureq::Error::RequireHttpsOnly(_) => RepoError::HttpsOnly,
        ureq::Error::BodyExceedsLimit(_) | ureq::Error::LargeResponseHeader(..) => {
            RepoError::TooLarge
        }
        other => RepoError::Network(other.to_string()),
    }
}

impl RepoNet for HttpsRepoNet {
    fn get(&self, url: &str, limit: u64, total: Duration) -> Result<Got, RepoError> {
        let mut response = self
            .agent
            .get(url)
            .config()
            .timeout_global(Some(total))
            .build()
            .call()
            .map_err(|error| net_error(&error))?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = if status == 200 {
            response
                .body_mut()
                .with_config()
                .limit(limit)
                .read_to_vec()
                .map_err(|error| net_error(&error))?
        } else {
            Vec::new()
        };
        Ok(Got {
            status,
            body,
            location,
        })
    }
}

/// Files in memory by their full address (`files`), and the addresses asked for (`seen`) with
/// the time each request was given (`totals`).
#[cfg(test)]
#[derive(Default)]
pub struct MemoryRepoNet {
    pub files: Mutex<BTreeMap<String, (u16, Vec<u8>)>>,
    pub seen: Mutex<Vec<String>>,
    pub totals: Mutex<Vec<Duration>>,
}

#[cfg(test)]
impl MemoryRepoNet {
    /// Serves the files of [`test_repo`] below `base` (a repository address ending with `/`).
    pub fn serve(&self, base: &str, files: &BTreeMap<String, Vec<u8>>) {
        let mut served = self.files.lock().unwrap();
        for (rel, body) in files {
            served.insert(format!("{base}{rel}"), (200, body.clone()));
        }
    }
}

#[cfg(test)]
impl RepoNet for MemoryRepoNet {
    fn get(&self, url: &str, limit: u64, total: Duration) -> Result<Got, RepoError> {
        self.seen.lock().unwrap().push(url.to_owned());
        self.totals.lock().unwrap().push(total);
        let file = self.files.lock().unwrap().get(url).cloned();
        let Some((status, body)) = file else {
            return Ok(Got {
                status: 404,
                body: Vec::new(),
                location: None,
            });
        };
        if (300..400).contains(&status) {
            return Ok(Got {
                status,
                body: Vec::new(),
                location: Some(String::from_utf8_lossy(&body).into_owned()),
            });
        }
        if status != 200 {
            return Ok(Got {
                status,
                body: Vec::new(),
                location: None,
            });
        }
        if body.len() as u64 > limit {
            return Err(RepoError::TooLarge);
        }
        Ok(Got {
            status,
            body,
            location: None,
        })
    }
}

/// The files of a repository signed with `key`, by their path below the repository: the key
/// file, the list (named `name`, made at `generated`) and its signature, and one signed plugin
/// file per (manifest, module), at `files/<name>-<version>.patina-plugin`.
#[cfg(test)]
pub fn test_repo(
    key: &TestKey,
    name: &str,
    generated: u64,
    plugins: &[(&str, &[u8])],
) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut entries = Vec::new();
    for (manifest, wasm) in plugins {
        let bytes = key.plugin(manifest, wasm);
        let parsed = crate::plugin::manifest::parse(manifest).expect("a valid test manifest");
        let rel = format!("files/{}-{}.patina-plugin", parsed.name, parsed.version);
        entries.push(repo::entry_for(&bytes, &rel).expect("a valid test plugin"));
        files.insert(rel, bytes);
    }
    let index = repo::index_json(name, generated, &entries);
    let sig = key.sign(index.as_bytes(), &repo::index_comment(generated));
    files.insert(repo::INDEX.to_owned(), index.into_bytes());
    files.insert(repo::INDEX_SIG.to_owned(), sig.into_bytes());
    files.insert(repo::KEY_FILE.to_owned(), key.pub_file().into_bytes());
    files
}

/// What the client works with.
pub struct Ctx<'a> {
    pub net: &'a dyn RepoNet,
    /// Patina's data folder (the cache is in `repos/`, the remembered plugin keys next to it).
    pub data_dir: &'a Path,
    pub log: Option<&'a actlog::Shared>,
    pub policy: &'a Policy,
    /// Unix seconds.
    pub now: u64,
}

impl Ctx<'_> {
    fn record(
        &self,
        repo: &str,
        what: RepoWhat,
        host: &HostEntry,
        status: Option<u16>,
        bytes: u64,
        outcome: Outcome,
    ) {
        if let Some(log) = self.log {
            actlog::record_repo(log, repo, what, host, status, bytes, outcome);
        }
    }

    /// A GET of the repository file `rel` (logged): the body of a 200, else the error.
    fn fetch(
        &self,
        repo: &str,
        url: &RepoUrl,
        what: RepoWhat,
        rel: &str,
        limit: u64,
    ) -> Result<Vec<u8>, RepoError> {
        let host = url.host();
        let address = url.join(rel).ok_or(RepoError::Invalid("file"))?;
        // A plugin file may take longer than a key, a list or a signature (whatever its size).
        let total = if what == RepoWhat::Plugin {
            PLUGIN_TOTAL
        } else {
            SMALL.total
        };
        let got = self.net.get(&address, limit, total);
        let (status, bytes, outcome) = match &got {
            Ok(got) if got.status == 200 => (Some(200), got.body.len() as u64, Outcome::Ok),
            Ok(got) => (Some(got.status), 0, Outcome::Failed),
            Err(_) => (None, 0, Outcome::Failed),
        };
        self.record(repo, what, &host, status, bytes, outcome);
        let got = got?;
        match got.status {
            200 => Ok(got.body),
            300..=399 => Err(RepoError::Redirect(got.location.unwrap_or_default())),
            status => Err(RepoError::Http(status)),
        }
    }

    /// The policy's verdict on `repo` right now; a refusal is logged (no request is made).
    fn allowed(&self, view: &RepoView, what: RepoWhat) -> Result<(), RepoError> {
        let def = &view.def;
        let verdict = match &view.blocked {
            Some(reason) => Err(reason.clone()),
            None => self
                .policy
                .check_repo(def.origin, def.url.as_str(), &def.key),
        };
        verdict.map_err(|reason| {
            self.record(&def.id, what, &def.url.host(), None, 0, Outcome::Refused);
            RepoError::Policy(reason)
        })
    }
}

// ---------------------------------------------------------------------------
// The repository file
// ---------------------------------------------------------------------------

/// `$XDG_CONFIG_HOME/patina/plugin-repos.toml`; `None` in tests (they pass their own paths).
pub fn repo_file_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::envpath::config_home_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
    .map(|base| base.join("patina").join(REPO_FILE))
}

/// The user's repositories; defaults when the file is missing or unreadable.
pub fn read_repo_file(path: &Path) -> RepoFile {
    match crate::config::read_bounded(path, MAX_REPO_FILE) {
        Ok(Some(text)) => repo::parse_repo_file(&text),
        _ => RepoFile::default(),
    }
}

/// Writes the user's repositories (mode 600, atomically).
pub fn write_repo_file(path: &Path, file: &RepoFile) -> io::Result<()> {
    let text = repo::serialize_repo_file(file);
    crate::formats::backup_before_rewrite(path, crate::formats::Kind::PluginRepos, MAX_REPO_FILE)?;
    crate::config::write_atomic(path, |out| out.write_all(text.as_bytes()))
}

/// Adds a repository of the user's (after a successful [`probe`]); its id.
pub fn add_repo(
    file: &mut RepoFile,
    name: &str,
    url: &RepoUrl,
    key: &str,
    policy: &Policy,
    now: u64,
) -> Result<String, RepoError> {
    let name = name.trim();
    let key = key.trim();
    policy
        .check_repo(RepoOrigin::User, url.as_str(), key)
        .map_err(RepoError::Policy)?;
    if !repo::one_line(name, repo::MAX_REPO_NAME) {
        return Err(RepoError::Invalid("name"));
    }
    if !repo::key_ok(key) {
        return Err(RepoError::Invalid("key"));
    }
    if file.repos.len() >= repo::MAX_USER_REPOS {
        return Err(RepoError::TooManyRepos);
    }
    if file
        .repos
        .iter()
        .any(|other| other.name.to_lowercase() == name.to_lowercase())
    {
        return Err(RepoError::NameTaken);
    }
    let taken_url = url.as_str() == repo::OFFICIAL_URL
        || file.repos.iter().any(|other| other.url == *url)
        || policy.repos.repos.iter().any(|set| set.url == url.as_str());
    if taken_url {
        return Err(RepoError::UrlTaken);
    }
    let ids: Vec<&str> = file.repos.iter().map(|other| other.id.as_str()).collect();
    let id = repo::new_id(name, &ids);
    file.repos.push(RepoDef {
        id: id.clone(),
        name: name.to_owned(),
        url: url.clone(),
        key: key.to_owned(),
        origin: RepoOrigin::User,
        enabled: true,
        added: now,
    });
    Ok(id)
}

/// Removes a repository of the user's and its cache. The official repository and those of the
/// system policy cannot be removed (`NotFound`).
pub fn remove_repo(file: &mut RepoFile, data_dir: &Path, id: &str) -> Result<(), RepoError> {
    let at = file
        .repos
        .iter()
        .position(|repo| repo.id == id)
        .ok_or(RepoError::NotFound)?;
    if let Some(dir) = cache_dir(data_dir, id) {
        // Never follows a link; a missing folder is fine.
        if let Err(error) = fs::remove_dir_all(&dir) {
            if error.kind() != io::ErrorKind::NotFound {
                return Err(RepoError::Io(error.to_string()));
            }
        }
    }
    file.repos.remove(at);
    Ok(())
}

// ---------------------------------------------------------------------------
// The cache
// ---------------------------------------------------------------------------

/// `<data>/repos/<id>/` for a valid id.
fn cache_dir(data_dir: &Path, id: &str) -> Option<PathBuf> {
    crate::plugin::valid_name(id).then(|| data_dir.join(CACHE).join(id))
}

/// `state.toml` of a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct State {
    /// The address and the key of the repository the cache belongs to: a cache of another
    /// repository under the same id (removed and added again, a policy repository with a new key
    /// or address, a new built-in key) is not used.
    url: Option<String>,
    key: Option<String>,
    /// When the cached list was fetched.
    fetched: u64,
    /// The `generated` of the last accepted list.
    generated: Option<u64>,
    /// The last fetch found a danger (another key, a bad signature, an older list): the cache
    /// is not used until a fetch succeeds again.
    blocked: Option<RepoError>,
}

fn parse_state(text: &str) -> State {
    let mut state = State::default();
    let mut blocked: Option<String> = None;
    let mut got: Option<u64> = None;
    for line in text.lines() {
        let Some(Line::Pair(key, value)) = parse_line(line) else {
            continue;
        };
        match (key.as_str(), value) {
            ("url", Value::Str(url)) => state.url = Some(url),
            ("key", Value::Str(key)) => state.key = Some(key),
            ("fetched", Value::Int(at)) => state.fetched = u64::try_from(at).unwrap_or(0),
            ("generated", Value::Int(at)) => state.generated = u64::try_from(at).ok(),
            ("blocked", Value::Str(what)) => blocked = Some(what),
            ("blocked_got", Value::Int(at)) => got = u64::try_from(at).ok(),
            _ => {}
        }
    }
    state.blocked = match blocked.as_deref() {
        None => None,
        Some("key-changed") => Some(RepoError::KeyChanged),
        Some("rollback") => Some(RepoError::Rollback {
            seen: state.generated.unwrap_or(0),
            got: got.unwrap_or(0),
        }),
        // Anything else that is there means a danger as well.
        Some(_) => Some(RepoError::BadSignature),
    };
    state
}

fn serialize_state(state: &State) -> String {
    let mut out = crate::formats::header_with_version(
        "# Plugin repository state (Patina). Rewritten by every fetch.\n",
        crate::formats::Kind::RepoState,
    );
    if let Some(url) = &state.url {
        out += &format!("url = {}\n", crate::config::quote(url));
    }
    if let Some(key) = &state.key {
        out += &format!("key = {}\n", crate::config::quote(key));
    }
    out += &format!("fetched = {}\n", state.fetched);
    if let Some(generated) = state.generated {
        out += &format!("generated = {generated}\n");
    }
    match &state.blocked {
        None => {}
        Some(RepoError::KeyChanged) => out += "blocked = \"key-changed\"\n",
        Some(RepoError::Rollback { got, .. }) => {
            out += "blocked = \"rollback\"\n";
            out += &format!("blocked_got = {got}\n");
        }
        Some(_) => out += "blocked = \"bad-signature\"\n",
    }
    out
}

/// A cache file: a regular file (never through a link) of at most `limit` bytes; `None` if it
/// is not there.
fn read_cache(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let opened = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | crate::logging::NO_FOLLOW)
        .open(path);
    let file = match opened {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other(tr("not a regular file")));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other(tr("the file is too large")));
    }
    Ok(Some(bytes))
}

fn read_state(dir: &Path) -> State {
    match read_cache(&dir.join(STATE), MAX_STATE) {
        Ok(Some(bytes)) => parse_state(&String::from_utf8_lossy(&bytes)),
        _ => State::default(),
    }
}

/// The state of the cache of `def`, if the cache is `def`'s (written for its address and key);
/// `None`: no usable cache.
fn read_state_for(dir: &Path, def: &RepoDef) -> Option<State> {
    let state = read_state(dir);
    (state.url.as_deref() == Some(def.url.as_str()) && state.key.as_deref() == Some(&def.key))
        .then_some(state)
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<(), RepoError> {
    crate::config::write_atomic(path, |out| out.write_all(bytes))
        .map_err(|error| RepoError::Io(error.to_string()))
}

/// The cached list of a repository, checked with its pinned key.
fn cached_index(dir: &Path, key: &str, state: &State) -> Result<Option<Index>, RepoError> {
    let read = |name: &str, limit: u64| {
        read_cache(&dir.join(name), limit).map_err(|error| RepoError::Io(error.to_string()))
    };
    let (Some(index), Some(sig)) = (
        read(repo::INDEX, repo::MAX_INDEX)?,
        read(repo::INDEX_SIG, repo::MAX_SIG)?,
    ) else {
        return Ok(None);
    };
    let sig = String::from_utf8(sig).map_err(|_| RepoError::BadSignature)?;
    repo::verify_index(&index, &sig, key, state.generated).map(Some)
}

/// What the cache holds for every repository, without any request: the state for the settings
/// page and the list (only if it is still valid with the pinned key and nothing blocks it).
pub fn load_cached(data_dir: &Path, repos: &[RepoView]) -> Vec<(String, RepoState, Option<Index>)> {
    repos
        .iter()
        .map(|view| {
            let id = view.def.id.clone();
            if let Some(reason) = &view.blocked {
                return (id, RepoState::Blocked(reason.clone()), None);
            }
            let Some(dir) = cache_dir(data_dir, &id) else {
                return (id, RepoState::NotFetched, None);
            };
            let Some(state) = read_state_for(&dir, &view.def) else {
                return (id, RepoState::NotFetched, None);
            };
            if let Some(danger) = state.blocked.clone() {
                return (id, RepoState::Failed(danger), None);
            }
            match cached_index(&dir, &view.def.key, &state) {
                Ok(Some(index)) => (
                    id,
                    RepoState::Fetched {
                        at: state.fetched,
                        plugins: index.entries.len(),
                        skipped: index.skipped,
                    },
                    Some(index),
                ),
                Ok(None) => (id, RepoState::NotFetched, None),
                Err(error) => (id, RepoState::Failed(error), None),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// The "Check" of a new repository: its key (which must be `expected_key` if the user typed
/// one), its list and the list's signature. Nothing is stored.
pub fn probe(ctx: &Ctx, url: &RepoUrl, expected_key: Option<&str>) -> Result<Probe, RepoError> {
    let refuse = |reason: String| {
        ctx.record(
            PROBE_ID,
            RepoWhat::Key,
            &url.host(),
            None,
            0,
            Outcome::Refused,
        );
        RepoError::Policy(reason)
    };
    if !ctx.policy.user_repos_allowed() {
        let reason = ctx
            .policy
            .check_repo(RepoOrigin::User, url.as_str(), "")
            .err()
            .unwrap_or_default();
        return Err(refuse(reason));
    }
    let file = ctx.fetch(
        PROBE_ID,
        url,
        RepoWhat::Key,
        repo::KEY_FILE,
        repo::MAX_KEY_FILE,
    )?;
    let text = String::from_utf8(file).map_err(|_| RepoError::Invalid("key"))?;
    let key = crate::plugin::trust::key_line(&text).map_err(|_| RepoError::Invalid("key"))?;
    if !repo::key_ok(&key) {
        return Err(RepoError::Invalid("key"));
    }
    if expected_key.is_some_and(|expected| expected.trim() != key) {
        return Err(RepoError::KeyMismatch);
    }
    if let Err(reason) = ctx.policy.check_repo(RepoOrigin::User, url.as_str(), &key) {
        return Err(refuse(reason));
    }
    let index = ctx.fetch(PROBE_ID, url, RepoWhat::Index, repo::INDEX, repo::MAX_INDEX)?;
    let sig = ctx.fetch(
        PROBE_ID,
        url,
        RepoWhat::Signature,
        repo::INDEX_SIG,
        repo::MAX_SIG,
    )?;
    let sig = String::from_utf8(sig).map_err(|_| RepoError::BadSignature)?;
    let index = repo::verify_index(&index, &sig, &key, None)?;
    Ok(Probe {
        key,
        name: index.name,
        plugins: index.entries.len(),
    })
}

/// Fetches the list of one repository and keeps it in the cache if it is valid.
///
/// A cache of another repository under the same id is not used (it starts afresh). A list
/// whose signature does not match is fetched once more (a cache between may have served a new
/// list with an old signature); if it still does not match, the fetch fails, but only another
/// key and an older list are kept as a danger until a fetch succeeds.
fn fetch_one(ctx: &Ctx, def: &RepoDef) -> Result<Index, RepoError> {
    let dir = cache_dir(ctx.data_dir, &def.id).ok_or(RepoError::Invalid("id"))?;
    let state = read_state_for(&dir, def).unwrap_or_default();
    let mut tries = 0;
    let (index, sig, checked) = loop {
        tries += 1;
        let index = ctx.fetch(
            &def.id,
            &def.url,
            RepoWhat::Index,
            repo::INDEX,
            repo::MAX_INDEX,
        )?;
        let sig = ctx.fetch(
            &def.id,
            &def.url,
            RepoWhat::Signature,
            repo::INDEX_SIG,
            repo::MAX_SIG,
        )?;
        let checked = String::from_utf8(sig.clone())
            .map_err(|_| RepoError::BadSignature)
            .and_then(|text| repo::verify_index(&index, &text, &def.key, state.generated));
        if tries < 2 && matches!(checked, Err(RepoError::BadSignature)) {
            continue;
        }
        break (index, sig, checked);
    };
    match checked {
        Ok(list) => {
            write_file(&dir.join(repo::INDEX), &index)?;
            write_file(&dir.join(repo::INDEX_SIG), &sig)?;
            let fresh = State {
                url: Some(def.url.as_str().to_owned()),
                key: Some(def.key.clone()),
                fetched: ctx.now,
                generated: Some(list.generated),
                blocked: None,
            };
            write_file(&dir.join(STATE), serialize_state(&fresh).as_bytes())?;
            Ok(list)
        }
        Err(error) => {
            if matches!(error, RepoError::KeyChanged | RepoError::Rollback { .. }) {
                // The cached list stays as it was, but is not used until a fetch succeeds.
                let blocked = State {
                    url: Some(def.url.as_str().to_owned()),
                    key: Some(def.key.clone()),
                    blocked: Some(error.clone()),
                    ..state
                };
                let _ = write_file(&dir.join(STATE), serialize_state(&blocked).as_bytes());
            }
            Err(error)
        }
    }
}

/// Fetches the lists of the enabled repositories, one after the other. A repository the system
/// policy does not allow is refused without a request.
pub fn fetch_all(ctx: &Ctx, repos: &[RepoView]) -> Vec<(String, Result<Index, RepoError>)> {
    repos
        .iter()
        .filter(|view| view.def.enabled)
        .map(|view| {
            let result = ctx
                .allowed(view, RepoWhat::Index)
                .and_then(|()| fetch_one(ctx, &view.def));
            (view.def.id.clone(), result)
        })
        .collect()
}

/// Downloads a plugin file of `repo` and checks it against its entry (size, checksum,
/// signature, key, manifest). Refused before any request: a repository or plugin the system
/// policy does not allow, an older version than `installed_version`, a plugin this Patina
/// cannot run, a signing key other than the one remembered for the plugin (without a remembered
/// one: `installed_key`, the installed version's). Nothing is written.
pub fn download(
    ctx: &Ctx,
    repo: &RepoView,
    entry: &IndexEntry,
    installed_version: Option<&str>,
    installed_key: Option<&str>,
) -> Result<Vec<u8>, RepoError> {
    ctx.allowed(repo, RepoWhat::Plugin)?;
    if let Err(reason) = ctx.policy.check_plugin(&entry.name, Some(&entry.key)) {
        ctx.record(
            &repo.def.id,
            RepoWhat::Plugin,
            &repo.def.url.host(),
            None,
            0,
            Outcome::Refused,
        );
        return Err(RepoError::Policy(reason));
    }
    match repo::offer(entry, installed_version) {
        Offer::Older { .. } => return Err(RepoError::Downgrade),
        Offer::NeedsPatina(version) => return Err(RepoError::NeedsPatina(version)),
        Offer::NeedsNewer => {
            return Err(RepoError::Policy(
                tr("This plugin needs a newer version of Patina.").to_owned(),
            ))
        }
        Offer::Install | Offer::Update { .. } | Offer::Replace { .. } | Offer::Installed => {}
    }
    let keys = crate::plugin::install::read_keys(ctx.data_dir)
        .map_err(|error| RepoError::Io(error.to_string()))?;
    if keys
        .get(&entry.name)
        .or(installed_key)
        .is_some_and(|known| known != entry.key)
    {
        return Err(RepoError::PluginKeyChanged);
    }
    let bytes = ctx.fetch(
        &repo.def.id,
        &repo.def.url,
        RepoWhat::Plugin,
        &entry.file,
        entry.size,
    )?;
    repo::check_download(entry, &bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::plugin::actlog::ActionLog;
    use crate::plugin::archive;
    use crate::policy::{PluginAccess, PolicyRepo, RepoPolicy};
    use crate::test_dir::TempDir;
    use crate::test_https::{Leaf, Server};

    const NOW: u64 = 1_767_225_600;
    const V1: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"1.0.0\"\ntitle = \"Alarm feed\"\nauthor = \"Patina examples\"\ndescription = \"Fetches alarms.\"\nrights = [\"hosts\", \"status\"]\nstatus_interval = 60\n";
    const V2: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"2.0.0\"\ntitle = \"Alarm feed\"\nauthor = \"Patina examples\"\ndescription = \"Fetches alarms.\"\nrights = [\"hosts\", \"status\", \"network\"]\nstatus_interval = 60\n\n[network]\nhosts = [\"alarms.example.com\"]\n";

    fn wasm() -> Vec<u8> {
        archive::WASM_MAGIC.to_vec()
    }

    fn base(server: &Server, folder: &str) -> String {
        format!("https://localhost:{}/{folder}/", server.port())
    }

    fn serve(server: &Server, folder: &str, files: &BTreeMap<String, Vec<u8>>) {
        for (rel, body) in files {
            server.set_file(&format!("/{folder}/{rel}"), 200, body.clone());
        }
    }

    fn view(id: &str, url: &str, key: &str, origin: RepoOrigin) -> RepoView {
        RepoView {
            def: RepoDef {
                id: id.into(),
                name: id.into(),
                url: RepoUrl::parse(url).unwrap(),
                key: key.into(),
                origin,
                enabled: true,
                added: 0,
            },
            blocked: None,
        }
    }

    fn ctx<'a>(
        net: &'a dyn RepoNet,
        dir: &'a TempDir,
        log: &'a actlog::Shared,
        policy: &'a Policy,
    ) -> Ctx<'a> {
        Ctx {
            net,
            data_dir: dir.path(),
            log: Some(log),
            policy,
            now: NOW,
        }
    }

    /// The repository lines of the log: (repository, what, status, bytes, outcome).
    fn logged(log: &actlog::Shared) -> Vec<(String, RepoWhat, Option<u16>, u32, Outcome)> {
        log.lock()
            .unwrap()
            .entries()
            .filter_map(|entry| {
                let net = entry.net.as_ref()?;
                Some((
                    entry.plugin.clone(),
                    entry.repo?,
                    net.status,
                    net.bytes,
                    entry.outcome,
                ))
            })
            .collect()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_good_repository_is_checked_fetched_and_cached() {
        let key = TestKey::new(7);
        let files = test_repo(&key, "Team plugins", 100, &[(V1, &wasm())]);
        let server = Server::start(Leaf::Trusted);
        serve(&server, "repo", &files);
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let url = RepoUrl::parse(&base(&server, "repo")).unwrap();
        let found = probe(&ctx, &url, None).unwrap();
        assert_eq!(
            found,
            Probe {
                key: key.key_line(),
                name: "Team plugins".into(),
                plugins: 1,
            }
        );
        let paths: Vec<String> = server.seen().iter().map(|seen| seen.path.clone()).collect();
        assert_eq!(
            paths,
            [
                "/repo/minisign.pub",
                "/repo/index.json",
                "/repo/index.json.minisig"
            ]
        );
        assert!(server
            .seen()
            .iter()
            .all(|seen| seen.method == "GET" && seen.body.is_empty()));
        assert_eq!(
            probe(&ctx, &url, Some(&TestKey::new(8).key_line())),
            Err(RepoError::KeyMismatch)
        );
        // Added, fetched and cached.
        let mut file = RepoFile::default();
        let id = add_repo(&mut file, " Team plugins ", &url, &found.key, &policy, NOW).unwrap();
        assert_eq!(id, "team-plugins");
        assert_eq!(file.repos[0].name, "Team plugins");
        assert_eq!(file.repos[0].added, NOW);
        let views = [RepoView {
            def: file.repos[0].clone(),
            blocked: None,
        }];
        let fetched = fetch_all(&ctx, &views);
        assert_eq!(fetched.len(), 1);
        let index = fetched[0].1.as_ref().unwrap();
        assert_eq!(fetched[0].0, "team-plugins");
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].name, "alarm-feed");
        let lines: Vec<_> = logged(&log)
            .into_iter()
            .filter(|line| line.0 == "team-plugins")
            .collect();
        assert_eq!(
            lines,
            [
                (
                    "team-plugins".to_owned(),
                    RepoWhat::Index,
                    Some(200),
                    files[repo::INDEX].len() as u32,
                    Outcome::Ok
                ),
                (
                    "team-plugins".to_owned(),
                    RepoWhat::Signature,
                    Some(200),
                    files[repo::INDEX_SIG].len() as u32,
                    Outcome::Ok
                ),
            ]
        );
        assert!(logged(&log).iter().any(|line| line.0 == PROBE_ID));
        let cache = dir.path().join("repos").join("team-plugins");
        for name in [repo::INDEX, repo::INDEX_SIG, STATE] {
            assert_eq!(mode(&cache.join(name)), 0o600, "{name}");
        }
        assert_eq!(mode(&cache), 0o700);
        assert_eq!(
            fs::read(cache.join(repo::INDEX)).unwrap(),
            files[repo::INDEX]
        );
        // Read back without any request, checked again.
        let requests = server.seen().len();
        let cached = load_cached(dir.path(), &views);
        assert_eq!(
            cached[0].1,
            RepoState::Fetched {
                at: NOW,
                plugins: 1,
                skipped: 0
            }
        );
        assert_eq!(cached[0].2.as_ref(), Some(index));
        assert_eq!(server.seen().len(), requests);
        // A cache changed on the disk is not used.
        fs::write(cache.join(repo::INDEX), b"{\"format\": 1}").unwrap();
        let cached = load_cached(dir.path(), &views);
        assert_eq!(cached[0].1, RepoState::Failed(RepoError::BadSignature));
        assert!(cached[0].2.is_none());
        // Downloaded: the bytes of the file, nothing written.
        let entry = &index.entries[0];
        let bytes = download(&ctx, &views[0], entry, None, None).unwrap();
        assert_eq!(bytes, files[&entry.file]);
        assert!(!dir.path().join("plugins").exists());
        // Without a remembered key, the installed version's key decides: another one is refused.
        let other_key = TestKey::new(9).key_line();
        assert_eq!(
            download(&ctx, &views[0], entry, Some("0.0.1"), Some(&other_key)),
            Err(RepoError::PluginKeyChanged)
        );
        assert!(download(&ctx, &views[0], entry, Some("0.0.1"), Some(&entry.key)).is_ok());
        // Never fetched: nothing to show.
        let other = view(
            "other",
            &base(&server, "other"),
            &key.key_line(),
            RepoOrigin::User,
        );
        assert_eq!(
            load_cached(dir.path(), &[other])[0].1,
            RepoState::NotFetched
        );
        // Removed with its cache.
        remove_repo(&mut file, dir.path(), "team-plugins").unwrap();
        assert!(file.repos.is_empty() && !cache.exists());
        assert_eq!(
            remove_repo(&mut file, dir.path(), "team-plugins"),
            Err(RepoError::NotFound)
        );
    }

    #[test]
    fn a_cache_is_used_only_for_its_address_and_key_and_a_bad_signature_is_asked_again() {
        let key = TestKey::new(7);
        let net = MemoryRepoNet::default();
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let base = "https://plugins.test/team/";
        net.serve(base, &test_repo(&key, "Team", 100, &[(V1, &wasm())]));
        let team = view("team", base, &key.key_line(), RepoOrigin::User);
        let index = fetch_all(&ctx, std::slice::from_ref(&team))
            .remove(0)
            .1
            .unwrap();
        // A list and a signature get the short timeout, a plugin file the long one.
        assert_eq!(*net.totals.lock().unwrap(), [SMALL.total, SMALL.total]);
        assert!(download(&ctx, &team, &index.entries[0], None, None).is_ok());
        assert_eq!(net.totals.lock().unwrap().last(), Some(&PLUGIN_TOTAL));
        let cached = |view: &RepoView| load_cached(dir.path(), std::slice::from_ref(view));
        assert!(matches!(cached(&team)[0].1, RepoState::Fetched { .. }));
        // The same id with another key or at another address (removed and added again, a
        // policy repository that changed): the cache is not theirs.
        let rekeyed = view("team", base, &TestKey::new(8).key_line(), RepoOrigin::User);
        assert_eq!(cached(&rekeyed)[0].1, RepoState::NotFetched);
        assert!(cached(&rekeyed)[0].2.is_none());
        let mirror = "https://mirror.test/team/";
        let moved = view("team", mirror, &key.key_line(), RepoOrigin::User);
        assert_eq!(cached(&moved)[0].1, RepoState::NotFetched);
        // Its first fetch starts afresh: an older list there is no rollback.
        net.serve(mirror, &test_repo(&key, "Team", 50, &[(V1, &wasm())]));
        assert!(fetch_all(&ctx, std::slice::from_ref(&moved))[0].1.is_ok());
        assert!(matches!(cached(&moved)[0].1, RepoState::Fetched { .. }));
        assert_eq!(cached(&team)[0].1, RepoState::NotFetched);
        assert!(fetch_all(&ctx, std::slice::from_ref(&team))[0].1.is_ok());
        // A new list with the old signature (a cache between): asked once more, then a failure
        // that is not kept; the last good list is used after a restart.
        let newer = test_repo(&key, "Team", 200, &[(V2, &wasm())]);
        net.files.lock().unwrap().insert(
            format!("{base}{}", repo::INDEX),
            (200, newer[repo::INDEX].clone()),
        );
        net.seen.lock().unwrap().clear();
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&team))[0].1,
            Err(RepoError::BadSignature)
        );
        assert_eq!(
            net.seen.lock().unwrap().len(),
            4,
            "index and signature twice"
        );
        assert!(matches!(
            cached(&team)[0].1,
            RepoState::Fetched { plugins: 1, .. }
        ));
        // A matching pair is accepted.
        net.serve(base, &newer);
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&team))[0]
                .1
                .as_ref()
                .map(|index| index.generated),
            Ok(200)
        );
        // Another key is kept as a danger.
        net.serve(
            base,
            &test_repo(&TestKey::new(9), "Team", 300, &[(V2, &wasm())]),
        );
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&team))[0].1,
            Err(RepoError::KeyChanged)
        );
        assert_eq!(cached(&team)[0].1, RepoState::Failed(RepoError::KeyChanged));
    }

    #[test]
    fn a_list_signed_with_another_key_blocks_the_repository() {
        let key = TestKey::new(7);
        let server = Server::start(Leaf::Trusted);
        serve(
            &server,
            "repo",
            &test_repo(&key, "Team", 100, &[(V1, &wasm())]),
        );
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        assert!(fetch_all(&ctx, std::slice::from_ref(&mine))[0].1.is_ok());
        let cache = dir.path().join("repos").join("mine");
        let before = fs::read(cache.join(repo::INDEX)).unwrap();
        // The server now has a list signed with key B (also a newer one).
        let other = TestKey::new(8);
        serve(
            &server,
            "repo",
            &test_repo(&other, "Team", 200, &[(V2, &wasm())]),
        );
        let fetched = fetch_all(&ctx, std::slice::from_ref(&mine));
        assert_eq!(fetched[0].1, Err(RepoError::KeyChanged));
        assert_eq!(fs::read(cache.join(repo::INDEX)).unwrap(), before);
        // Not offered any more, also after a restart.
        let cached = load_cached(dir.path(), std::slice::from_ref(&mine));
        assert_eq!(cached[0].1, RepoState::Failed(RepoError::KeyChanged));
        assert!(cached[0].2.is_none());
        // The probe of the same address shows the new key; adding with the old one is refused.
        assert_eq!(
            probe(&ctx, &mine.def.url, Some(&key.key_line())),
            Err(RepoError::KeyMismatch)
        );
    }

    #[test]
    fn a_plugin_file_that_does_not_match_its_entry_is_refused() {
        let key = TestKey::new(7);
        let files = test_repo(&key, "Team", 100, &[(V1, &wasm())]);
        let server = Server::start(Leaf::Trusted);
        serve(&server, "repo", &files);
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        let index = fetch_all(&ctx, std::slice::from_ref(&mine))
            .remove(0)
            .1
            .unwrap();
        let entry = index.entries[0].clone();
        let path = format!("/repo/{}", entry.file);
        let good = files[&entry.file].clone();
        // Same size, one byte changed.
        let mut flipped = good.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        server.set_file(&path, 200, flipped);
        assert_eq!(
            download(&ctx, &mine, &entry, None, None),
            Err(RepoError::Checksum)
        );
        // Shorter, longer.
        server.set_file(&path, 200, good[..good.len() - 1].to_vec());
        assert_eq!(
            download(&ctx, &mine, &entry, None, None),
            Err(RepoError::Size)
        );
        let mut longer = good.clone();
        longer.extend_from_slice(b"extra");
        server.set_file(&path, 200, longer);
        assert_eq!(
            download(&ctx, &mine, &entry, None, None),
            Err(RepoError::TooLarge)
        );
        assert!(!dir.path().join("plugins").exists());
        // Unsigned, signed with another key than the entry says, other rights than the list.
        let manifest = V1.as_bytes();
        let module = wasm();
        let unsigned = archive::write(&[
            (archive::MANIFEST, manifest),
            (archive::WASM, module.as_slice()),
        ]);
        let unsigned_entry = IndexEntry {
            size: unsigned.len() as u64,
            sha256: repo::sha256_hex(&unsigned),
            ..entry.clone()
        };
        server.set_file(&path, 200, unsigned);
        assert_eq!(
            download(&ctx, &mine, &unsigned_entry, None, None),
            Err(RepoError::Unsigned)
        );
        let foreign = TestKey::new(9).plugin(V1, &wasm());
        let foreign_entry = IndexEntry {
            size: foreign.len() as u64,
            sha256: repo::sha256_hex(&foreign),
            ..entry.clone()
        };
        server.set_file(&path, 200, foreign);
        assert_eq!(
            download(&ctx, &mine, &foreign_entry, None, None),
            Err(RepoError::PluginKey)
        );
        server.set_file(&path, 200, good);
        let other_rights = IndexEntry {
            rights: vec![crate::plugin::Right::Hosts],
            ..entry.clone()
        };
        assert_eq!(
            download(&ctx, &mine, &other_rights, None, None),
            Err(RepoError::ManifestMismatch("rights"))
        );
        assert!(download(&ctx, &mine, &entry, None, None).is_ok());
    }

    #[test]
    fn older_lists_and_older_versions_are_never_used() {
        let key = TestKey::new(7);
        let server = Server::start(Leaf::Trusted);
        serve(
            &server,
            "repo",
            &test_repo(&key, "Team", 100, &[(V1, &wasm())]),
        );
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        let index = fetch_all(&ctx, std::slice::from_ref(&mine))
            .remove(0)
            .1
            .unwrap();
        let entry = &index.entries[0];
        assert_eq!(
            repo::offer(entry, Some("2.0.0")),
            Offer::Older {
                installed: "2.0.0".into()
            }
        );
        let requests = server.seen().len();
        assert_eq!(
            download(&ctx, &mine, entry, Some("2.0.0"), None),
            Err(RepoError::Downgrade)
        );
        assert_eq!(server.seen().len(), requests, "no request for a downgrade");
        // A Patina too old for the plugin: refused before the request as well.
        let future = IndexEntry {
            min_patina: "99.0.0".into(),
            ..entry.clone()
        };
        assert_eq!(
            download(&ctx, &mine, &future, None, None),
            Err(RepoError::NeedsPatina("99.0.0".into()))
        );
        assert_eq!(server.seen().len(), requests);
        // The server goes back to an older list (validly signed): refused, the cache kept.
        serve(
            &server,
            "repo",
            &test_repo(&key, "Team", 50, &[(V1, &wasm())]),
        );
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&mine))[0].1,
            Err(RepoError::Rollback { seen: 100, got: 50 })
        );
        assert_eq!(
            load_cached(dir.path(), std::slice::from_ref(&mine))[0].1,
            RepoState::Failed(RepoError::Rollback { seen: 100, got: 50 })
        );
        // A newer list is accepted again.
        serve(
            &server,
            "repo",
            &test_repo(&key, "Team", 300, &[(V2, &wasm())]),
        );
        let newer = fetch_all(&ctx, std::slice::from_ref(&mine)).remove(0).1;
        assert_eq!(newer.unwrap().generated, 300);
        assert!(matches!(
            load_cached(dir.path(), std::slice::from_ref(&mine))[0].1,
            RepoState::Fetched { .. }
        ));
    }

    #[test]
    fn an_update_that_asks_for_more_is_called_out() {
        let key = TestKey::new(7);
        let server = Server::start(Leaf::Trusted);
        serve(
            &server,
            "repo",
            &test_repo(&key, "Team", 100, &[(V2, &wasm())]),
        );
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        let index = fetch_all(&ctx, std::slice::from_ref(&mine))
            .remove(0)
            .1
            .unwrap();
        let entry = &index.entries[0];
        assert_eq!(
            repo::offer(entry, Some("1.0.0")),
            Offer::Update {
                from: "1.0.0".into()
            }
        );
        let bytes = download(&ctx, &mine, entry, Some("1.0.0"), None).unwrap();
        let old = crate::plugin::manifest::parse(V1).unwrap();
        let review =
            crate::plugin::install::inspect_bytes(&bytes, Path::new("repo"), dir.path()).unwrap();
        let diff = repo::rights_diff(&old, &review.manifest);
        assert_eq!(diff.added, [crate::plugin::Right::Network]);
        assert_eq!(diff.added_hosts, ["alarms.example.com".to_owned()]);
        assert!(diff.needs_attention());
        assert!(!review
            .default_grants()
            .contains(&crate::plugin::Right::Network));
    }

    #[test]
    fn the_system_policy_decides_before_any_request() {
        let key = TestKey::new(7);
        let files = test_repo(&key, "Team", 100, &[(V1, &wasm())]);
        let server = Server::start(Leaf::Trusted);
        serve(&server, "repo", &files);
        serve(&server, "company", &files);
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let file = RepoFile {
            check_daily: false,
            // Never the real official repository in a test.
            official_enabled: false,
            repos: vec![
                view(
                    "mine",
                    &base(&server, "repo"),
                    &key.key_line(),
                    RepoOrigin::User,
                )
                .def,
            ],
            trusted: Default::default(),
        };
        let company = PolicyRepo {
            name: "Company".into(),
            url: base(&server, "company"),
            key: key.key_line(),
        };
        // No repositories of one's own: the user's is refused without a request, the policy's
        // is fetched.
        let policy = Policy {
            repos: RepoPolicy {
                user_repos: false,
                official: false,
                repos: vec![company.clone()],
                ..RepoPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        let ctx = ctx(&net, &dir, &log, &policy);
        let views = repo::effective_repos(&file, &policy);
        let ids: Vec<&str> = views.iter().map(|view| view.def.id.as_str()).collect();
        assert_eq!(ids, ["policy-company", "mine"], "official switched off");
        let fetched = fetch_all(&ctx, &views);
        assert!(fetched[0].1.is_ok());
        assert!(matches!(fetched[1].1, Err(RepoError::Policy(_))));
        assert!(server
            .seen()
            .iter()
            .all(|seen| seen.path.starts_with("/company/")));
        assert!(logged(&log).contains(&(
            "mine".to_owned(),
            RepoWhat::Index,
            None,
            0,
            Outcome::Refused
        )));
        assert!(matches!(
            probe(&ctx, &views[1].def.url, None),
            Err(RepoError::Policy(_))
        ));
        // Only repositories with allowed keys may be added.
        let listed = Policy {
            repos: RepoPolicy {
                allowed_keys: Some(vec![TestKey::new(8).key_line()]),
                ..RepoPolicy::unrestricted()
            },
            ..Policy::unrestricted()
        };
        let url = RepoUrl::parse(&base(&server, "repo")).unwrap();
        let mut empty = RepoFile::default();
        assert!(matches!(
            add_repo(&mut empty, "Team", &url, &key.key_line(), &listed, NOW),
            Err(RepoError::Policy(_))
        ));
        assert!(empty.repos.is_empty());
        // Plugins switched off: nothing at all.
        let requests = server.seen().len();
        let off = Policy {
            plugins: PluginAccess::Off,
            ..Policy::unrestricted()
        };
        let ctx = Ctx {
            policy: &off,
            ..ctx
        };
        let views = repo::effective_repos(&file, &off);
        assert!(fetch_all(&ctx, &views)
            .iter()
            .all(|(_, result)| matches!(result, Err(RepoError::Policy(_)))));
        assert_eq!(server.seen().len(), requests);
        // A plugin the policy does not list is not downloaded.
        let only_other = crate::policy::parse(&format!(
            "[[allowed_plugin]]\nname = \"other\"\nkey = \"{}\"\n",
            key.key_line()
        ))
        .policy;
        let ctx = Ctx {
            policy: &only_other,
            ..ctx
        };
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        let index = fetch_all(&ctx, std::slice::from_ref(&mine))
            .remove(0)
            .1
            .unwrap();
        let requests = server.seen().len();
        assert!(matches!(
            download(&ctx, &mine, &index.entries[0], None, None),
            Err(RepoError::Policy(_))
        ));
        assert_eq!(server.seen().len(), requests);
        // Adding: names, addresses and the number are checked.
        let open = Policy::unrestricted();
        let mut file = RepoFile::default();
        add_repo(&mut file, "Team", &url, &key.key_line(), &open, NOW).unwrap();
        assert_eq!(
            add_repo(
                &mut file,
                "team",
                &RepoUrl::parse("https://b.test/").unwrap(),
                &key.key_line(),
                &open,
                NOW
            ),
            Err(RepoError::NameTaken)
        );
        assert_eq!(
            add_repo(&mut file, "Other", &url, &key.key_line(), &open, NOW),
            Err(RepoError::UrlTaken)
        );
        assert_eq!(
            add_repo(
                &mut file,
                "Official",
                &RepoUrl::parse(repo::OFFICIAL_URL).unwrap(),
                &key.key_line(),
                &open,
                NOW
            ),
            Err(RepoError::UrlTaken)
        );
        for n in 1..repo::MAX_USER_REPOS {
            let url = RepoUrl::parse(&format!("https://r{n}.test/")).unwrap();
            add_repo(
                &mut file,
                &format!("R{n}"),
                &url,
                &key.key_line(),
                &open,
                NOW,
            )
            .unwrap();
        }
        let url = RepoUrl::parse("https://last.test/").unwrap();
        assert_eq!(
            add_repo(&mut file, "Last", &url, &key.key_line(), &open, NOW),
            Err(RepoError::TooManyRepos)
        );
    }

    #[test]
    fn redirects_missing_files_and_strangers_are_errors() {
        let key = TestKey::new(7);
        let server = Server::start(Leaf::Trusted);
        let net = HttpsRepoNet::for_tests(server.ca());
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view(
            "mine",
            &base(&server, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        server.set_file(
            "/repo/index.json",
            302,
            b"https://elsewhere.test/repo/index.json".to_vec(),
        );
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&mine))[0].1,
            Err(RepoError::Redirect(
                "https://elsewhere.test/repo/index.json".into()
            ))
        );
        assert_eq!(server.seen().len(), 1, "the redirect was not followed");
        // Nothing there.
        assert_eq!(probe(&ctx, &mine.def.url, None), Err(RepoError::Http(404)));
        // A list without its signature.
        let files = test_repo(&key, "Team", 100, &[]);
        server.set_file("/repo/index.json", 200, files[repo::INDEX].clone());
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&mine))[0].1,
            Err(RepoError::Http(404))
        );
        // A list over the limit.
        server.set_file(
            "/repo/index.json",
            200,
            vec![b' '; repo::MAX_INDEX as usize + 1],
        );
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&mine))[0].1,
            Err(RepoError::TooLarge)
        );
        assert!(!dir
            .path()
            .join("repos")
            .join("mine")
            .join(repo::INDEX)
            .exists());
        // A server whose certificate is not trusted: no request arrives.
        let stranger = Server::start(Leaf::Untrusted);
        let strange = view(
            "strange",
            &base(&stranger, "repo"),
            &key.key_line(),
            RepoOrigin::User,
        );
        let net = HttpsRepoNet::for_tests(stranger.ca());
        let ctx = Ctx { net: &net, ..ctx };
        assert!(matches!(
            fetch_all(&ctx, std::slice::from_ref(&strange))[0].1,
            Err(RepoError::Network(_))
        ));
        assert!(stranger.seen().is_empty());
        // A switched-off repository is not fetched at all.
        let mut off = mine.clone();
        off.def.enabled = false;
        assert!(fetch_all(&ctx, &[off]).is_empty());
    }

    #[test]
    fn the_memory_network_serves_what_it_was_given() {
        let key = TestKey::new(7);
        let net = MemoryRepoNet::default();
        let base = "https://plugins.test/repo/";
        net.serve(base, &test_repo(&key, "Team", 100, &[(V1, &wasm())]));
        let dir = TempDir::new();
        let log = ActionLog::open(None).shared();
        let policy = Policy::unrestricted();
        let ctx = ctx(&net, &dir, &log, &policy);
        let mine = view("mine", base, &key.key_line(), RepoOrigin::User);
        let index = fetch_all(&ctx, std::slice::from_ref(&mine))
            .remove(0)
            .1
            .unwrap();
        assert_eq!(index.name, "Team");
        assert_eq!(
            *net.seen.lock().unwrap(),
            [
                format!("{base}index.json"),
                format!("{base}index.json.minisig")
            ]
        );
        net.files.lock().unwrap().insert(
            format!("{base}index.json"),
            (301, b"https://new.test/".to_vec()),
        );
        assert_eq!(
            fetch_all(&ctx, std::slice::from_ref(&mine))[0].1,
            Err(RepoError::Redirect("https://new.test/".into()))
        );
    }

    #[test]
    fn the_state_file_round_trips_and_reads_leniently() {
        for state in [
            State::default(),
            State {
                url: Some("https://plugins.test/team/".into()),
                key: Some("RWQ\"odd\\key".into()),
                fetched: NOW,
                generated: Some(100),
                blocked: None,
            },
            State {
                fetched: NOW,
                generated: Some(100),
                blocked: Some(RepoError::KeyChanged),
                ..State::default()
            },
            State {
                fetched: NOW,
                generated: Some(100),
                blocked: Some(RepoError::BadSignature),
                ..State::default()
            },
            State {
                fetched: NOW,
                generated: Some(100),
                blocked: Some(RepoError::Rollback { seen: 100, got: 7 }),
                ..State::default()
            },
        ] {
            assert_eq!(parse_state(&serialize_state(&state)), state);
        }
        let odd = parse_state("fetched = -1\ngenerated = \"x\"\nblocked = \"something\"\n[x]\n");
        assert_eq!(odd.fetched, 0);
        assert_eq!(odd.generated, None);
        assert_eq!(odd.blocked, Some(RepoError::BadSignature));
        // The repository file: missing, written (600), read back.
        let dir = TempDir::new();
        let path = dir.path().join("cfg").join(REPO_FILE);
        assert_eq!(read_repo_file(&path), RepoFile::default());
        let mut file = RepoFile {
            check_daily: true,
            ..RepoFile::default()
        };
        let url = RepoUrl::parse("https://plugins.test/").unwrap();
        add_repo(
            &mut file,
            "Team",
            &url,
            &TestKey::new(7).key_line(),
            &Policy::unrestricted(),
            NOW,
        )
        .unwrap();
        write_repo_file(&path, &file).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(read_repo_file(&path), file);
        assert_eq!(repo_file_path(), None);
        // A link instead of a cache file is not followed.
        let cache = dir.path().join("link-test");
        fs::create_dir_all(&cache).unwrap();
        std::os::unix::fs::symlink(&path, cache.join(STATE)).unwrap();
        assert!(read_cache(&cache.join(STATE), MAX_STATE).is_err());
        assert_eq!(read_cache(&cache.join("missing"), MAX_STATE).unwrap(), None);
    }

    #[test]
    fn the_client_for_the_app_builds() {
        // Never connects; only builds the client the app uses.
        let _ = HttpsRepoNet::new();
    }
}
