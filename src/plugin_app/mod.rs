// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugins in the GUI app (plugin API 7).
//!
//! * [`Plugins`] (this file) is the state: the installed plugins and their state, the worker
//!   ([`patina_plugin_host::Runtime`]), the module registry with the contributions of the running
//!   plugins ([`patina_modules::Registry`], [`patina_docks::ActiveContributions`]), the bus of
//!   typed events, the trees plugins drew, the catalogue of their texts.
//! * `api.rs` is what a plugin may call (`HostApi`); `convert.rs` turns what it registered into
//!   dock contributions; `rights_gate.rs` (crate level) is the gate in front of every call.
//! * `app.rs` is the glue to [`crate::App`]: loading in the background, the tick that delivers
//!   requests, events and timers, the commands, and the answers of plugin calls.
//! * `view.rs` draws what a plugin contributes into the shell (sidebar view, bar items, menu).
//! * `page.rs` is the Plugins page of the settings: install review, consent, enable, remove.
//!
//! No call into a plugin is ever made on the UI thread: a call is a job for a thread that waits
//! for the worker (`Runtime::call` blocks), its answer comes back as a message.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use patina_docks::ActiveContributions;
use patina_events::{Bus, Event, EventKind, Filter, Subscriber};
use patina_fluent::{Catalog, Locale};
use patina_ids::{ModuleId, PluginId, Right};
use patina_modules::{Kind as ModuleKind, ModuleManifest, Registry};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::{Allowed, Budget, Call, CallError, LuaPlugin, Reply, Runtime, WasmPlugin};

use crate::plugin::archive::Package;
use crate::plugin::install::Installed;
use crate::plugin::manifest::Entry;
use crate::plugin::net::{parse_host_entry, Fetcher};
use crate::plugin::secret::SecretStore;
use crate::plugin_ui::UiState;
use crate::rights_gate::{AppGate, Consented, Engine, RightsApp};

mod api;
mod app;
mod convert;
mod files;
pub(crate) mod marks;
pub(crate) mod page;
mod panes;
mod patina_run;
pub(crate) mod producers;
pub(crate) mod repos;
mod send;
pub(crate) mod view;
pub use panes::PaneOpen;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_71;
#[cfg(test)]
mod tests_files;
#[cfg(test)]
mod tests_net;
#[cfg(test)]
mod tests_page71;

pub(crate) use api::Request;
#[cfg(test)]
pub(crate) use app::run_calls;
pub(crate) use convert::global;

/// How often the UI looks for requests of plugins, due timers and events to deliver.
pub const TICK: Duration = Duration::from_millis(100);
/// How long a caller of the worker waits for a call: the plugin's own time limit is shorter.
pub const CALL_WAIT: Duration = Duration::from_secs(8);
/// How long the worker may take to link and start a compiled component (the compile itself has its
/// own limit, `patina_plugin_host::limits::COMPILE_LIMIT`).
pub const LOAD_WAIT: Duration = Duration::from_secs(30);
/// The time limit of one call into a plugin, in ticks of 100 ms (host functions included).
pub const CALL_TICKS: u64 = 50;
/// Events that wait for a plugin that is still busy with the last ones; more are dropped (the
/// bus does the same with its own queue).
pub const MAX_HELD: usize = 256;
/// Notices of plugins that wait for the toast slot; more are dropped.
pub const MAX_HELD_TOASTS: usize = 8;
/// Requests of running plugins the UI takes on one tick (the rest wait for the next one).
pub const TAKEN_PER_TICK: usize = 256;
/// After this many failed calls in a row a plugin is stopped until it is switched on again.
pub const MAX_FAILURES: u32 = 5;

/// The size a view of a bar item gets.
pub const ITEM_SIZE: wit::ViewSize = wit::ViewSize {
    width: 320,
    height: 28,
};

/// The budget of a call (the limits of the product, with the time limit of the app).
pub fn budget() -> Budget {
    Budget {
        ticks: CALL_TICKS,
        ..Budget::default()
    }
}

/// What a tree belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TreeKind {
    /// A sidebar view.
    View,
    /// A bar item with the content `view`.
    Item,
    /// A pane of a pane type (the id is the pane's number).
    Pane,
}

/// The identity of one tree a plugin drew.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TreeKey {
    pub plugin: String,
    pub kind: TreeKind,
    /// The local id of the view or item, the kind of the pane type for `Pane` (with the pane's
    /// number after a `#`).
    pub id: String,
}

impl TreeKey {
    pub fn view(plugin: &str, id: &str) -> TreeKey {
        TreeKey {
            plugin: plugin.to_owned(),
            kind: TreeKind::View,
            id: id.to_owned(),
        }
    }

    pub fn item(plugin: &str, id: &str) -> TreeKey {
        TreeKey {
            plugin: plugin.to_owned(),
            kind: TreeKind::Item,
            id: id.to_owned(),
        }
    }

    pub fn pane(plugin: &str, kind: &str, pane: u64) -> TreeKey {
        TreeKey {
            plugin: plugin.to_owned(),
            kind: TreeKind::Pane,
            id: format!("{kind}#{pane}"),
        }
    }
}

/// The messages of the plugin layer.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// The folder of the plugins was read.
    Listed(Vec<Installed>, Vec<String>),
    /// A plugin was loaded and its `init` ran (the texts of the plugin), or it failed.
    Loaded {
        id: String,
        /// The run this load belongs to (`Plugin::instance`): the result of an earlier run is
        /// never applied to a later one.
        instance: u64,
        result: Result<Vec<(String, String)>, String>,
    },
    /// Every 100 ms while a plugin runs.
    Tick,
    /// The answers of calls into plugins.
    Answered(Vec<Answer>),
    /// The user did something in a tree of a plugin.
    Ui {
        key: TreeKey,
        msg: crate::plugin_ui::UiMsg,
    },
    /// The pause after typing in an input of a plugin ended.
    InputDue { key: TreeKey, seq: u64 },
    /// The close button of a plugin's pane.
    ClosePane(u64),
    /// The divider between the tree and the terminal of a pane moved by this fraction.
    PaneSplit(u64, f32),
    /// A button of a hover card: the command of the plugin; `text` is the marked text.
    Card {
        plugin: String,
        command: String,
        text: String,
        /// The arguments the plugin put on the button of a card it built at run time (API 7.1).
        args: Vec<(String, String)>,
    },
    /// The Plugins page of the settings.
    Page(page::Msg),
}

/// What a plugin is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Switched off (or not started: the safe mode).
    Off,
    /// Being loaded.
    Loading,
    Running,
    /// Could not be loaded or was stopped; the reason is shown on the plugin's page.
    Failed(String),
}

