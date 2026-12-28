// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin repositories in the application: the user's repository file, what the lists
//! offer, and the requests of the Plugins page (Fetch, Check, add, remove, switch, install from
//! a repository) carried out on background threads with `repo_client`.
//!
//! Nothing is requested at start or when the page opens: only Fetch, Check, Install/Update and
//! the daily check (off by default) contact a repository. Every request is a line in the action
//! log. The results come back as messages with a counter; an older answer is dropped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use iced::Task;

use super::Msg;
use crate::i18n::{fill, language, tr};
use crate::plugin::install::{self, Origin, Review};
use crate::plugin::repo::{self, Index, Probe, RepoError, RepoFile, RepoState, RepoUrl, RepoView};
use crate::plugin::{self, actlog};
use crate::repo_client::{self, Ctx, RepoNet};
use crate::settings_plugins::{AvailableRow, RepoRow, Source};
use crate::{ticker, updater};
use crate::{App, Message};

/// The daily check waits this long after the start, then a day between checks.
const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How often the daily check looks whether it is due.
const REPO_TICK: Duration = Duration::from_secs(60);

/// The repositories as the application keeps them.
#[derive(Default)]
pub(crate) struct Repos {
    /// The user's repository file (the official switch, the daily check, own repositories).
    pub(crate) file: RepoFile,
    /// Where it is saved (`None`: no home folder, or tests; then it is kept in memory only).
    path: Option<PathBuf>,
    /// The file was read (changes wait for it, so they never overwrite it with defaults).
    loaded: bool,
    /// How each repository stands, by id (from the cache at start, then from Fetch).
    states: BTreeMap<String, RepoState>,
    /// The lists, by repository id.
    indexes: BTreeMap<String, Index>,
    pub(crate) fetching: bool,
    /// Counts the fetches; the answer of an older one is dropped.
    generation: u64,
    probing: bool,
    probe: Option<Result<Probe, String>>,
    /// Counts the checks; the answer of one the form forgot is dropped.
    probe_generation: u64,
    /// The review being prepared is a download from a repository.
    pub(crate) installing: bool,
    /// Why the last change or install failed (shown on the page).
    pub(crate) error: Option<String>,
    /// The HTTPS client, made on the first request (on its background thread).
    pub(crate) net: Arc<OnceLock<Arc<dyn RepoNet>>>,
    /// When the repositories were set up (the daily check waits a minute after it).
    started: Option<Instant>,
    /// When the lists were last fetched: by the monotonic clock and by the wall clock (Unix
    /// seconds); a day by either makes the daily check due (see `clock::period_passed`).
    last_check: Option<(Instant, u64)>,
    /// The updates the last daily check told the user of (each set once).
    told: Vec<(String, String)>,
}

impl Repos {
    /// Changes may be made: the file was read, or there is none to read.
    pub(super) fn ready(&self) -> bool {
        self.loaded || self.path.is_none()
    }
}

/// The HTTPS client for repositories (reads the CA bundle: on a background thread).
#[cfg(not(test))]
fn new_repo_net() -> Arc<dyn RepoNet> {
    Arc::new(repo_client::HttpsRepoNet::new())
}

/// Tests never reach the network: without files of their own every request is a 404.
#[cfg(test)]
fn new_repo_net() -> Arc<dyn RepoNet> {
    Arc::new(repo_client::MemoryRepoNet::default())
}

fn repo_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(REPO_TICK, || Message::Plugin(Msg::RepoTick))
}

/// What the cache holds at start, read on a background thread.
pub(crate) type Cached = (RepoFile, Vec<(String, RepoState, Option<Index>)>);

impl App {
    /// The repositories there are, as the system policy sees them now.
    fn repo_views(&self) -> Vec<RepoView> {
        repo::effective_repos(&self.plugins.repos.file, crate::policy::current())
    }

    /// The action log, opened if no plugin opened it yet (repository requests are logged too).
    pub(super) fn repo_log(&mut self) -> actlog::Shared {
        self.plugins
            .log
            .get_or_insert_with(|| {
                let dir = crate::logging::state_dir();
                actlog::ActionLog::open(dir.as_deref()).shared()
            })
            .clone()
    }

    /// Reads the repository file and the cached lists in the background (no request).
    pub(crate) fn repos_start(&mut self) -> Task<Message> {
        let repos = &mut self.plugins.repos;
        repos.path = repo_client::repo_file_path();
        repos.started = Some(Instant::now());
        let path = repos.path.clone();
        let data_dir = self.plugins.data_dir.clone();
        let policy = crate::policy::current().clone();
        Task::perform(
            updater::blocking(move || {
                let file = path
                    .as_deref()
                    .map(repo_client::read_repo_file)
                    .unwrap_or_default();
                let views = repo::effective_repos(&file, &policy);
                let cached = data_dir
                    .as_deref()
                    .map(|dir| repo_client::load_cached(dir, &views))
                    .unwrap_or_default();
                (file, cached)
            }),
            |result| match result {
                Ok(cached) => Message::Plugin(Msg::ReposLoaded(Arc::new(cached))),
                Err(_) => Message::Plugin(Msg::ReposLoaded(Arc::new(Default::default()))),
            },
        )
    }

    pub(super) fn repos_loaded(&mut self, cached: &Cached) {
        let repos = &mut self.plugins.repos;
        if repos.loaded {
            return;
        }
        let (file, lists) = cached;
        repos.loaded = true;
        repos.file = file.clone();
        for (id, state, index) in lists {
            repos.states.insert(id.clone(), state.clone());
            if let Some(index) = index {
                repos.indexes.insert(id.clone(), index.clone());
            }
        }
    }

