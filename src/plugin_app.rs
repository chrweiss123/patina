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

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::Task;

use crate::broadcast::Origin;
use crate::i18n::{fill, tr};
use crate::plugin::actlog::{self, Entry, Outcome};
use crate::plugin::api::{self, Action, Call, Context, Output, OutputError, SendTo};
use crate::plugin::install::{self, Installed, Review};
use crate::plugin::limits::{Failures, RateLimit};
use crate::plugin::{self, CallError, Caller, Right, Sender};
use crate::plugin_rt::Runtime;
use crate::session::PaneId;
use crate::settings_plugins::{self, Request, RowState, Snapshot};
use crate::{guard, hosts, palette_entries, session_state, settings_ui, snippets, ticker, updater};
use crate::{App, Message};

/// How long loading one module may take (compiling a large module in a debug build is slow).
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a command, a snippets or a status call may take.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// How often hints expire and status calls are due.
const TICK: Duration = Duration::from_secs(1);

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
}

impl Kind {
    fn right(self) -> Right {
        match self {
            Kind::Command => Right::Palette,
            Kind::Snippets => Right::Snippets,
            Kind::Status => Right::Status,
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
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// The installed plugins were read and the enabled ones loaded (at start, or after the
    /// switch "Plugins" was turned on).
    Loaded(u64, Arc<Startup>),
    /// The answer of plugin `plugin` to a call; `pane`: the pane that was active when a command
    /// was started.
    Reply {
        plugin: String,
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
}

/// What loading found, made on a background thread.
#[derive(Debug, Default)]
pub(crate) struct Startup {
    runtime: Option<Runtime>,
    /// Each installed plugin, and whether it was loaded (`None`: not loaded, it is disabled or
    /// all plugins are off).
    plugins: Vec<(Installed, Option<Result<(), String>>)>,
    problems: Vec<String>,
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
    failures: Failures,
    sends: RateLimit,
    status: RateLimit,
    /// A command is running (one at a time per plugin).
    busy: bool,
    /// A status call is out.
    status_busy: bool,
    /// When the next status call is due (plugins with a status interval).
    next_status: Option<Instant>,
    /// The snippets the plugin offers (its answer to the snippets call).
    pub(crate) snippets: Vec<snippets::Snippet>,
}

impl Plugin {
    fn new(installed: Installed, state: State) -> Self {
        Self {
            installed,
            state,
            failures: Failures::default(),
            sends: RateLimit::sends(),
            status: RateLimit::status(),
            busy: false,
            status_busy: false,
            next_status: None,
            snippets: Vec::new(),
        }
    }

    pub(crate) fn name(&self) -> &str {
        self.installed.name()
    }

    /// The title in the user's language.
    pub(crate) fn title(&self) -> &str {
        self.installed.manifest.title_in(crate::i18n::language())
    }

    /// Running, and the user granted `right`.
    pub(crate) fn may(&self, right: Right) -> bool {
        self.state == State::Running && self.installed.has(right)
    }

    fn sender(&self) -> Sender {
        Sender {
            name: self.name().to_owned(),
            title: self.title().to_owned(),
        }
    }
}

/// Why no plugin runs at all (the safe mode, or the switch "Plugins" is off).
pub(crate) use crate::settings_plugins::Off;

/// A plugin of an export file in the install review (see `transfer_app`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FromImport {
    /// The rights the other device granted: of these, only the ones on by default are on in the
    /// review, so every right is confirmed again.
    pub(crate) granted: BTreeSet<Right>,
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
    /// Where the plugins are installed (`None`: no home, or tests).
    pub(crate) data_dir: Option<PathBuf>,
    /// Counts the loads; the answer of an older one is dropped.
    generation: u64,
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
}

impl Plugins {
    /// No plugin, nothing started (tests, and until `App::start_plugins`).
    pub(crate) fn none() -> Self {
        Self::default()
    }

    fn find(&self, name: &str) -> Option<&Plugin> {
        self.list.iter().find(|plugin| plugin.name() == name)
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut Plugin> {
        self.list.iter_mut().find(|plugin| plugin.name() == name)
    }

    /// Whether the runtime thread runs.
    #[cfg(test)]
    pub(crate) fn running(&self) -> bool {
        self.runtime.is_some() || self.caller.is_some()
    }

    fn record(&self, plugin: &str, right: Right, pane: Option<PaneId>, outcome: Outcome) {
        self.record_count(plugin, right, pane, outcome, None);
    }

    fn record_count(
        &self,
        plugin: &str,
        right: Right,
        pane: Option<PaneId>,
        outcome: Outcome,
        count: Option<usize>,
    ) {
        let Some(log) = &self.log else {
            return;
        };
        actlog::record(
            log,
            Entry {
                time: crate::clock::now_secs(),
                plugin: plugin.to_owned(),
                right,
                pane,
                outcome,
                count: count.map(|n| u32::try_from(n).unwrap_or(u32::MAX)),
            },
        );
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
}

/// `PATINA_NO_PLUGINS=1` asks for the safe mode.
pub(crate) fn env_safe_mode(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim() == "1")
}

/// Reads the installed plugins and, with `load`, loads the enabled ones; the runtime starts only
/// for them.
fn startup(data_dir: &Path, load: bool) -> Startup {
    let (installed, mut problems) = install::list(data_dir);
    let mut startup = Startup::default();
    if load && installed.iter().any(|plugin| plugin.grants.enabled) {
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
        let loaded = match (&startup.runtime, load && plugin.grants.enabled) {
            (Some(runtime), true) => Some(
                install::load_wasm(&plugin, &keys)
                    .and_then(|wasm| runtime.load(plugin.name(), wasm, LOAD_TIMEOUT)),
            ),
            (None, true) => Some(Err(tr("The plugin runtime is not running.").to_owned())),
            (_, false) => None,
        };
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
        if safe_mode {
            log::info!("plugins: safe mode, no plugin is loaded");
            self.plugins.off = Some(Off::SafeMode);
        } else if !self.settings.plugins.enabled {
            self.plugins.off = Some(Off::Setting);
        }
        self.reload_plugins()
    }

    /// Stops every plugin, then reads the plugins folder again and loads the enabled plugins on
    /// a background thread (only lists them while plugins are off).
    pub(crate) fn reload_plugins(&mut self) -> Task<Message> {
        self.stop_plugins();
        self.plugins.generation += 1;
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        let load = self.plugins.off.is_none();
        let generation = self.plugins.generation;
        Task::perform(
            updater::blocking(move || startup(&dir, load)),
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
            _ => Task::none(),
        }
    }

    /// Unloads every plugin and ends the runtime thread (its last handle goes); the list stays
    /// for the settings, every plugin in it disabled.
    pub(crate) fn stop_plugins(&mut self) {
        self.plugins.runtime = None;
        self.plugins.caller = None;
        for plugin in &mut self.plugins.list {
            let installed = plugin.installed.clone();
            *plugin = Plugin::new(installed, State::Disabled);
        }
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            win.plugin_hint = None;
        }
    }

    pub(crate) fn plugin_message(&mut self, message: Msg) -> Task<Message> {
        let task = self.plugin_message_inner(message);
        self.plugin_page_refresh();
        task
    }

    fn plugin_message_inner(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Loaded(generation, startup) => {
                // An older load (the plugins were reloaded meanwhile) is dropped.
                if generation == self.plugins.generation {
                    return self.plugins_loaded(&startup);
                }
                Task::none()
            }
            Msg::Reply {
                plugin,
                kind,
                pane,
                result,
            } => self.plugin_reply(&plugin, kind, pane, result),
            Msg::Tick => self.plugin_tick(Instant::now()),
            Msg::Reviewed(generation, result) => {
                // A review replaced while it was read: the newer one decides what is shown.
                if generation != self.plugins.review_generation {
                    return Task::none();
                }
                self.plugins.inspecting = false;
                match &*result {
                    Ok(review) => {
                        self.plugins.review = Some(review.clone());
                        self.plugins.review_error = None;
                        if let Some(dialog) = &mut self.settings_dialog {
                            dialog.plugins.review_opened();
                        }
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
                match &*result {
                    Ok(name) => log::info!("plugins: {name} was installed or removed"),
                    Err(error) => {
                        log::warn!("plugins: install or removal failed: {error}");
                        self.plugins.review_error = Some(error.clone());
                    }
                }
                let next = self.transfer_review_ended((*result).as_ref().err().map(String::as_str));
                Task::batch([self.reload_plugins(), next])
            }
            Msg::Dropped(path) => self.plugin_dropped(path),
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
                if plugin.may(Right::Status) && installed.manifest.status_interval > 0 {
                    plugin.next_status = Some(now);
                }
                plugin
            })
            .collect();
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
        // The snippets are asked for once now.
        let names: Vec<String> = self
            .plugins
            .list
            .iter()
            .filter(|plugin| plugin.may(Right::Snippets))
            .map(|plugin| plugin.name().to_owned())
            .collect();
        Task::batch(
            names
                .into_iter()
                .map(|name| self.call_plugin(&name, Call::Snippets, None)),
        )
    }

    /// Calls plugin `name` in the background; the answer comes back as `Msg::Reply`.
    fn call_plugin(&self, name: &str, call: Call, pane: Option<PaneId>) -> Task<Message> {
        let Some(caller) = self.plugins.caller.clone() else {
            return Task::none();
        };
        let kind = match &call {
            Call::Command { .. } => Kind::Command,
            Call::Snippets => Kind::Snippets,
            // Hosts are asked for by the host source, never here.
            Call::Status | Call::Hosts => Kind::Status,
        };
        let request = api::request_json(&call, crate::i18n::language());
        let plugin = name.to_owned();
        let target = name.to_owned();
        Task::perform(
            updater::blocking(move || caller.call(&target, request, CALL_TIMEOUT)),
            move |result| {
                Message::Plugin(Msg::Reply {
                    plugin: plugin.clone(),
                    kind,
                    pane,
                    result: result.unwrap_or(Err(CallError::Crashed)),
                })
            },
        )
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
                Box::new(plugin::source::PluginSource::new(
                    plugin.name(),
                    plugin.title(),
                    caller.clone(),
                    self.plugins.log.clone(),
                )) as Box<dyn hosts::HostSource>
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
                        powerful: plugin.installed.powerful(),
                    })
            })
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
        let context = reads.then(|| Context {
            screen: pane.session.screen_text(api::MAX_SCREEN),
            selection: pane.session.copy_text(false),
            live: pane.live,
            host: pane.host.clone(),
        });
        if reads {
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
        match kind {
            Kind::Command => plugin.busy = false,
            Kind::Status => plugin.status_busy = false,
            Kind::Snippets => {}
        }
        // Suspended or switched off meanwhile: the answer is dropped.
        if plugin.state != State::Running {
            return Task::none();
        }
        let title = plugin.title().to_owned();
        let answer = match result {
            Ok(bytes) => api::parse_output(&kind.call(), &bytes, name, &title),
            Err(error) => {
                let failure = error.is_plugin_failure();
                return self.plugin_failed(name, kind, pane, &error.message(), failure);
            }
        };
        match answer {
            Ok(output) => {
                if let Some(plugin) = self.plugins.find_mut(name) {
                    plugin.failures.record(false);
                }
                self.plugin_output(name, kind, pane, output);
                Task::none()
            }
            Err(error) => {
                let failure = matches!(error, OutputError::Invalid(_));
                self.plugin_failed(name, kind, pane, &error.message(), failure)
            }
        }
    }

    /// A call failed. A command tells the user why; repeated failures of the plugin itself (a
    /// trap, no fuel left, invalid answers) suspend it.
    fn plugin_failed(
        &mut self,
        name: &str,
        kind: Kind,
        pane: Option<PaneId>,
        error: &str,
        failure: bool,
    ) -> Task<Message> {
        self.plugins
            .record(name, kind.right(), pane, Outcome::Failed);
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
            plugin.snippets.clear();
            if let Some(runtime) = &self.plugins.runtime {
                runtime.unload(name);
            }
            self.plugins
                .record(name, kind.right(), None, Outcome::Suspended);
            log::warn!("plugins: {name} was suspended after repeated errors");
            self.add_notice(fill(
                tr("Plugin “{plugin}” was stopped after repeated errors: {error}"),
                &[("plugin", &title), ("error", error)],
            ));
        } else if kind == Kind::Command {
            self.show_toast(fill(
                tr("Plugin “{plugin}”: {error}"),
                &[("plugin", &title), ("error", error)],
            ));
        }
        Task::none()
    }

    fn plugin_output(&mut self, name: &str, kind: Kind, pane: Option<PaneId>, output: Output) {
        match output {
            Output::Snippets { snippets, dropped } => {
                let Some(plugin) = self
                    .plugins
                    .find_mut(name)
                    .filter(|plugin| plugin.may(Right::Snippets))
                else {
                    self.plugins
                        .record(name, Right::Snippets, None, Outcome::Refused);
                    return;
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
            // Hosts are only asked for by the host source.
            Output::Hosts { .. } => {}
            Output::Actions(actions) => {
                if kind == Kind::Command {
                    self.plugins.record(name, Right::Palette, pane, Outcome::Ok);
                }
                for action in actions {
                    match action {
                        Action::Status { text, secs } => self.plugin_status(name, text, secs),
                        Action::Send { to, text, enter } => {
                            self.plugin_send(name, pane, to, &text, enter);
                        }
                    }
                }
            }
        }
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
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            win.plugin_hint = Some(hint.clone());
        }
        self.plugins.record(name, Right::Status, None, Outcome::Ok);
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
            .any(|id| self.any_pane(*id).is_some_and(|pane| pane.live));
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

    /// The pane a send action goes to: `pane` itself, or the next pane of its tab in layout
    /// order (wrapping).
    fn plugin_target(&self, pane: PaneId, to: SendTo) -> Option<PaneId> {
        let (index, _) = self.locate(pane)?;
        match to {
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
        }
    }

    /// The live host confirmation of a plugin's text was answered.
    pub(crate) fn plugin_answered(&mut self, pending: &guard::PendingRun, sent: bool) {
        let Some(sender) = &pending.warning.plugin else {
            return;
        };
        let pane = match pending.origin {
            Origin::Plugin(id, _) => Some(id),
            _ => None,
        };
        let outcome = if sent {
            Outcome::Sent
        } else {
            Outcome::Declined
        };
        self.plugins
            .record(&sender.name, Right::PaneSend, pane, outcome);
        self.plugin_page_refresh();
    }

    /// Hints expire; status calls that are due go out.
    fn plugin_tick(&mut self, now: Instant) -> Task<Message> {
        for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
            if win
                .plugin_hint
                .as_ref()
                .is_some_and(|hint| hint.until <= now)
            {
                win.plugin_hint = None;
            }
        }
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
            due.push(plugin.name().to_owned());
        }
        Task::batch(
            due.into_iter()
                .map(|name| self.call_plugin(&name, Call::Status, None)),
        )
    }

    /// The tick, while a hint is shown or a status call can become due.
    pub(crate) fn plugin_subscription(&self) -> iced::Subscription<Message> {
        let hint = self.windows().any(|win| win.plugin_hint.is_some());
        let status = self
            .plugins
            .list
            .iter()
            .any(|plugin| plugin.next_status.is_some() && plugin.may(Right::Status));
        if hint || status {
            iced::Subscription::run(plugin_ticks)
        } else {
            iced::Subscription::none()
        }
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
                acknowledged,
            } => self.plugin_install(rights, acknowledged),
            Request::CancelReview => {
                self.plugin_cancel_review();
                self.transfer_review_ended(None)
            }
            Request::SetEnabled(name, on) => self.plugin_set_enabled(&name, on),
            Request::SetRight(name, right, on) => self.plugin_set_right(&name, right, on),
            Request::Remove(name) => self.plugin_remove(&name),
            Request::ClearLog => {
                self.plugin_log_clear();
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
            dialog.plugins.set_path(&file);
        }
        Task::batch([shown, self.plugin_inspect(file)])
    }

    /// What the Plugins page shows, if the settings dialog is open on it.
    pub(crate) fn plugin_page_refresh(&mut self) {
        if !self
            .settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.category == settings_ui::Category::Plugins)
        {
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
                    title: plugin::shown(plugin.title(), plugin::manifest::MAX_TITLE),
                    version: manifest.version.clone(),
                    author: plugin::shown(&manifest.author, plugin::manifest::MAX_AUTHOR),
                    description: plugin::shown(
                        manifest.description_in(lang),
                        plugin::manifest::MAX_DESCRIPTION,
                    ),
                    key: plugin.installed.key.clone(),
                    folder: settings_plugins::shown_path(&plugin.installed.dir, home.as_deref()),
                    enabled: plugin.installed.grants.enabled,
                    state: match &plugin.state {
                        State::Disabled => RowState::Off,
                        State::Running => RowState::Running,
                        State::Failed(error) => RowState::Failed(plugin::shown(error, 200)),
                        State::Suspended => RowState::Suspended,
                    },
                    requested: manifest.rights.clone(),
                    granted: plugin.installed.grants.rights.clone(),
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
            });
        let review = self.plugins.review.as_ref().map(|review| {
            let manifest = &review.manifest;
            settings_plugins::ReviewInfo {
                name: manifest.name.clone(),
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
            }
        });
        let mut log = self.plugin_log();
        log.truncate(settings_plugins::LOG_SHOWN);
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
        }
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
        self.plugins.review_generation += 1;
        let generation = self.plugins.review_generation;
        Task::perform(
            updater::blocking(move || {
                let review = read(&dir)?;
                let runtime = Runtime::start().map_err(|error| error.to_string())?;
                runtime.validate(review.archive.wasm.clone(), LOAD_TIMEOUT)?;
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

    /// The rights of the reviewed plugin that are on before the user changes anything. Of an
    /// imported plugin, only those the other device granted too.
    pub(crate) fn plugin_review_defaults(&self) -> BTreeSet<Right> {
        let defaults = self
            .plugins
            .review
            .as_ref()
            .map(Review::default_grants)
            .unwrap_or_default();
        match &self.plugins.imported {
            Some(from) => defaults.intersection(&from.granted).copied().collect(),
            None => defaults,
        }
    }

    /// Installs the reviewed plugin with the rights `granted`, then loads the plugins again. An
    /// unsigned plugin or a changed key needs `acknowledged` (the user ticked "I trust this
    /// plugin" in the review); without it nothing is installed.
    pub(crate) fn plugin_install(
        &mut self,
        granted: BTreeSet<Right>,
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
                install::commit(&review, &granted, &dir, crate::clock::now_secs())
                    .map(|installed| installed.name().to_owned())
            }),
            |result| {
                Message::Plugin(Msg::Changed(Arc::new(
                    result.and_then(std::convert::identity),
                )))
            },
        )
    }

    /// Drops the install review.
    pub(crate) fn plugin_cancel_review(&mut self) {
        self.plugins.review = None;
        self.plugins.review_error = None;
    }

    /// Removes the installed plugin `name`, then loads the plugins again.
    pub(crate) fn plugin_remove(&mut self, name: &str) -> Task<Message> {
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        if let Some(runtime) = &self.plugins.runtime {
            runtime.unload(name);
        }
        let name = name.to_owned();
        Task::perform(
            updater::blocking(move || {
                install::remove(&dir, &name)
                    .map(|()| name)
                    .map_err(|error| error.to_string())
            }),
            |result| {
                Message::Plugin(Msg::Changed(Arc::new(
                    result.and_then(std::convert::identity),
                )))
            },
        )
    }

    /// Switches plugin `name` on or off (saved in its folder); the plugins are loaded again.
    pub(crate) fn plugin_set_enabled(&mut self, name: &str, enabled: bool) -> Task<Message> {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        plugin.installed.grants.enabled = enabled;
        if let Err(error) = install::save_grants(&plugin.installed) {
            self.add_notice(fill(
                tr("Plugin “{plugin}”: {error}"),
                &[("plugin", name), ("error", &error.to_string())],
            ));
            return Task::none();
        }
        self.reload_plugins()
    }

    /// Grants or revokes `right` of plugin `name` (saved in its folder). A revoked right stops at
    /// once; network, files and programs are never granted.
    pub(crate) fn plugin_set_right(&mut self, name: &str, right: Right, on: bool) -> Task<Message> {
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        if on && !(right.available() && plugin.installed.manifest.requests(right)) {
            return Task::none();
        }
        let mut wanted = plugin.installed.grants.rights.clone();
        if on {
            wanted.insert(right);
        } else {
            wanted.remove(&right);
        }
        plugin.installed.grants.rights = install::effective(&wanted, &plugin.installed.manifest);
        if let Err(error) = install::save_grants(&plugin.installed) {
            self.add_notice(fill(
                tr("Plugin “{plugin}”: {error}"),
                &[("plugin", name), ("error", &error.to_string())],
            ));
        }
        let Some(plugin) = self.plugins.find_mut(name) else {
            return Task::none();
        };
        match right {
            Right::Snippets if !on => plugin.snippets.clear(),
            Right::Status if !on => {
                plugin.next_status = None;
                for win in std::iter::once(&mut self.w).chain(self.parked.iter_mut()) {
                    win.plugin_hint = None;
                }
            }
            Right::Status if plugin.installed.manifest.status_interval > 0 => {
                plugin.next_status = Some(Instant::now());
            }
            Right::Snippets if plugin.may(Right::Snippets) => {
                return self.call_plugin(name, Call::Snippets, None);
            }
            _ => {}
        }
        Task::none()
    }

    /// The action log, newest first.
    pub(crate) fn plugin_log(&self) -> Vec<Entry> {
        self.plugins.log.as_ref().map_or_else(Vec::new, |log| {
            log.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entries()
                .rev()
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
/// touching the installed plugins. Prints a report; the exit code is 0 when all is well.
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

/// The report of `check_plugin`: whether the plugin passed, and the lines to print.
fn check_report(bytes: &[u8], runtime: &Runtime) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    if bytes.len() as u64 > plugin::archive::MAX_ARCHIVE {
        lines.push(format!(
            "error: {}",
            plugin::archive::ArchiveError::TooLarge.message()
        ));
        return (false, lines);
    }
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
    let mut ok = true;
    for right in &manifest.rights {
        if !right.available() {
            lines.push(format!(
                "warning: the right {} is refused by this version of Patina",
                right.id()
            ));
        }
    }
    if plugin::powerful(&manifest.rights) {
        lines.push("note: reads the screen and sends text (a powerful plugin)".to_owned());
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
    if let Err(error) = runtime.load(&manifest.name, archive.wasm.clone(), LOAD_TIMEOUT) {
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
    for (label, call) in calls {
        let request = api::request_json(&call, crate::i18n::language());
        let answer = match runtime.call(&manifest.name, request, CALL_TIMEOUT) {
            Ok(answer) => answer,
            Err(error) => {
                lines.push(format!("error: {label}: {}", error.message()));
                ok = false;
                continue;
            }
        };
        match api::parse_output(&call, &answer, &manifest.name, &manifest.title) {
            Ok(Output::Hosts { hosts, dropped }) => lines.push(format!(
                "{label}: {} host(s), {dropped} left out",
                hosts.len()
            )),
            Ok(Output::Snippets { snippets, dropped }) => lines.push(format!(
                "{label}: {} snippet(s), {dropped} left out",
                snippets.len()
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use iced::widget::pane_grid::Axis;

    use super::{check_report, env_safe_mode, first_line, Kind, Msg, Off, Plugins, State};
    use crate::plugin::actlog::Outcome;
    use crate::plugin::{fixtures, CallError, Caller, Right};
    use crate::plugin_rt::Runtime;
    use crate::session::PaneId;
    use crate::{guard, palette_entries, App, Message};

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
        let shell = crate::test_env::shell();
        let mut app = App::with_shell(Some(shell)).0;
        app.plugins = Plugins::with(
            vec![fixtures::installed("demo", rights, &["go"])],
            Arc::new(Fake::default()),
        );
        app
    }

    fn reply(app: &mut App, kind: Kind, pane: Option<PaneId>, answer: &str) {
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "demo".to_owned(),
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

    /// The outcomes of the log for `right`, oldest first.
    fn outcomes(app: &App, right: Right) -> Vec<Outcome> {
        let mut list: Vec<Outcome> = app
            .plugin_log()
            .into_iter()
            .filter(|entry| entry.right == right)
            .map(|entry| entry.outcome)
            .collect();
        list.reverse();
        list
    }

    #[test]
    fn without_plugins_no_runtime_starts() {
        let shell = crate::test_env::shell();
        let mut app = App::with_shell(Some(shell)).0;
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
        assert_eq!(outcomes(&app, Right::PaneSend), [Outcome::Sent]);
        assert_eq!(outcomes(&app, Right::Palette), [Outcome::Ok]);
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
            outcomes(&app, Right::PaneSend),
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
            outcomes(&app, Right::PaneSend),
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
        assert_eq!(outcomes(&app, Right::PaneSend), [Outcome::Refused]);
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
            outcomes(&app, Right::PaneSend),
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
            outcomes(&app, Right::PaneSend).last(),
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
            outcomes(&app, Right::Status),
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

    #[test]
    fn repeated_failures_suspend_the_plugin() {
        let mut app = app_with(&["palette"]);
        for _ in 0..2 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::OutOfFuel),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        // A busy queue is not the plugin's fault.
        let _ = app.update(Message::Plugin(Msg::Reply {
            plugin: "demo".to_owned(),
            kind: Kind::Command,
            pane: None,
            result: Err(CallError::Busy),
        }));
        assert_eq!(app.plugins.list[0].state, State::Running);
        // Nor is a call that waited behind other plugins' calls and never ran.
        for _ in 0..3 {
            let _ = app.update(Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
                kind: Kind::Command,
                pane: None,
                result: Err(CallError::Queued),
            }));
        }
        assert_eq!(app.plugins.list[0].state, State::Running);
        reply(&mut app, Kind::Command, None, "not json");
        assert_eq!(app.plugins.list[0].state, State::Suspended);
        assert!(app.notices.iter().any(|notice| notice.contains("demo")));
        assert!(outcomes(&app, Right::Palette).contains(&Outcome::Suspended));
        assert!(app.plugin_palette_commands().is_empty());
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
        assert!(snapshot.plugin_commands[0].powerful);
        let entries = palette_entries::build(&snapshot);
        drop(snapshot);
        let command = entries
            .iter()
            .find(|entry| entry.id == "plugin:demo:go")
            .expect("the command is offered");
        assert!(command.hint.as_deref().unwrap().contains("demo"));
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
        // Network, files and programs are never granted.
        let _ = app.plugin_set_right("demo", Right::Network, true);
        assert!(!app.plugins.list[0].installed.has(Right::Network));
    }

    #[test]
    fn a_command_runs_once_at_a_time_and_reads_the_screen_only_with_the_right() {
        let mut app = app_with(&["palette"]);
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.plugins.list[0].busy);
        assert!(outcomes(&app, Right::ScreenRead).is_empty());
        let _ = app.run_plugin_command("demo", "go");
        assert!(app.w.toast.is_some(), "still busy");
        reply(&mut app, Kind::Command, None, r#"{"actions":[]}"#);
        assert!(!app.plugins.list[0].busy);
        // Unknown commands are refused.
        let _ = app.run_plugin_command("demo", "nope");
        assert!(!app.plugins.list[0].busy);
        let mut app = app_with(&["palette", "screen.read"]);
        let _ = app.run_plugin_command("demo", "go");
        assert_eq!(outcomes(&app, Right::ScreenRead), [Outcome::Ok]);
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
        let answer = |pane: PaneId, json: &str| {
            Message::Plugin(Msg::Reply {
                plugin: "demo".to_owned(),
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
        assert_eq!(outcomes(&app, Right::PaneSend), [Outcome::Sent]);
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
        assert!(!data.available, "tests have no data folder");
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
        assert_eq!(app.plugin_review_defaults(), [Right::Palette].into());
        let snapshot = app.plugin_snapshot();
        let shown = snapshot.review.expect("the page shows the review");
        assert_eq!(shown.source, "/x/other.patina-plugin");
        assert!(!shown.defaults.contains(&Right::PaneSend), "sensitive: off");
        let _ = app.plugin_install([Right::Palette].into(), false);
        assert!(app.plugins.review.is_some(), "not without the tick");
        let _ = app.plugin_install([Right::Palette].into(), true);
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
                r#"{"hosts":[{"name":"web-1.example.org"}]}"#,
                false,
            ),
            (
                include_str!("../examples/plugins/send-selection/manifest.toml"),
                r#"{"actions":[{"status":{"text":"Nothing selected","secs":5}}]}"#,
                true,
            ),
        ] {
            let parsed = crate::plugin::manifest::parse(manifest).expect("a valid manifest");
            assert_eq!(crate::plugin::powerful(&parsed.rights), powerful);
            assert!(parsed.rights.iter().all(|right| right.available()));
            let file = fixtures::unsigned(manifest, &fixtures::answer_wasm(answer));
            let (ok, lines) = check_report(&file, &runtime);
            assert!(ok, "{lines:?}");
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
}