/// One installed plugin.
pub struct Plugin {
    pub installed: Installed,
    pub state: State,
    pub api: Option<Arc<api::PluginApi>>,
    /// Failed calls in a row.
    pub failures: u32,
    /// How long the plugin ran lately (see [`Used`]).
    pub used: Used,
    /// The number of the current run: every load counts one up (`Plugins::prepare_load`), so
    /// answers, requests and results of an earlier run, of the same plugin switched off and on
    /// again, are told apart. 0: not loaded.
    pub instance: u64,
    /// The same number for the load running on its own thread, which looks whether it is still
    /// the run the app wants (0 once the plugin is stopped).
    live: Arc<std::sync::atomic::AtomicU64>,
}

/// The time one plugin may hold the worker, which all plugins share: no more than
/// [`HOG_SHARE`] of any [`HOG_WINDOW`]. A plugin that runs just under the limit of a call, again
/// and again, is stopped like one that fails.
pub const HOG_WINDOW: Duration = Duration::from_secs(30);
pub const HOG_SHARE: Duration = Duration::from_secs(15);

/// The calls of a plugin in the last [`HOG_WINDOW`] and how long each ran.
#[derive(Clone, Debug, Default)]
pub struct Used(std::collections::VecDeque<(std::time::Instant, Duration)>);

impl Used {
    /// Notes a call that ended `now` after `took`; true when the plugin has used more than its
    /// share of the window.
    pub fn add(&mut self, now: std::time::Instant, took: Duration) -> bool {
        self.0.push_back((now, took));
        while self
            .0
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > HOG_WINDOW)
        {
            self.0.pop_front();
        }
        self.0.iter().map(|(_, d)| *d).sum::<Duration>() > HOG_SHARE
    }
}

impl Plugin {
    pub fn id(&self) -> &str {
        self.installed.id()
    }

    pub fn title(&self) -> &str {
        &self.installed.package.manifest.name
    }

    pub fn is_lua(&self) -> bool {
        matches!(self.installed.package.manifest.entry, Entry::Script(_))
    }

    pub fn running(&self) -> bool {
        self.state == State::Running
    }
}

/// Why a call was made, for what to do with its answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Event,
    Command,
    Ui,
    Tree(TreeKey),
    /// The screen of a pane was handed to the plugin for `marks`.
    Marks {
        pane: u64,
        shown: crate::plugin_marks::code::Shown,
    },
    /// The plugin was asked for the card of a mark.
    Hover {
        pane: u64,
        id: String,
        text: String,
    },
}

/// The answer of one call.
#[derive(Clone, Debug)]
pub struct Answer {
    pub plugin: PluginId,
    /// The run of the plugin the call was made for; an answer of an earlier run is dropped.
    pub instance: u64,
    pub why: Why,
    pub result: Result<Reply, CallError>,
    /// How long the plugin itself ran (not the time it waited in the queue).
    pub took: Duration,
}

/// What the plugins need from the outside; tests put fakes in.
pub struct Deps {
    pub engine: Arc<dyn Engine>,
    pub secrets: Arc<dyn SecretStore>,
    pub net: Arc<dyn Fetcher>,
}

impl Deps {
    #[cfg(not(test))]
    pub fn production() -> Deps {
        Deps {
            engine: Arc::new(RightsApp),
            secrets: Arc::new(crate::keyring::Keyring::session()),
            net: Arc::new(crate::plugin_net::Net::new()),
        }
    }
}

/// The state of all plugins of the app.
pub struct Plugins {
    pub data_dir: Option<PathBuf>,
    /// `plugin-repos.toml` (`None`: no config folder; the repositories cannot be changed).
    pub repos_file: Option<PathBuf>,
    /// When the repositories are looked at next for the daily look (only those the user chose it
    /// for, and only after a day since the last one: see `repos::daily_check`).
    pub daily_next: std::time::Instant,
    /// The safe mode (`--no-plugins`): nothing is loaded.
    pub safe_mode: bool,
    /// The switch "Plugins" in the settings is off.
    pub off: bool,
    pub list: Vec<Plugin>,
    /// Folders that could not be used, one line each.
    pub problems: Vec<String>,
    runtime: Option<Runtime>,
    gate: Arc<AppGate>,
    deps: Deps,
    requests: mpsc::Receiver<api::Queued>,
    requests_tx: mpsc::Sender<api::Queued>,
    /// The runs counted so far (see [`Plugin::instance`]).
    runs: u64,
    waiting: api::Waiting,
    registry: Registry,
    pub active: ActiveContributions,
    bus: Bus,
    /// The kinds of events each plugin subscribed to.
    subscribed: BTreeMap<String, BTreeSet<EventKind>>,
    pub trees: BTreeMap<TreeKey, UiState>,
    /// What the counter items of the bars show, by their channel (`plugin.<id>.<item>`).
    pub counters: BTreeMap<String, crate::plugin::counter::Reading>,
    catalog: Catalog,
    /// Plugins with events under way, with the run they were handed to: a plugin gets its events
    /// one batch at a time, in order, and a slow one holds up only itself (`held`).
    pub events_busy: BTreeMap<PluginId, u64>,
    /// Events for plugins that are busy, in order; at most [`MAX_HELD`] per plugin.
    held: Vec<(PluginId, wit::Event)>,
    /// The listing of the folder is under way.
    pub listing: bool,
    /// Typed text of an input waits for its pause: the newest event of a tree.
    pub pending_input: BTreeMap<TreeKey, (u64, wit::UiEvent)>,
    pub input_seq: u64,
    /// What the panes looked like at the last look (see `App::plugin_poll_events`).
    pub seen: Option<Seen>,
    /// Counts the changes of the contributions: the settings page builds its schema again when
    /// it differs from what the page saw.
    pub generation: u64,
    /// The generation the settings page was built for (`u64::MAX`: none yet).
    pub page_seen: u64,
    /// The generation the terminal marks were built for.
    pub marks_seen: u64,
    /// The mark rules of the running plugins (`None`: there are none).
    marker: Option<crate::plugin_marks::Marker>,
    /// Events for one plugin only (the user's rules hand them over), delivered on the next tick.
    direct: Vec<(PluginId, wit::Event)>,
    /// Notices of plugins that wait for the slot of the toast while one of the system is shown.
    pub(crate) held_toasts: std::collections::VecDeque<(PluginId, String)>,
    /// How much a plugin may type into panes, by plugin.
    sends: BTreeMap<String, crate::ratelimit::RateLimit>,
    /// How often a plugin opens its own sidebar view by itself, by plugin.
    opens: BTreeMap<String, crate::ratelimit::RateLimit>,
    /// The plugins that listen for `locale.changed`.
    locale_listeners: BTreeSet<String>,
    /// The marks plugins decided in code, by pane and plugin (see `marks.rs`).
    pub(crate) code_marks: BTreeMap<(u64, String), crate::plugin_marks::CodeMarks>,
    pub(crate) code_jobs: marks::CodeJobs,
    /// Plugins that build a card now, and how often they may.
    pub(crate) hover_busy: BTreeSet<String>,
    hover_limits: BTreeMap<String, crate::ratelimit::RateLimit>,
    /// Output counted per pane when it was last looked at (see `producers.rs`).
    pub(crate) output_seen: BTreeMap<u64, producers::OutputSeen>,
    /// Runs of Patina commands that wait for the user (see `patina_run.rs`).
    pub(crate) patina_held: Vec<patina_run::Held>,
}