    /// Saves the repository file (nothing to do without one).
    pub(super) fn repo_save(&mut self) {
        let repos = &mut self.plugins.repos;
        let Some(path) = &repos.path else {
            return;
        };
        if let Err(error) = repo_client::write_repo_file(path, &repos.file) {
            log::warn!(
                "plugin repositories: cannot save {}: {error}",
                path.display()
            );
            repos.error = Some(RepoError::Io(error.to_string()).message());
        }
    }

    /// Fetches the lists of the enabled repositories (`daily`: the daily check started it).
    pub(super) fn repo_fetch(&mut self, daily: bool) -> Task<Message> {
        let Some(job) = self.repo_fetch_job(daily) else {
            return Task::none();
        };
        let generation = self.plugins.repos.generation;
        Task::perform(updater::blocking(job), move |result| {
            // A thread that died ends the fetch without results.
            Message::Plugin(result.unwrap_or_else(|_| Msg::Fetched {
                generation,
                daily,
                at: 0,
                results: Arc::new(Vec::new()),
            }))
        })
    }

    /// The work of a fetch, to run on a background thread; `None` if none may start.
    pub(super) fn repo_fetch_job(
        &mut self,
        daily: bool,
    ) -> Option<impl FnOnce() -> Msg + Send + 'static> {
        let policy = crate::policy::current().clone();
        if self.plugins.repos.fetching || !policy.repos_allowed() {
            return None;
        }
        let data_dir = self.plugins.data_dir.clone()?;
        let views = self.repo_views();
        let log = self.repo_log();
        let repos = &mut self.plugins.repos;
        repos.fetching = true;
        repos.error = None;
        repos.generation += 1;
        repos.last_check = Some((Instant::now(), crate::clock::now_secs()));
        let generation = repos.generation;
        let net = repos.net.clone();
        Some(move || {
            let net = net.get_or_init(new_repo_net).clone();
            let at = crate::clock::now_secs();
            let ctx = Ctx {
                net: &*net,
                data_dir: &data_dir,
                log: Some(&log),
                policy: &policy,
                now: at,
            };
            let results = repo_client::fetch_all(&ctx, &views);
            Msg::Fetched {
                generation,
                daily,
                at,
                results: Arc::new(results),
            }
        })
    }

    pub(super) fn repo_fetched(
        &mut self,
        generation: u64,
        daily: bool,
        at: u64,
        results: &[(String, Result<Index, RepoError>)],
    ) {
        let repos = &mut self.plugins.repos;
        if generation != repos.generation {
            return;
        }
        repos.fetching = false;
        for (id, result) in results {
            match result {
                Ok(index) => {
                    repos.states.insert(
                        id.clone(),
                        RepoState::Fetched {
                            at,
                            plugins: index.entries.len(),
                            skipped: index.skipped,
                        },
                    );
                    repos.indexes.insert(id.clone(), index.clone());
                }
                Err(RepoError::Policy(reason)) => {
                    repos
                        .states
                        .insert(id.clone(), RepoState::Blocked(reason.clone()));
                    repos.indexes.remove(id);
                }
                Err(error) => {
                    // A danger makes the list unusable; a network error keeps the last one.
                    if error.blocks() {
                        repos.indexes.remove(id);
                    }
                    repos
                        .states
                        .insert(id.clone(), RepoState::Failed(error.clone()));
                }
            }
        }
        if daily {
            self.repo_tell_updates();
        }
    }

    /// After the daily check: tells the user once of updates the lists offer.
    fn repo_tell_updates(&mut self) {
        let updates: Vec<(String, String)> = self
            .plugins
            .list
            .iter()
            .filter_map(|plugin| {
                self.repo_update_of(&plugin.installed)
                    .map(|version| (plugin.title().to_owned(), version))
            })
            .collect();
        if updates.is_empty() || updates == self.plugins.repos.told {
            return;
        }
        self.plugins.repos.told = updates.clone();
        let names: Vec<String> = updates
            .iter()
            .map(|(title, version)| format!("{title} {version}"))
            .collect();
        self.add_notice(fill(
            tr("Plugin updates are available: {plugins}. Settings → Plugins."),
            &[("plugins", &names.join(", "))],
        ));
    }

    /// The daily check, if it is on and due.
    pub(super) fn repo_tick(&mut self) -> Task<Message> {
        let repos = &self.plugins.repos;
        if !repos.file.check_daily || !repos.ready() || repos.fetching {
            return Task::none();
        }
        let due = match (repos.last_check, repos.started) {
            (Some((last, last_secs)), _) => crate::clock::period_passed(
                CHECK_EVERY,
                last.elapsed(),
                last_secs,
                crate::clock::now_secs(),
            ),
            (None, Some(started)) => started.elapsed() >= FIRST_CHECK,
            (None, None) => false,
        };
        if due {
            self.repo_fetch(true)
        } else {
            Task::none()
        }
    }

    /// The minute tick of the daily check, while it is on.
    pub(crate) fn repo_subscription(&self) -> iced::Subscription<Message> {
        if self.plugins.repos.file.check_daily && crate::policy::current().repos_allowed() {
            iced::Subscription::run(repo_ticks)
        } else {
            iced::Subscription::none()
        }
    }

    /// "Check" of a new repository: its key, its list and the signature (nothing is stored).
    pub(super) fn repo_probe(&mut self, url: &str, key: Option<String>) -> Task<Message> {
        let Some(job) = self.repo_probe_job(url, key) else {
            return Task::none();
        };
        let generation = self.plugins.repos.probe_generation;
        Task::perform(updater::blocking(job), move |result| {
            Message::Plugin(result.unwrap_or_else(|error| {
                Msg::Probed(generation, Arc::new(Err(RepoError::Network(error))))
            }))
        })
    }

    pub(super) fn repo_probe_job(
        &mut self,
        url: &str,
        key: Option<String>,
    ) -> Option<impl FnOnce() -> Msg + Send + 'static> {
        if self.plugins.repos.probing {
            return None;
        }
        let url = match RepoUrl::parse(url) {
            Ok(url) => url,
            Err(error) => {
                self.plugins.repos.probe = Some(Err(error.message()));
                return None;
            }
        };
        let data_dir = self.plugins.data_dir.clone().unwrap_or_default();
        let policy = crate::policy::current().clone();
        let log = self.repo_log();
        let repos = &mut self.plugins.repos;
        repos.probing = true;
        repos.probe = None;
        repos.error = None;
        repos.probe_generation += 1;
        let generation = repos.probe_generation;
        let net = repos.net.clone();
        Some(move || {
            let net = net.get_or_init(new_repo_net).clone();
            let ctx = Ctx {
                net: &*net,
                data_dir: &data_dir,
                log: Some(&log),
                policy: &policy,
                now: crate::clock::now_secs(),
            };
            let result = repo_client::probe(&ctx, &url, key.as_deref());
            Msg::Probed(generation, Arc::new(result))
        })
    }

    pub(super) fn repo_probed(&mut self, generation: u64, result: &Result<Probe, RepoError>) {
        let repos = &mut self.plugins.repos;
        if generation != repos.probe_generation {
            return;
        }
        repos.probing = false;
        repos.probe = Some(result.clone().map_err(|error| error.message()));
    }

    /// The form forgot what "Check" found (or is waiting for).
    pub(super) fn repo_clear_probe(&mut self) {
        let repos = &mut self.plugins.repos;
        repos.probe = None;
        repos.probing = false;
        repos.error = None;
        repos.probe_generation += 1;
    }

    /// Adds a repository with the key "Check" found (pinned from now on).
    pub(super) fn repo_add(&mut self, name: &str, url: &str, key: &str) {
        if !self.plugins.repos.ready() {
            return;
        }
        let policy = crate::policy::current().clone();
        let added = RepoUrl::parse(url).and_then(|url| {
            repo_client::add_repo(
                &mut self.plugins.repos.file,
                name,
                &url,
                key,
                &policy,
                crate::clock::now_secs(),
            )
        });
        match added {
            Ok(id) => {
                let repos = &mut self.plugins.repos;
                // A list left from a removed repository of the same name is not this one's.
                repos.indexes.remove(&id);
                repos.states.insert(id, RepoState::NotFetched);
                repos.probe = None;
                repos.error = None;
                self.repo_save();
            }
            Err(error) => self.plugins.repos.error = Some(error.message()),
        }
    }

    /// Removes a repository of the user's and its cached list; its plugins stay installed.
    pub(super) fn repo_remove(&mut self, id: &str) {
        // A running fetch (also the daily check) would write the list of the removed repository
        // back; the page offers Remove again when it is done.
        if !self.plugins.repos.ready() || self.plugins.repos.fetching {
            return;
        }
        let repos = &mut self.plugins.repos;
        // The trust of a removed repository goes with it.
        let pinned = repos
            .file
            .repos
            .iter()
            .find(|repo| repo.id == id)
            .map(|repo| (repo.url.as_str().to_owned(), repo.key.clone()));
        let removed = match &self.plugins.data_dir {
            Some(dir) => repo_client::remove_repo(&mut repos.file, dir, id),
            None => {
                let before = repos.file.repos.len();
                repos.file.repos.retain(|repo| repo.id != id);
                if repos.file.repos.len() < before {
                    Ok(())
                } else {
                    Err(RepoError::NotFound)
                }
            }
        };
        match removed {
            Ok(()) => {
                if let Some((url, key)) = pinned {
                    repos.file.trusted.set_repo(&url, &key, false, 0);
                }
                repos.states.remove(id);
                repos.indexes.remove(id);
                repos.error = None;
                self.repo_save();
            }
            Err(error) => repos.error = Some(error.message()),
        }
    }

    /// Switches a repository on or off (those of the system policy are always on).
    pub(super) fn repo_set_enabled(&mut self, id: &str, on: bool) {
        if !self.plugins.repos.ready() {
            return;
        }
        let file = &mut self.plugins.repos.file;
        if id == repo::OFFICIAL_ID {
            file.official_enabled = on;
        } else if let Some(def) = file.repos.iter_mut().find(|def| def.id == id) {
            def.enabled = on;
        } else {
            return;
        }
        self.repo_save();
    }

    pub(super) fn repo_set_check_daily(&mut self, on: bool) {
        if !self.plugins.repos.ready() {
            return;
        }
        self.plugins.repos.file.check_daily = on;
        self.repo_save();
    }

    /// Downloads a plugin of a repository and opens its review (install, update or replace).
    pub(super) fn repo_install(&mut self, repo_id: &str, name: &str) -> Task<Message> {
        let Some(job) = self.repo_install_job(repo_id, name) else {
            return Task::none();
        };
        self.plugins.repos.error = None;
        let task = self.plugin_review_start(None, job);
        self.plugins.repos.installing = true;
        task
    }

    /// The work of an install from a repository, to run on a background thread with the data
    /// folder: the download (checked against the list), then the review of the file.
    pub(super) fn repo_install_job(
        &mut self,
        repo_id: &str,
        name: &str,
    ) -> Option<impl FnOnce(&Path) -> Result<Review, String> + Send + 'static> {
        let view = self
            .repo_views()
            .into_iter()
            .find(|view| view.def.id == repo_id)?;
        let Some(entry) = self
            .plugins
            .repos
            .indexes
            .get(repo_id)
            .and_then(|index| index.entries.iter().find(|entry| entry.name == name))
            .cloned()
        else {
            self.plugins.repos.error = Some(RepoError::NotFound.message());
            return None;
        };
        let (installed, installed_key) = self
            .plugins
            .find(name)
            .map(|plugin| {
                (
                    Some(plugin.installed.manifest.version.clone()),
                    plugin.installed.key.clone(),
                )
            })
            .unwrap_or_default();
        let policy = crate::policy::current().clone();
        let log = self.repo_log();
        let net = self.plugins.repos.net.clone();
        let origin = Origin::Repo {
            id: repo_id.to_owned(),
        };
        let source = PathBuf::from(view.def.url.join(&entry.file).unwrap_or_default());
        Some(move |dir: &Path| {
            let net = net.get_or_init(new_repo_net).clone();
            let ctx = Ctx {
                net: &*net,
                data_dir: dir,
                log: Some(&log),
                policy: &policy,
                now: crate::clock::now_secs(),
            };
            let bytes = repo_client::download(
                &ctx,
                &view,
                &entry,
                installed.as_deref(),
                installed_key.as_deref(),
            )
            .map_err(|error| error.message())?;
            let mut review = install::inspect_bytes(&bytes, &source, dir)?;
            review.origin = origin;
            Ok(review)
        })
    }

    /// The newer version the repository `installed` came from offers (enabled, allowed).
    pub(super) fn repo_update_of(&self, installed: &install::Installed) -> Option<String> {
        let Origin::Repo { id } = &installed.origin else {
            return None;
        };
        let view = self
            .repo_views()
            .into_iter()
            .find(|view| view.def.id == *id)?;
        if !view.def.enabled || view.blocked.is_some() {
            return None;
        }
        let entry = self
            .plugins
            .repos
            .indexes
            .get(id)?
            .entries
            .iter()
            .find(|entry| entry.name == installed.name())?;
        // Only an update signed with the installed plugin's key (as the download insists): a
        // repository added again under the same name may list another publisher's plugin.
        if installed.key.as_deref() != Some(entry.key.as_str()) {
            return None;
        }
        match repo::offer(entry, Some(&installed.manifest.version)) {
            repo::Offer::Update { .. } => Some(entry.version.clone()),
            _ => None,
        }
    }

    /// Where a plugin came from, with the name of its repository if it is still there.
    pub(super) fn repo_source(&self, origin: &Origin) -> Source {
        match origin {
            Origin::File => Source::File,
            Origin::Import => Source::Import,
            Origin::Repo { id } => Source::Repo {
                id: id.clone(),
                name: self
                    .repo_views()
                    .into_iter()
                    .find(|view| view.def.id == *id)
                    .map(|view| view.def.name)
                    .or_else(|| (id == repo::OFFICIAL_ID).then(|| repo::OFFICIAL_NAME.to_owned())),
            },
        }
    }

    /// The name of repository `id` for the review.
    pub(super) fn repo_name(&self, id: &str) -> String {
        self.repo_views()
            .into_iter()
            .find(|view| view.def.id == id)
            .map_or_else(|| id.to_owned(), |view| view.def.name)
    }

    /// The repositories and the plugins of their lists, for the page.
    pub(super) fn repo_snapshot(&self) -> (Vec<RepoRow>, Vec<AvailableRow>) {
        let policy = crate::policy::current();
        let lang = language();
        let mut rows = Vec::new();
        let mut available = Vec::new();
        for view in self.repo_views() {
            let state = match &view.blocked {
                Some(reason) => RepoState::Blocked(reason.clone()),
                None => self
                    .plugins
                    .repos
                    .states
                    .get(&view.def.id)
                    .cloned()
                    .unwrap_or(RepoState::NotFetched),
            };
            // A repository that is off or not allowed offers nothing (its list stays cached).
            if view.def.enabled && view.blocked.is_none() {
                let index = self.plugins.repos.indexes.get(&view.def.id);
                for entry in index
                    .map(|index| index.entries.as_slice())
                    .unwrap_or_default()
                {
                    let installed = self
                        .plugins
                        .find(&entry.name)
                        .map(|plugin| &plugin.installed);
                    let here = Origin::Repo {
                        id: view.def.id.clone(),
                    };
                    available.push(AvailableRow {
                        repo: view.def.id.clone(),
                        repo_name: view.def.name.clone(),
                        title: plugin::shown(entry.title_in(lang), plugin::manifest::MAX_TITLE),
                        description: plugin::shown(
                            entry.description_in(lang),
                            plugin::manifest::MAX_DESCRIPTION,
                        ),
                        offer: repo::offer(
                            entry,
                            installed.map(|installed| installed.manifest.version.as_str()),
                        ),
                        elsewhere: installed.is_some_and(|installed| installed.origin != here),
                        allowed: policy.check_plugin(&entry.name, Some(&entry.key)).is_ok(),
                        entry: entry.clone(),
                    });
                }
            }
            rows.push(RepoRow {
                id: view.def.id,
                name: view.def.name,
                url: view.def.url.as_str().to_owned(),
                key: view.def.key,
                origin: view.def.origin,
                enabled: view.def.enabled,
                state,
            });
        }
        (rows, available)
    }

    /// The probe, its state and the last error, for the page.
    pub(super) fn repo_page_state(&self) -> (bool, Option<Result<Probe, String>>, Option<String>) {
        let repos = &self.plugins.repos;
        (repos.probing, repos.probe.clone(), repos.error.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::{Plugin, Plugins, State};
    use super::*;
    use crate::plugin::fixtures;
    use crate::plugin::repo::{RepoDef, RepoOrigin};
    use crate::plugin::test_sign::TestKey;
    use crate::plugin::Right;
    use crate::repo_client::{test_repo, MemoryRepoNet};
    use crate::settings_plugins::{Request, Snapshot};
    use crate::test_dir::TempDir;

    const TEAM: &str = "https://plugins.example.com/team/";
    const V1: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"0.1.0\"\ntitle = \"Alarm feed\"\nauthor = \"Team\"\ndescription = \"Fetches alarms.\"\nrights = [\"status\", \"rule.events\"]\nstatus_interval = 60\n";
    const V2: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"0.2.0\"\ntitle = \"Alarm feed\"\nauthor = \"Team\"\ndescription = \"Fetches alarms.\"\nrights = [\"status\", \"rule.events\", \"network\"]\nstatus_interval = 60\n\n[network]\nhosts = [\"alarms.example.com\"]\n";

    struct Setup {
        app: App,
        net: Arc<MemoryRepoNet>,
        data: TempDir,
        key: TestKey,
    }

    /// An app with the user repository "Team" (signed with `key`), the official one switched
    /// off, the network in memory, and `V1` installed from "Team" with the rule-events right.
    fn setup() -> Setup {
        let data = TempDir::missing("patina");
        let key = TestKey::new(3);
        let bytes = key.plugin(V1, fixtures::WASM);
        let mut review =
            install::inspect_bytes(&bytes, Path::new("/v1.patina-plugin"), &data).unwrap();
        review.origin = Origin::Repo { id: "team".into() };
        let installed =
            install::commit(&review, &BTreeSet::from([Right::RuleEvents]), &data, 100).unwrap();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::none();
        app.plugins.list = vec![Plugin::new(installed, State::Running)];
        app.plugins.data_dir = Some(data.to_path_buf());
        let repos = &mut app.plugins.repos;
        repos.file.official_enabled = false;
        repos.file.repos.push(RepoDef {
            id: "team".into(),
            name: "Team".into(),
            url: RepoUrl::parse(TEAM).unwrap(),
            key: key.key_line(),
            origin: RepoOrigin::User,
            enabled: true,
            added: 0,
        });
        let net = Arc::new(MemoryRepoNet::default());
        repos.net = Arc::new(OnceLock::from(net.clone() as Arc<dyn RepoNet>));
        Setup {
            app,
            net,
            data,
            key,
        }
    }

    fn seen(net: &MemoryRepoNet) -> Vec<String> {
        net.seen.lock().unwrap().clone()
    }

    fn fetch(app: &mut App) {
        let job = app.repo_fetch_job(false).expect("a fetch may start");
        let msg = job();
        let _ = app.update(Message::Plugin(msg));
    }

    fn snapshot(app: &App) -> Snapshot {
        app.plugin_snapshot()
    }

    /// How "Team" stands on the page.
    fn team(shown: &Snapshot) -> RepoState {
        let row = shown.repos.iter().find(|repo| repo.id == "team");
        row.expect("the repository on the page").state.clone()
    }

    #[test]
    fn nothing_is_requested_before_fetch_and_the_lists_come_from_it() {
        let Setup {
            mut app, net, key, ..
        } = setup();
        net.serve(
            TEAM,
            &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        // The page opens, shows the repositories and asks nobody.
        app.open_settings();
        let _ = app.update(Message::Settings(crate::settings_ui::Message::Select(
            crate::settings_ui::Category::Plugins,
        )));
        let shown = snapshot(&app);
        // The official one (switched off) and "Team".
        assert_eq!(shown.repos.len(), 2);
        assert!(!shown.repos[0].enabled);
        assert_eq!(team(&shown), RepoState::NotFetched);
        assert!(shown.plugins.is_empty());
        let _ = app.update(Message::Plugin(Msg::RepoTick));
        assert!(seen(&net).is_empty(), "no request before Fetch");
        // Fetch: one at a time.
        let job = app.repo_fetch_job(false).expect("a fetch may start");
        assert!(app.plugin_snapshot().fetching);
        assert!(app.repo_fetch_job(false).is_none(), "one fetch at a time");
        let _ = app.update(Message::Plugin(job()));
        assert_eq!(
            seen(&net),
            [
                format!("{TEAM}index.json"),
                format!("{TEAM}index.json.minisig")
            ]
        );
        let shown = snapshot(&app);
        assert!(!shown.fetching);
        assert!(matches!(
            team(&shown),
            RepoState::Fetched { plugins: 1, .. }
        ));
        let row = &shown.plugins[0];
        assert_eq!(
            (row.repo.as_str(), row.title.as_str()),
            ("team", "Alarm feed")
        );
        assert_eq!(
            row.offer,
            repo::Offer::Update {
                from: "0.1.0".into()
            }
        );
        assert!(!row.elsewhere && row.allowed);
        // The tile offers the update and names its repository.
        assert_eq!(shown.rows[0].update.as_deref(), Some("0.2.0"));
        assert_eq!(
            shown.rows[0].source,
            Source::Repo {
                id: "team".into(),
                name: Some("Team".into())
            }
        );
        // Every request is in the action log, as the repository's.
        let log = app.plugin_log();
        assert!(log
            .iter()
            .any(|entry| entry.plugin == "team" && entry.repo == Some(actlog::RepoWhat::Index)));
        // A switched-off repository offers nothing (its list stays for later).
        let _ = app.plugin_request(Request::SetRepoEnabled("team".into(), false));
        let shown = snapshot(&app);
        assert!(shown.plugins.is_empty() && shown.rows[0].update.is_none());
        assert!(app.repo_fetch_job(false).is_some_and(|job| {
            let _ = app.update(Message::Plugin(job()));
            true
        }));
        assert_eq!(
            seen(&net).len(),
            2,
            "nothing fetched from a repository that is off"
        );
    }

    #[test]
    fn an_update_from_its_repository_shows_what_changed_and_keeps_the_rights_it_had() {
        let Setup {
            mut app,
            net,
            data,
            key,
        } = setup();
        net.serve(
            TEAM,
            &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        fetch(&mut app);
        let _ = app.plugin_request(Request::InstallFromRepo {
            repo: "team".into(),
            name: "alarm-feed".into(),
        });
        assert!(app.plugins.repos.installing && app.plugins.inspecting);
        let job = app.repo_install_job("team", "alarm-feed").unwrap();
        let review = job(&data);
        assert!(review.is_ok(), "{review:?}");
        let generation = app.plugins.review_generation;
        let _ = app.update(Message::Plugin(Msg::Reviewed(generation, Arc::new(review))));
        let review = app.plugins.review.clone().expect("the review");
        assert_eq!(review.origin, Origin::Repo { id: "team".into() });
        let shown = snapshot(&app).review.expect("the review on the page");
        assert_eq!(shown.repo.as_deref(), Some("Team"));
        let diff = shown.diff.expect("an update has a diff");
        assert_eq!(diff.added, [Right::Network]);
        assert_eq!(diff.added_hosts, ["alarms.example.com"]);
        assert!(diff.needs_attention());
        // The right it had stays on, the one revoked for it (status) stays off, the new one and
        // its server are ticked (signed with the same key).
        assert!(shown.defaults.contains(&Right::RuleEvents));
        assert!(!shown.defaults.contains(&Right::Status));
        assert!(shown.defaults.contains(&Right::Network));
        assert_eq!(
            shown.default_hosts,
            ["alarms.example.com".to_owned()].into()
        );
        // A plugin file that is not the list's is refused (and said where it was asked for).
        net.files.lock().unwrap().insert(
            format!("{TEAM}files/alarm-feed-0.2.0.patina-plugin"),
            (200, key.plugin(V1, fixtures::WASM)),
        );
        let _ = app.plugin_request(Request::InstallFromRepo {
            repo: "team".into(),
            name: "alarm-feed".into(),
        });
        let failed = app.repo_install_job("team", "alarm-feed").unwrap()(&data);
        assert!(failed.is_err());
        let generation = app.plugins.review_generation;
        let _ = app.update(Message::Plugin(Msg::Reviewed(generation, Arc::new(failed))));
        let shown = snapshot(&app);
        assert!(shown.review.is_none() && shown.review_error.is_none());
        assert!(shown.repo_error.is_some());
    }

    #[test]
    fn an_update_is_offered_only_when_signed_with_the_installed_plugins_key() {
        let Setup {
            mut app, net, key, ..
        } = setup();
        net.serve(
            TEAM,
            &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        fetch(&mut app);
        assert_eq!(snapshot(&app).rows[0].update.as_deref(), Some("0.2.0"));
        // The installed plugin is another publisher's (a repository added again under the same
        // name lists a plugin of the same name): no offer.
        app.plugins.list[0].installed.key = Some(TestKey::new(8).key_line());
        assert_eq!(snapshot(&app).rows[0].update, None);
        app.plugins.list[0].installed.key = None;
        assert_eq!(snapshot(&app).rows[0].update, None);
    }

    #[test]
    fn a_repository_signed_with_another_key_is_blocked() {
        let Setup { mut app, net, .. } = setup();
        net.serve(
            TEAM,
            &test_repo(&TestKey::new(9), "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        fetch(&mut app);
        let shown = snapshot(&app);
        let state = team(&shown);
        assert!(
            matches!(&state, RepoState::Failed(error) if error.blocks()),
            "{state:?}"
        );
        assert!(shown.plugins.is_empty() && shown.rows[0].update.is_none());
        assert!(app.repo_install_job("team", "alarm-feed").is_none());
    }

    #[test]
    fn adding_a_repository_pins_the_key_check_found() {
        let Setup { mut app, net, .. } = setup();
        let other = TestKey::new(5);
        let url = "https://plugins.example.com/new/";
        net.serve(
            url,
            &test_repo(&other, "New list", 1000, &[(V2, fixtures::WASM)]),
        );
        // A key typed that is not the repository's is refused.
        let job = app
            .repo_probe_job(url, Some(TestKey::new(6).key_line()))
            .unwrap();
        let _ = app.update(Message::Plugin(job()));
        let probe = snapshot(&app).probe.expect("a result");
        assert_eq!(probe, Err(RepoError::KeyMismatch.message()));
        let job = app.repo_probe_job(url, None).unwrap();
        assert!(
            app.repo_probe_job(url, None).is_none(),
            "one check at a time"
        );
        let _ = app.update(Message::Plugin(job()));
        let probe = snapshot(&app).probe.expect("a result").expect("found");
        assert_eq!(probe.key, other.key_line());
        assert_eq!((probe.name.as_str(), probe.plugins), ("New list", 1));
        // An answer the form forgot is dropped.
        let job = app.repo_probe_job(url, None).unwrap();
        let _ = app.plugin_request(Request::ClearProbe);
        let _ = app.update(Message::Plugin(job()));
        assert_eq!(snapshot(&app).probe, None);
        let _ = app.plugin_request(Request::AddRepo {
            name: "New".into(),
            url: url.into(),
            key: probe.key.clone(),
        });
        let def = app.plugins.repos.file.repos.last().unwrap().clone();
        assert_eq!(
            (def.id.as_str(), def.key.as_str()),
            ("new", probe.key.as_str())
        );
        let shown = snapshot(&app);
        assert!(shown
            .repos
            .iter()
            .any(|repo| repo.id == "new" && repo.state == RepoState::NotFetched));
        // The same address again is refused; removing takes it away.
        let _ = app.plugin_request(Request::AddRepo {
            name: "Again".into(),
            url: url.into(),
            key: probe.key,
        });
        assert_eq!(
            snapshot(&app).repo_error,
            Some(RepoError::UrlTaken.message())
        );
        // Not while a fetch runs (the daily check may have started after the question).
        app.plugins.repos.fetching = true;
        let _ = app.plugin_request(Request::RemoveRepo("new".into()));
        assert!(snapshot(&app).repos.iter().any(|repo| repo.id == "new"));
        app.plugins.repos.fetching = false;
        let _ = app.plugin_request(Request::RemoveRepo("new".into()));
        assert!(!snapshot(&app).repos.iter().any(|repo| repo.id == "new"));
        assert!(snapshot(&app).repo_error.is_none());
    }

    #[test]
    fn the_system_policy_holds_repositories_back_without_a_request() {
        let Setup {
            mut app, net, key, ..
        } = setup();
        net.serve(
            TEAM,
            &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        fetch(&mut app);
        let fetched = seen(&net).len();
        // No user repositories: "Check" asks nobody, the user's repository is blocked.
        let mut policy = crate::policy::Policy::unrestricted();
        policy.repos.user_repos = false;
        crate::policy::set_policy_for_test(policy);
        let job = app
            .repo_probe_job("https://plugins.example.com/new/", None)
            .unwrap();
        let _ = app.update(Message::Plugin(job()));
        assert!(matches!(snapshot(&app).probe, Some(Err(_))));
        let shown = snapshot(&app);
        assert!(matches!(team(&shown), RepoState::Blocked(_)));
        assert!(shown.plugins.is_empty());
        fetch(&mut app);
        assert_eq!(
            seen(&net).len(),
            fetched,
            "a blocked repository is not asked"
        );
        // No repositories at all: nothing starts.
        let mut policy = crate::policy::Policy::unrestricted();
        policy.repos.enabled = false;
        crate::policy::set_policy_for_test(policy);
        assert!(app.repo_fetch_job(false).is_none());
        assert!(snapshot(&app).plugins.is_empty());
        crate::policy::set_policy_for_test(crate::policy::Policy::unrestricted());
    }

    #[test]
    fn the_daily_check_is_off_at_first_and_then_fetches_once_a_day() {
        let Setup {
            mut app, net, key, ..
        } = setup();
        net.serve(
            TEAM,
            &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
        );
        app.plugins.repos.started = Instant::now().checked_sub(FIRST_CHECK);
        let _ = app.update(Message::Plugin(Msg::RepoTick));
        assert!(!app.plugins.repos.fetching, "off at first");
        let _ = app.plugin_request(Request::SetCheckDaily(true));
        assert!(snapshot(&app).check_daily);
        let _ = app.update(Message::Plugin(Msg::RepoTick));
        assert!(app.plugins.repos.fetching, "due a minute after the start");
        // Its answer tells of the update once.
        let generation = app.plugins.repos.generation;
        let msg = app.repo_fetch_job(false);
        assert!(msg.is_none(), "already fetching");
        app.plugins.repos.fetching = false;
        let job = app.repo_fetch_job(true).unwrap();
        let Msg::Fetched {
            generation: newer,
            at,
            results,
            ..
        } = job()
        else {
            panic!("a fetch answer");
        };
        assert!(newer > generation);
        app.repo_fetched(newer, true, at, &results);
        assert_eq!(
            app.plugins.repos.told,
            [("Alarm feed".into(), "0.2.0".into())]
        );
        // Not due again for a day.
        let _ = app.update(Message::Plugin(Msg::RepoTick));
        assert!(!app.plugins.repos.fetching);
        // A day on the wall clock is a day, also when the computer slept through most of it
        // (the monotonic clock stopped).
        let (last, last_secs) = app.plugins.repos.last_check.unwrap();
        app.plugins.repos.last_check = Some((last, last_secs - CHECK_EVERY.as_secs()));
        let _ = app.update(Message::Plugin(Msg::RepoTick));
        assert!(app.plugins.repos.fetching, "due after a day asleep");
    }

    /// Trusted sources (`plugin_app/trusted.rs`): installs and updates without the review.
    mod trusted {
        use std::path::Path;
        use std::sync::Arc;

        use super::{fetch, setup, Setup, TEAM, V2};
        use crate::plugin::actlog::Entry;
        use crate::plugin::install::{self, Origin};
        use crate::plugin::{fixtures, Right};
        use crate::plugin_app::Msg;
        use crate::policy::{self, Policy, TrustPolicy};
        use crate::repo_client::test_repo;
        use crate::settings_plugins::Request;
        use crate::{App, Message};

        /// Downloads V2 of "alarm-feed" from "Team" and hands its review to the application.
        fn review_update(app: &mut App, data: &Path) {
            let _ = app.plugin_request(Request::InstallFromRepo {
                repo: "team".into(),
                name: "alarm-feed".into(),
            });
            let review = app.repo_install_job("team", "alarm-feed").unwrap()(data);
            assert!(review.is_ok(), "{review:?}");
            let generation = app.plugins.review_generation;
            let _ = app.update(Message::Plugin(Msg::Reviewed(generation, Arc::new(review))));
        }

        fn trusted_lines(app: &App) -> Vec<Entry> {
            app.plugin_log()
                .into_iter()
                .filter(|entry| entry.trusted.is_some())
                .collect()
        }

        #[test]
        fn an_update_from_a_trusted_repository_needs_no_review_and_is_logged() {
            let Setup {
                mut app,
                net,
                data,
                key,
            } = setup();
            net.serve(
                TEAM,
                &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
            );
            fetch(&mut app);
            // Not trusted: the update asks (it adds the network right).
            review_update(&mut app, &data);
            assert!(app.plugins.review.is_some(), "the review is shown");
            assert!(trusted_lines(&app).is_empty());
            let _ = app.plugin_request(Request::CancelReview);
            // Trusted: installed at once, with what it asks for but the revoked status right.
            let _ = app.plugin_request(Request::SetRepoTrusted("team".into(), true));
            assert_eq!(app.plugin_snapshot().trusted.repos, ["team"]);
            assert!(app
                .plugins
                .repos
                .file
                .trusted
                .has_repo(TEAM, &key.key_line()));
            review_update(&mut app, &data);
            assert!(app.plugins.review.is_none(), "no review shown");
            assert!(app.plugin_snapshot().review.is_none());
            let lines = trusted_lines(&app);
            let rights: Vec<Right> = lines.iter().map(|entry| entry.right).collect();
            assert_eq!(rights.len(), 2, "{lines:?}");
            assert!(rights.contains(&Right::RuleEvents) && rights.contains(&Right::Network));
            assert!(lines.iter().all(|entry| entry.plugin == "alarm-feed"
                && entry.trusted.as_deref() == Some("repo.team")));
            // Stop trusting: one click, and the next update asks again.
            let _ = app.plugin_request(Request::SetRepoTrusted("team".into(), false));
            assert!(app.plugin_snapshot().trusted.repos.is_empty());
            review_update(&mut app, &data);
            assert!(app.plugins.review.is_some());
        }

        #[test]
        fn the_policy_can_forbid_trusted_sources() {
            let Setup {
                mut app,
                net,
                data,
                key,
            } = setup();
            net.serve(
                TEAM,
                &test_repo(&key, "Team", 1000, &[(V2, fixtures::WASM)]),
            );
            fetch(&mut app);
            let _ = app.plugin_request(Request::SetRepoTrusted("team".into(), true));
            policy::set_policy_for_test(Policy {
                trust: TrustPolicy {
                    sources: false,
                    ..TrustPolicy::unrestricted()
                },
                ..Policy::unrestricted()
            });
            review_update(&mut app, &data);
            assert!(
                app.plugins.review.is_some(),
                "the policy wins over the mark"
            );
            assert!(app.plugin_snapshot().trusted.repos.is_empty());
            // Nothing new can be marked while the policy forbids it.
            let _ = app.plugin_request(Request::SetKeyTrusted {
                key: key.key_line(),
                label: "Team".into(),
                on: true,
            });
            assert!(app.plugins.repos.file.trusted.keys.is_empty());
            // Limited to another repository: not trusted either.
            policy::set_policy_for_test(Policy {
                trust: TrustPolicy {
                    repos: Some(vec!["https://other.example/".into()]),
                    ..TrustPolicy::unrestricted()
                },
                ..Policy::unrestricted()
            });
            review_update(&mut app, &data);
            assert!(app.plugins.review.is_some());
            policy::set_policy_for_test(Policy::unrestricted());
        }

        #[test]
        fn a_file_signed_with_a_trusted_key_installs_without_review() {
            let Setup {
                mut app, data, key, ..
            } = setup();
            let review = |app: &mut App| {
                let bytes = key.plugin(V2, fixtures::WASM);
                let review = install::inspect_bytes(&bytes, Path::new("/v2.patina-plugin"), &data);
                assert_eq!(review.as_ref().unwrap().origin, Origin::File);
                let generation = app.plugins.review_generation;
                let _ = app.update(Message::Plugin(Msg::Reviewed(generation, Arc::new(review))));
            };
            review(&mut app);
            assert!(app.plugins.review.is_some(), "not trusted: the review");
            let _ = app.plugin_request(Request::CancelReview);
            let _ = app.plugin_request(Request::SetKeyTrusted {
                key: key.key_line(),
                label: "Team".into(),
                on: true,
            });
            assert_eq!(
                app.plugin_snapshot().trusted.keys,
                [(key.key_line(), "Team".to_owned())]
            );
            review(&mut app);
            assert!(app.plugins.review.is_none());
            let source = format!("key.{}", key.key_line());
            assert!(trusted_lines(&app)
                .iter()
                .all(|entry| entry.trusted.as_deref() == Some(source.as_str())));
            assert!(!trusted_lines(&app).is_empty());
            // A plugin of an export file always shows its review.
            app.plugins.imported = Some(crate::plugin_app::FromImport {
                granted: [Right::Status].into(),
                hosts: Default::default(),
                reads: Default::default(),
                waiting: 0,
            });
            review(&mut app);
            assert!(app.plugins.review.is_some());
            app.plugins.imported = None;
            let _ = app.plugin_request(Request::SetKeyTrusted {
                key: key.key_line(),
                label: String::new(),
                on: false,
            });
            assert!(app.plugin_snapshot().trusted.keys.is_empty());
        }

        #[test]
        fn removing_a_repository_forgets_its_trust() {
            let Setup { mut app, key, .. } = setup();
            let _ = app.plugin_request(Request::SetRepoTrusted("team".into(), true));
            assert!(app
                .plugins
                .repos
                .file
                .trusted
                .has_repo(TEAM, &key.key_line()));
            let _ = app.plugin_request(Request::RemoveRepo("team".into()));
            assert!(app.plugins.repos.file.trusted.repos.is_empty());
        }
    }
}