impl Plugins {
    /// No plugins at all (the safe mode, tests, windows before the listing).
    pub fn none() -> Plugins {
        Plugins::new(None, true, Deps::inert())
    }

    pub fn new(data_dir: Option<PathBuf>, safe_mode: bool, deps: Deps) -> Plugins {
        let (requests_tx, requests) = mpsc::channel();
        let gate = Arc::new(AppGate::new(deps.engine.clone()));
        let check_gate = gate.clone();
        let registry = Registry::new(Box::new(move |module: &ModuleId, right: &Right| {
            module
                .as_str()
                .strip_prefix("plugin.")
                .is_some_and(|id| check_gate.granted(&PluginId(id.to_owned()), right.as_str()))
        }));
        Plugins {
            data_dir,
            repos_file: repos::path(),
            daily_next: std::time::Instant::now() + std::time::Duration::from_secs(120),
            safe_mode,
            off: false,
            list: Vec::new(),
            problems: Vec::new(),
            runtime: None,
            gate,
            deps,
            requests,
            requests_tx,
            runs: 0,
            waiting: api::Waiting::default(),
            registry,
            active: ActiveContributions::default(),
            bus: Bus::new(),
            subscribed: BTreeMap::new(),
            trees: BTreeMap::new(),
            counters: BTreeMap::new(),
            catalog: Catalog::new(Locale::new("en")),
            events_busy: BTreeMap::new(),
            held: Vec::new(),
            listing: false,
            pending_input: BTreeMap::new(),
            input_seq: 0,
            seen: None,
            generation: 0,
            page_seen: u64::MAX,
            marks_seen: 0,
            marker: None,
            direct: Vec::new(),
            held_toasts: std::collections::VecDeque::new(),
            sends: BTreeMap::new(),
            opens: BTreeMap::new(),
            locale_listeners: BTreeSet::new(),
            code_marks: BTreeMap::new(),
            code_jobs: BTreeMap::new(),
            hover_busy: BTreeSet::new(),
            hover_limits: BTreeMap::new(),
            output_seen: BTreeMap::new(),
            patina_held: Vec::new(),
        }
    }

    /// The network client of the plugins (the repositories use it too).
    pub fn net(&self) -> Arc<dyn Fetcher> {
        self.deps.net.clone()
    }

    pub fn find(&self, id: &str) -> Option<&Plugin> {
        self.list.iter().find(|p| p.id() == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Plugin> {
        self.list.iter_mut().find(|p| p.id() == id)
    }

    /// Whether anything runs or loads (the tick is needed).
    pub fn busy(&self) -> bool {
        self.list
            .iter()
            .any(|p| matches!(p.state, State::Running | State::Loading))
    }

    /// The worker, started when the first plugin loads.
    fn runtime(&mut self) -> Result<Runtime, String> {
        if let Some(r) = &self.runtime {
            return Ok(r.clone());
        }
        let r = Runtime::start().map_err(|e| format!("the plugin worker did not start: {e}"))?;
        self.runtime = Some(r.clone());
        Ok(r)
    }

    /// The text of a message of the plugin, in the language of the app (the id itself if the
    /// plugin has no such message).
    pub fn text(&self, plugin: &str, id: &str) -> String {
        self.text_with(plugin, id, patina_fluent::Args::new())
    }

    /// [`Self::text`] with arguments.
    pub fn text_with(&self, plugin: &str, id: &str, args: patina_fluent::Args) -> String {
        let locale = match crate::i18n::language() {
            crate::i18n::Lang::De => Locale::new("de"),
            crate::i18n::Lang::En => Locale::new("en"),
        };
        crate::cleantext::one_line(&self.catalog.tr(
            &locale,
            &ModuleId(format!("plugin.{plugin}")),
            id,
            &args,
        ))
    }

    /// What `listing` found (the folder was read in the background).
    pub fn set_listed(&mut self, installed: Vec<Installed>, problems: Vec<String>) {
        self.listing = false;
        self.problems = problems;
        // Plugins that run keep running (a second listing after an install).
        let old: BTreeMap<String, Plugin> = std::mem::take(&mut self.list)
            .into_iter()
            .map(|p| (p.id().to_owned(), p))
            .collect();
        let mut old = old;
        for installed in installed {
            let id = installed.id().to_owned();
            match old.remove(&id) {
                Some(mut p)
                    if installed.package == p.installed.package
                        && installed.consent == p.installed.consent =>
                {
                    p.installed = installed;
                    self.list.push(p);
                }
                other => {
                    // A new version: the old one is unloaded first.
                    if let Some(old) = other {
                        self.stop(&old.installed.package.manifest.id);
                    }
                    self.list.push(Plugin {
                        installed,
                        state: State::Off,
                        api: None,
                        failures: 0,
                        used: Used::default(),
                        instance: 0,
                        live: Arc::default(),
                    });
                }
            }
        }
        for gone in old.into_keys() {
            self.stop(&gone);
        }
    }

    /// The consent of a plugin as the gate takes it.
    fn consented(installed: &Installed) -> Consented {
        let consent = &installed.consent;
        let targets = consent
            .targets
            .iter()
            .filter_map(|t| {
                let (name, host) = t.split_once('=')?;
                let host = parse_host_entry(host)?;
                Some((name.to_owned(), format!("{}:{}", host.name, host.port)))
            })
            .collect();
        Consented {
            lua: matches!(installed.package.manifest.entry, Entry::Script(_)),
            rights: if consent.enabled {
                consent.granted.clone()
            } else {
                BTreeSet::new()
            },
            targets,
            commands: installed
                .package
                .manifest
                .patina_commands
                .iter()
                .cloned()
                .collect(),
        }
    }

    /// The user changed a `net_target` setting of a running plugin: the gate and the policy see
    /// the new address (and no longer the old one).
    pub fn refresh_net_targets(&self, id: &str) {
        let Some(p) = self.find(id) else { return };
        let Some(api) = &p.api else { return };
        let mut consented = Self::consented(&p.installed);
        consented
            .targets
            .extend(Self::typed_targets(&p.installed, api));
        self.gate.set(&PluginId(id.to_owned()), consented);
    }

    /// The addresses the user typed, for the `net_target` settings whose schema the user approved
    /// at install (the tick in the review) and that still fit it.
    fn typed_targets(installed: &Installed, api: &api::PluginApi) -> BTreeMap<String, String> {
        let ids = installed.package.manifest.net_target_ids();
        api.net_targets()
            .into_iter()
            .filter(|(key, _)| {
                ids.get(key)
                    .is_some_and(|id| installed.consent.targets.contains(id))
            })
            .collect()
    }

    /// Everything a load needs, made on the UI thread (it touches nothing slow): `None` when the
    /// plugin is not to run.
    pub fn prepare_load(&mut self, id: &str) -> Option<LoadJob> {
        if self.safe_mode || self.off {
            return None;
        }
        let runtime = match self.runtime() {
            Ok(r) => r,
            Err(e) => {
                if let Some(p) = self.find_mut(id) {
                    p.state = State::Failed(e);
                }
                return None;
            }
        };
        let plugin = self.find(id)?;
        if !plugin.installed.enabled() || matches!(plugin.state, State::Running | State::Loading) {
            return None;
        }
        let installed = plugin.installed.clone();
        let manifest = Arc::new(installed.package.manifest.clone());
        let plugin_id = PluginId(id.to_owned());
        let mut consented = Self::consented(&installed);
        let allowed = Allowed::from_rights(
            &consented
                .rights
                .iter()
                .map(|r| Right(r.clone()))
                .collect::<Vec<_>>(),
        );
        let data_dir = self.data_dir.clone();
        let store = match &data_dir {
            Some(dir) => crate::plugin::store::open(dir, id, crate::plugin::store::MAX_TOTAL),
            None => crate::plugin::store::Store::memory(id, crate::plugin::store::MAX_TOTAL),
        };
        let values = match &data_dir {
            Some(dir) => crate::plugin::values::Values::load(dir, &manifest).0,
            None => crate::plugin::values::Values::defaults(&manifest),
        };
        self.waiting.reset(id);
        self.runs += 1;
        let instance = self.runs;
        let api = api::PluginApi::new(api::Parts {
            manifest: manifest.clone(),
            key: installed.package.signer.clone(),
            store,
            values,
            data_dir,
            secrets: self.deps.secrets.clone(),
            net: self.deps.net.clone(),
            approved: installed.consent.targets.iter().cloned().collect(),
            ui: self.requests_tx.clone(),
            waiting: self.waiting.clone(),
            instance,
        });
        // The addresses the user typed are targets too (checked against their schemas).
        consented
            .targets
            .extend(Self::typed_targets(&installed, &api));
        self.gate.set(&plugin_id, consented);
        let l10n = installed
            .package
            .files
            .iter()
            .filter(|(name, _)| name.starts_with("l10n/"))
            .map(|(name, bytes)| (name.clone(), String::from_utf8_lossy(bytes).into_owned()))
            .collect();
        let mut live = Arc::default();
        if let Some(p) = self.find_mut(id) {
            p.state = State::Loading;
            p.api = Some(api.clone());
            p.failures = 0;
            p.instance = instance;
            p.live.store(instance, std::sync::atomic::Ordering::SeqCst);
            live = p.live.clone();
        }
        Some(LoadJob {
            instance,
            live,
            runtime,
            id: plugin_id,
            package: installed.package,
            allowed,
            api,
            gate: self.gate.clone(),
            l10n,
        })
    }

    /// The result of a load (and `init`) of the run `instance`: the plugin runs and its
    /// contributions are taken, or it failed with a reason. The result of an earlier run (the
    /// plugin was switched off and on again while it loaded) is not applied to the later one.
    pub fn finish_load(
        &mut self,
        id: &str,
        instance: u64,
        result: Result<Vec<(String, String)>, String>,
    ) {
        let current = self
            .find(id)
            .is_some_and(|p| p.instance == instance && p.state == State::Loading);
        let Some(api) = self
            .find(id)
            .and_then(|p| p.api.clone())
            .filter(|_| current)
        else {
            // Switched off (or removed, or started again) while it loaded. When nothing runs or
            // loads under this name now, the worker that the load made has no owner and no one
            // to ask for anything; it goes. A later run owns the worker of its own.
            let owned = self
                .find(id)
                .is_some_and(|p| matches!(p.state, State::Running | State::Loading));
            if !owned {
                if let Some(runtime) = &self.runtime {
                    runtime.unload(&PluginId(id.to_owned()));
                }
            }
            return;
        };
        let outcome = result.and_then(|l10n| {
            let declared = api.declared().ok_or_else(|| {
                "the plugin did not register its contributions in init".to_owned()
            })?;
            Ok((l10n, declared))
        });
        match outcome {
            Ok((l10n, declared)) => {
                let module = ModuleId(format!("plugin.{id}"));
                self.catalog.remove_module(&module);
                self.counters.extend(declared.counters);
                for (name, text) in l10n {
                    let lang = name
                        .trim_start_matches("l10n/")
                        .trim_end_matches(".ftl")
                        .to_owned();
                    // A file that does not parse is left out; the others are used.
                    let _ = self.catalog.add(&module, &Locale::new(&lang), &text);
                }
                let manifest = &api.manifest();
                let added = self.registry.add(ModuleManifest {
                    id: module.clone(),
                    title: patina_ids::MsgRef::new("plugin-title"),
                    summary: patina_ids::MsgRef::new("plugin-summary"),
                    default_on: false,
                    contributes: declared.docks,
                    needs: Vec::new(),
                    kind: ModuleKind::Plugin,
                });
                let switched = added.map_err(|e| e.to_string()).and_then(|()| {
                    self.registry
                        .set_enabled(&module, true)
                        .map_err(|e| e.to_string())
                });
                let _ = manifest;
                match switched {
                    Ok(_) => {
                        if let Some(p) = self.find_mut(id) {
                            p.state = State::Running;
                        }
                        self.rebuild();
                    }
                    Err(e) => self.fail(id, format!("its contributions were refused: {e}")),
                }
            }
            Err(reason) => self.fail(id, reason),
        }
    }

    /// A plugin published `data` on its channel `name`: when that is the channel of one of its
    /// counters, the counter shows it. Anything else (and data that is no number) changes nothing.
    pub fn counter_update(&mut self, plugin: &str, name: &str, data: &str) -> bool {
        let channel = format!("plugin.{plugin}.{name}");
        // An item with several counters takes a list.
        let several: Vec<String> = (0..crate::plugin::counter::MAX_COUNTERS)
            .map(|i| crate::plugin::counter::slot(&channel, i))
            .take_while(|slot| self.counters.contains_key(slot))
            .collect();
        if !several.is_empty() {
            let before: Vec<_> = several.iter().map(|s| self.counters[s].clone()).collect();
            return match crate::plugin::counter::parse_list(data, &before) {
                Some(after) if after != before => {
                    for (slot, reading) in several.iter().zip(after) {
                        self.counters.insert(slot.clone(), reading);
                    }
                    true
                }
                _ => false,
            };
        }
        let Some(reading) = self.counters.get_mut(&channel) else {
            return false;
        };
        match crate::plugin::counter::parse(data, reading.color) {
            Some(new) if new != *reading => {
                *reading = new;
                true
            }
            _ => false,
        }
    }

    /// The plugin is stopped with a reason.
    pub fn fail(&mut self, id: &str, reason: String) {
        self.unload(id);
        if let Some(p) = self.find_mut(id) {
            p.state = State::Failed(reason);
        }
    }

    /// Switches a plugin off and forgets what it contributed. Its store is flushed.
    pub fn stop(&mut self, id: &str) {
        self.unload(id);
        if let Some(p) = self.find_mut(id) {
            p.state = State::Off;
        }
    }

    fn unload(&mut self, id: &str) {
        let plugin_id = PluginId(id.to_owned());
        if let Some(runtime) = &self.runtime {
            runtime.unload(&plugin_id);
        }
        if let Some(p) = self.find_mut(id) {
            if let Some(api) = p.api.take() {
                api.stop();
            }
            // Nothing of this run counts any more: answers, requests and a load that is still
            // under way find another number (or none).
            p.instance = 0;
            p.live.store(0, std::sync::atomic::Ordering::SeqCst);
        }
        self.gate.forget(&plugin_id);
        self.bus.unsubscribe_plugin(&plugin_id);
        self.subscribed.remove(id);
        self.locale_listeners.remove(id);
        self.events_busy.remove(&plugin_id);
        self.held.retain(|(held, _)| *held != plugin_id);
        self.direct.retain(|(to, _)| *to != plugin_id);
        self.held_toasts.retain(|(from, _)| *from != plugin_id);
        self.patina_held.retain(|held| held.plugin != plugin_id);
        self.trees.retain(|k, _| k.plugin != id);
        let own = format!("plugin.{id}.");
        self.counters
            .retain(|channel, _| !channel.starts_with(&own));
        let module = ModuleId(format!("plugin.{id}"));
        let _ = self.registry.remove(&module);
        self.catalog.remove_module(&module);
        self.rebuild();
        crate::rights_app::subject_gone(&patina_rights::Subject::Plugin(plugin_id.clone()));
        crate::rights_app::subject_gone(&patina_rights::Subject::Lua(plugin_id));
    }

    /// The contributions of the running plugins, after a change.
    pub fn rebuild(&mut self) {
        self.active = self.registry.active();
        self.apply_enabled_by();
        let _ = self.registry.refresh();
        self.generation += 1;
        self.marker = Some(crate::plugin_marks::Marker::new(
            self.active.marks.iter().map(|m| crate::plugin_marks::Spec {
                owner: m.owner.0.clone(),
                id: m.value.id.clone(),
                pattern: m.value.pattern.as_str().to_owned(),
                color: m.value.style.color.clone(),
                applies: m.value.applies.clone(),
                line: match m.value.style.underline {
                    patina_docks::Underline::Dotted => crate::plugin_marks::Line::Dotted,
                    patina_docks::Underline::Dashed => crate::plugin_marks::Line::Dashed,
                    patina_docks::Underline::Wavy => crate::plugin_marks::Line::Wavy,
                    patina_docks::Underline::Solid => crate::plugin_marks::Line::Solid,
                    patina_docks::Underline::None if m.value.style.fill.is_some() => {
                        crate::plugin_marks::Line::Solid
                    }
                    patina_docks::Underline::None => crate::plugin_marks::Line::None,
                },
                hover: m.value.hover.clone(),
            }),
        ))
        .filter(|m| !m.is_empty());
    }

    /// Takes out the contributions a plugin's own switch turned off (`[docks.enabled_by]` of
    /// plugin.toml, API 7.1: a flag setting). The plugin registered them; the switch decides
    /// whether Patina shows them. A bool is all there is to read: nothing the plugin computes.
    fn apply_enabled_by(&mut self) {
        // (kind, id) of what is off; ids of views, panes and commands are global, the others
        // local to their owner.
        let mut off: Vec<(String, String, String)> = Vec::new();
        for p in &self.list {
            let Some(api) = &p.api else { continue };
            let plugin = PluginId(p.id().to_owned());
            for (key, setting) in &p.installed.package.manifest.docks.enabled_by {
                if !matches!(
                    api.setting(setting),
                    Some(crate::plugin::manifest::SettingValue::Flag(false))
                ) {
                    continue;
                }
                let Some((kind, id)) = key.split_once('.') else {
                    continue;
                };
                let owner = format!("plugin.{}", plugin.0);
                // `plugin_item_views` and the marks use local ids; views, panes and commands the
                // global ones.
                let id = match kind {
                    "sidebar" | "pane" | "command" => convert::global(&plugin, id),
                    _ => id.to_owned(),
                };
                off.push((owner, kind.to_owned(), id));
            }
        }
        if off.is_empty() {
            return;
        }
        let is_off = |owner: &patina_ids::ModuleId, kind: &str, id: &str| {
            off.iter()
                .any(|(o, k, i)| o == owner.as_str() && k == kind && i == id)
        };
        let a = &mut self.active;
        a.views
            .retain(|v| !is_off(&v.owner, "sidebar", v.value.id.as_str()));
        a.pane_types
            .retain(|v| !is_off(&v.owner, "pane", v.value.kind.as_str()));
        a.header_items
            .retain(|v| !is_off(&v.owner, "pane_header", &v.value.id));
        a.footer_items
            .retain(|v| !is_off(&v.owner, "pane_footer", &v.value.id));
        a.top_items
            .retain(|v| !is_off(&v.owner, "topbar", &v.value.id));
        a.status_items
            .retain(|v| !is_off(&v.owner, "statusbar", &v.value.id));
        a.marks.retain(|v| !is_off(&v.owner, "mark", &v.value.id));
        a.hovers.retain(|v| !is_off(&v.owner, "hover", &v.value.id));
        a.menu.retain(|v| !is_off(&v.owner, "menu", &v.value.id));
        let gone: Vec<(patina_ids::ModuleId, String)> = a
            .commands
            .iter()
            .filter(|v| is_off(&v.owner, "command", v.value.id.as_str()))
            .map(|v| (v.owner.clone(), v.value.id.as_str().to_owned()))
            .collect();
        a.commands
            .retain(|v| !is_off(&v.owner, "command", v.value.id.as_str()));
        a.bindings.retain(|b| {
            !gone
                .iter()
                .any(|(o, c)| *o == b.owner && c == b.value.command.as_str())
        });
        // A menu entry or a bar button of a command that is off has nothing to run.
        a.menu.retain(|m| {
            !gone
                .iter()
                .any(|(o, c)| *o == m.owner && c == m.value.command.as_str())
        });
    }

    /// The marks of the plugins in the terminal text.
    pub fn marks(&self) -> Option<&crate::plugin_marks::Marker> {
        self.marker.as_ref()
    }

    /// Takes the requests of plugins waiting for the UI thread, at most [`TAKEN_PER_TICK`].
    ///
    /// A request of a run that is over (its plugin was stopped, or stopped and started again
    /// after the request was made) is taken from the queue and dropped: it never runs, and it
    /// does not count against the limit. Otherwise the requests a stopped plugin left behind
    /// would hold up those of the running ones, and an empty answer would not mean that
    /// nothing waits.
    pub fn take_requests(&self) -> Vec<Request> {
        let mut taken = Vec::new();
        while taken.len() < TAKEN_PER_TICK {
            let Ok(queued) = self.requests.try_recv() else {
                break;
            };
            self.waiting.left(&queued.request.plugin().0);
            if queued.instance != 0 && queued.instance == self.instance_of(queued.request.plugin())
            {
                taken.push(queued.request);
            }
        }
        taken
    }

    /// The number of the current run of a plugin (0: it is not loaded).
    pub fn instance_of(&self, plugin: &PluginId) -> u64 {
        self.find(&plugin.0).map_or(0, |p| p.instance)
    }

    /// Tells the plugin that a pane of its own closed (the event `pane.closed` with its `kind`),
    /// also when it did not subscribe: a plugin must be able to let go of what the pane held.
    /// Only the plugin that owns the pane hears of it, and only while it runs; a plugin that
    /// listens to `pane.closed` and may hear it gets the event from the bus and not twice.
    pub fn pane_closed(&mut self, plugin: &str, local_kind: &str, pane: u64) {
        let id = PluginId(plugin.to_owned());
        if !self.find(plugin).is_some_and(Plugin::running) {
            return;
        }
        let hears_anyway = self
            .subscribed
            .get(plugin)
            .is_some_and(|kinds| kinds.contains(&EventKind::PaneClosed))
            && self.gate.granted(&id, "events.pane");
        if hears_anyway || self.direct.len() >= 64 {
            return;
        }
        self.direct.push((
            id.clone(),
            wit::Event {
                kind: EventKind::PaneClosed.name().to_owned(),
                pane: Some(pane),
                data: serde_json::json!({ "kind": convert::global(&id, local_kind) }).to_string(),
            },
        ));
    }

    /// A notice of a plugin waits for the slot of the toast.
    pub fn hold_toast(&mut self, plugin: &PluginId, text: String) {
        if self.held_toasts.len() < MAX_HELD_TOASTS {
            self.held_toasts.push_back((plugin.clone(), text));
        }
    }

    /// A kind of event a plugin wants (the gate checks the right when the event is delivered).
    pub fn subscribe(&mut self, plugin: &PluginId, kinds: &[String]) {
        if kinds
            .iter()
            .any(|k| k == patina_plugin_host::limits::LOCALE_EVENT)
        {
            self.locale_listeners.insert(plugin.0.clone());
        }
        let lua = self.find(&plugin.0).is_some_and(Plugin::is_lua);
        let set = self.subscribed.entry(plugin.0.clone()).or_default();
        set.extend(kinds.iter().filter_map(|k| EventKind::parse(k)));
        let who = if lua {
            Subscriber::Lua(plugin.clone())
        } else {
            Subscriber::Plugin(plugin.clone())
        };
        self.bus.unsubscribe_owner(&who);
        let _ = self.bus.subscribe(who, Filter::kinds(set.iter().copied()));
    }

    /// Whether any plugin listens to events.
    pub fn listening(&self) -> bool {
        self.bus.subscriptions() > 0
    }

    pub fn publish(&mut self, event: Event) {
        if self.bus.subscriptions() > 0 {
            self.bus.publish(event);
        }
    }

    /// The events to deliver now: the rights are checked here, the delivery is the caller's.
    pub fn due_events(&mut self) -> Vec<(PluginId, wit::Event)> {
        let mut out = std::mem::take(&mut self.direct);
        let gate = self.gate.clone();
        self.bus.drain(&mut |who, event| {
            let (Subscriber::Plugin(id) | Subscriber::Lua(id)) = who else {
                return;
            };
            let kind = event.kind();
            // Output needs reading rights too (the same rule as `Plugins::may_hear`).
            let right = Right(format!("events.{}", kind.name()));
            if gate.granted(id, right.as_str())
                && (kind != EventKind::Output || gate.granted(id, "pane.read"))
            {
                if let Some(e) = event_to_wit(event) {
                    out.push((id.clone(), e));
                }
            }
        });
        out
    }

    /// The answer of a file dialog for `plugin` (the event `file.chosen`; no right, no
    /// subscription: it answers the plugin's own call and holds no path).
    pub fn file_chosen(&mut self, plugin: &PluginId, data: String) {
        if self.direct.len() < 64 && self.find(&plugin.0).is_some_and(Plugin::running) {
            self.direct.push((
                plugin.clone(),
                wit::Event {
                    kind: patina_plugin_host::limits::FILE_EVENT.to_owned(),
                    pane: None,
                    data,
                },
            ));
        }
    }

    /// The events and timers to deliver now, one batch per plugin that is not busy with an
    /// earlier one; for a plugin that is busy they wait (in order, at most [`MAX_HELD`]). The
    /// plugins of the batch are busy until [`Self::events_done`].
    pub fn events_to_deliver(
        &mut self,
        timers: Vec<(PluginId, wit::Event)>,
    ) -> Vec<(PluginId, wit::Event)> {
        let mut all = std::mem::take(&mut self.held);
        all.extend(timers);
        all.extend(self.due_events());
        let all = coalesce(all);
        let mut out = Vec::new();
        for (id, event) in all {
            if self.events_busy.contains_key(&id) {
                if self.held.iter().filter(|(held, _)| *held == id).count() < MAX_HELD {
                    self.held.push((id, event));
                }
            } else {
                out.push((id, event));
            }
        }
        for (id, _) in &out {
            let run = self.instance_of(id);
            self.events_busy.insert(id.clone(), run);
        }
        out
    }

    /// The language of the interface changed: the plugins that asked hear it (`locale.changed`,
    /// no right needed: it says `en` or `de`, nothing more).
    pub fn language_changed(&mut self, language: &str) {
        let data = serde_json::json!({ "language": language }).to_string();
        let listeners: Vec<String> = self.locale_listeners.iter().cloned().collect();
        for plugin in listeners {
            if !self.find(&plugin).is_some_and(|p| p.running()) {
                continue;
            }
            if self.direct.len() < 64 {
                self.direct.push((
                    PluginId(plugin),
                    wit::Event {
                        kind: patina_plugin_host::limits::LOCALE_EVENT.to_owned(),
                        pane: None,
                        data: data.clone(),
                    },
                ));
            }
        }
    }

    /// The events handed to `plugin` in the run `instance` were answered: the next ones may go.
    /// The answer of an earlier run does not free the later one.
    pub fn events_done(&mut self, plugin: &PluginId, instance: u64) {
        if self.events_busy.get(plugin) == Some(&instance) {
            self.events_busy.remove(plugin);
        }
    }

    /// An event for one plugin: only when it runs and the user allowed it events of this kind.
    pub fn deliver(
        &mut self,
        plugin: &str,
        kind: patina_events::EventKind,
        event: wit::Event,
    ) -> bool {
        let id = PluginId(plugin.to_owned());
        let runs = self.find(plugin).is_some_and(|p| p.running());
        if !runs || !self.gate.granted(&id, &kind.right_name()) {
            return false;
        }
        if self.direct.len() < 64 {
            self.direct.push((id, event));
        }
        true
    }

    /// Timers that are due, as events of the kind `timer`.
    pub fn due_timers(&self, now: std::time::Instant) -> Vec<(PluginId, wit::Event)> {
        let mut out = Vec::new();
        for p in self.list.iter().filter(|p| p.running()) {
            let Some(api) = &p.api else { continue };
            for (id, _) in api.timers_due(now) {
                out.push((
                    PluginId(p.id().to_owned()),
                    wit::Event {
                        kind: "timer".to_owned(),
                        pane: None,
                        data: id,
                    },
                ));
            }
        }
        out
    }

    /// The limit of text a plugin may type: 10 sends a minute.
    pub fn send_limit(&mut self, plugin: &str) -> &mut crate::ratelimit::RateLimit {
        self.sends
            .entry(plugin.to_owned())
            .or_insert_with(|| crate::ratelimit::RateLimit::new(10, Duration::from_secs(60)))
    }

    /// The limit of the sidebar views a plugin opens by itself: 10 a minute.
    pub fn open_limit(&mut self, plugin: &str) -> &mut crate::ratelimit::RateLimit {
        self.opens
            .entry(plugin.to_owned())
            .or_insert_with(|| crate::ratelimit::RateLimit::new(10, Duration::from_secs(60)))
    }

    pub fn runtime_handle(&self) -> Option<Runtime> {
        self.runtime.clone()
    }

    /// The keyring of the plugins.
    pub fn secrets(&self) -> Arc<dyn SecretStore> {
        self.deps.secrets.clone()
    }

    pub fn gate(&self) -> &Arc<AppGate> {
        &self.gate
    }

    /// Records the end of a call: a failure counts, a success resets the count. After
    /// [`MAX_FAILURES`] failures in a row the plugin is stopped.
    pub fn note_result(
        &mut self,
        plugin: &PluginId,
        result: &Result<Reply, CallError>,
        took: Duration,
    ) {
        let Some(p) = self.find_mut(&plugin.0) else {
            return;
        };
        // The answer of a call that was under way when the plugin was stopped (or failed): the
        // plugin is not running, whatever the answer says.
        if p.state != State::Running {
            return;
        }
        if p.used.add(std::time::Instant::now(), took) {
            let reason = format!(
                "stopped: it held the plugin worker for more than {} of the last {} seconds",
                HOG_SHARE.as_secs(),
                HOG_WINDOW.as_secs()
            );
            let id = plugin.0.clone();
            self.fail(&id, reason);
            return;
        }
        match result {
            Ok(_) => p.failures = 0,
            // The plugin answered with an error of its own: that is its business.
            Err(CallError::Plugin(_)) => {}
            // Busy or late: not the plugin's fault. Nor is it when it was unloaded and loaded
            // again meanwhile: the old run's calls find no worker or an ended one.
            Err(
                CallError::Busy
                | CallError::Queued
                | CallError::Timeout
                | CallError::NoPlugin
                | CallError::Stopped,
            ) => {}
            Err(_) => p.failures += 1,
        }
        if p.failures >= MAX_FAILURES {
            let reason = match result {
                Err(e) => {
                    format!("stopped after {MAX_FAILURES} failed calls in a row; the last: {e}")
                }
                Ok(_) => String::new(),
            };
            let id = plugin.0.clone();
            self.fail(&id, reason);
        }
    }
}

/// Kinds of events that say "something changed" and nothing more: of several of one pane that
/// wait for a plugin, only the newest is delivered (in the place of the first).
const COALESCED: [&str; 4] = ["output", "title.changed", "cwd.changed", "focus.changed"];

/// The events with the chatty ones merged: of the same kind, plugin and pane the newest data in
/// the place of the first. The order of all others is kept.
fn coalesce(events: Vec<(PluginId, wit::Event)>) -> Vec<(PluginId, wit::Event)> {
    let mut at: BTreeMap<(String, String, Option<u64>), usize> = BTreeMap::new();
    let mut out: Vec<(PluginId, wit::Event)> = Vec::with_capacity(events.len());
    for (id, event) in events {
        if COALESCED.contains(&event.kind.as_str()) {
            let key = (id.0.clone(), event.kind.clone(), event.pane);
            if let Some(&i) = at.get(&key) {
                out[i].1 = event;
                continue;
            }
            at.insert(key, out.len());
        }
        out.push((id, event));
    }
    out
}

/// A network that refuses everything (a state that never loads anything).
struct NoNet;

impl Fetcher for NoNet {
    fn fetch(
        &self,
        _: &crate::plugin::net::Plan,
        _: &[(&str, &str)],
        _: Duration,
    ) -> Result<crate::plugin::net::Fetched, crate::plugin::net::FetchError> {
        Err(crate::plugin::net::FetchError::Refused)
    }
}

impl Deps {
    /// Tests never reach the keyring or the network.
    #[cfg(test)]
    pub fn production() -> Deps {
        Deps::inert()
    }

    /// Dependencies of a state that never loads anything.
    fn inert() -> Deps {
        Deps {
            engine: Arc::new(RightsApp),
            secrets: Arc::new(NoSecrets),
            net: Arc::new(NoNet),
        }
    }
}

/// No keyring.
struct NoSecrets;

impl SecretStore for NoSecrets {
    fn get(
        &self,
        _: &str,
        _: &str,
    ) -> Result<Option<crate::plugin::secret::Token>, crate::plugin::secret::SecretError> {
        Err(crate::plugin::secret::SecretError::Unavailable)
    }
    fn state(
        &self,
        _: &str,
        _: &str,
    ) -> Result<crate::plugin::secret::TokenState, crate::plugin::secret::SecretError> {
        Err(crate::plugin::secret::SecretError::Unavailable)
    }
    fn set(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &crate::plugin::secret::Token,
    ) -> Result<(), crate::plugin::secret::SecretError> {
        Err(crate::plugin::secret::SecretError::Unavailable)
    }
    fn delete(&self, _: &str) -> Result<(), crate::plugin::secret::SecretError> {
        Err(crate::plugin::secret::SecretError::Unavailable)
    }
}

/// A load, ready to run on a thread.
pub struct LoadJob {
    /// The run this load is for, and the number the plugin has now: when they differ the plugin
    /// was stopped meanwhile and the load does not start (see `Plugin::live`).
    instance: u64,
    live: Arc<std::sync::atomic::AtomicU64>,
    runtime: Runtime,
    id: PluginId,
    package: Package,
    allowed: Allowed,
    api: Arc<api::PluginApi>,
    gate: Arc<AppGate>,
    l10n: Vec<(String, String)>,
}

impl LoadJob {
    /// The run of the plugin this load is for.
    pub fn instance(&self) -> u64 {
        self.instance
    }

    /// Loads the plugin and runs its `init`; the texts of the plugin on success.
    pub fn run(self) -> Result<Vec<(String, String)>, String> {
        if self.live.load(std::sync::atomic::Ordering::SeqCst) != self.instance {
            return Err("stopped before it loaded".to_owned());
        }
        let manifest = &self.package.manifest;
        let api: Arc<dyn patina_plugin_host::api::HostApi> = self.api.clone();
        let gate: Arc<dyn patina_plugin_host::RightGate> = self.gate.clone();
        match &manifest.entry {
            Entry::Component(file) => {
                let bytes = self
                    .package
                    .files
                    .get(file)
                    .ok_or_else(|| format!("{file} is missing"))?
                    .clone();
                self.runtime
                    .load_wasm(
                        &self.id,
                        WasmPlugin {
                            bytes,
                            allowed: self.allowed,
                            api,
                            gate,
                            budget: budget(),
                        },
                        LOAD_WAIT,
                    )
                    .map_err(|e| e.to_string())?;
            }
            Entry::Script(main) => {
                let mut files = BTreeMap::new();
                for name in std::iter::once(main).chain(manifest.modules.iter()) {
                    let bytes = self
                        .package
                        .files
                        .get(name)
                        .ok_or_else(|| format!("{name} is missing"))?;
                    files.insert(
                        name.clone(),
                        String::from_utf8(bytes.clone())
                            .map_err(|_| format!("{name} is not text"))?,
                    );
                }
                self.runtime
                    .load_lua(
                        &self.id,
                        LuaPlugin {
                            files,
                            allowed: self.allowed,
                            api,
                            gate,
                            budget: budget(),
                        },
                        LOAD_WAIT,
                    )
                    .map_err(|e| e.to_string())?;
            }
        }
        match self.runtime.call(&self.id, Call::Init, CALL_WAIT) {
            Ok(_) => Ok(self.l10n),
            Err(e) => {
                self.runtime.unload(&self.id);
                Err(format!("init failed: {e}"))
            }
        }
    }
}

/// The WIT event of a bus event; `None` for what a plugin never gets (terminal text is not in
/// any event).
pub fn event_to_wit(event: &Event) -> Option<wit::Event> {
    use serde_json::json;
    let kind = event.kind().name().to_owned();
    let pane = event.pane().map(|p| p.0);
    let data = match event {
        Event::PaneOpened { kind, .. } => json!({ "kind": kind.as_str() }),
        Event::PaneClosed { .. } | Event::TitleChanged { .. } => json!({}),
        Event::FocusChanged { .. } => json!({}),
        Event::HostConnected { host, .. } | Event::HostDisconnected { host, .. } => {
            json!({ "host": host.as_str() })
        }
        Event::BlockFinished {
            block,
            exit,
            millis,
            ..
        } => json!({ "block": block, "exit": exit, "millis": millis }),
        Event::CwdChanged { cwd, .. } => json!({ "cwd": cwd }),
        Event::PromptMark { mark, .. } => json!({
            "mark": match mark {
                patina_events::PromptMark::PromptStart => "prompt-start",
                patina_events::PromptMark::InputStart => "input-start",
                patina_events::PromptMark::OutputStart => "output-start",
            }
        }),
        Event::Output { bytes, .. } => json!({ "bytes": bytes }),
        Event::SettingChanged { key } => json!({ "key": key }),
        Event::ModuleToggled { module, on } => json!({ "module": module.as_str(), "on": on }),
        Event::Custom { name, data } => {
            // The data of a custom event is the publisher's text; it goes along as a string.
            json!({ "name": name, "data": data })
        }
    };
    Some(wit::Event {
        kind,
        pane,
        data: data.to_string(),
    })
}

/// The event as a plugin gets it while the presentation mode is on: the names in it (the host,
/// the folder, the text of a custom event) are masked like everything else on the screen.
pub fn mask_event(mut event: wit::Event, masker: &crate::present::Masker) -> wit::Event {
    if let Ok(serde_json::Value::Object(mut map)) = serde_json::from_str(&event.data) {
        for key in ["host", "cwd", "data"] {
            if let Some(serde_json::Value::String(text)) = map.get_mut(key) {
                *text = masker.text(text);
            }
        }
        event.data = serde_json::Value::Object(map).to_string();
    } else {
        // Not what Patina makes: nothing to keep, nothing to leak.
        event.data = masker.text(&event.data);
    }
    event
}

/// `PATINA_NO_PLUGINS=1` asks for the safe mode.
pub(crate) fn env_safe_mode(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim() == "1")
}

/// What a pane looked like at the last look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenPane {
    pub title: String,
    pub cwd: Option<String>,
    /// The host of a pane that runs, if it has one.
    pub host: Option<String>,
    /// The plugin and the local kind of a pane of a plugin.
    pub owner: Option<(String, String)>,
}

/// The panes of all windows at the last look, and the focused one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub panes: BTreeMap<u64, SeenPane>,
    pub focus: Option<u64>,
}
