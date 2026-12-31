// SPDX-License-Identifier: GPL-3.0-or-later
//! The glue between the plugins and the app: messages, the tick, commands, requests of plugins.

use std::time::{Duration, Instant};

use iced::{Subscription, Task};
use patina_events::Event as BusEvent;
use patina_ids::{PaneId, PluginId};
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::{Call, CallError, Reply};

use super::api::{error, PaneAnswer, PaneOp, Request};
use super::{Answer, Deps, Msg, Plugins, State, TreeKey, Why, CALL_WAIT, ITEM_SIZE, TICK};
use crate::i18n::{fill, tr};
use crate::plugin::install::Installed;
use crate::{App, Message};

/// The size a sidebar view is asked to draw for (the width is the user's, the height is the
/// window's; the plugin only needs a rough idea).
pub const VIEW_SIZE: wit::ViewSize = wit::ViewSize {
    width: 340,
    height: 600,
};

fn plugin_ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(TICK, || Message::Plugin(Msg::Tick))
}

/// The calls of a batch, one after the other; the answers in the same order, each marked with
/// the run of the plugin (`instance`) the calls were made for.
pub(crate) fn run_calls(
    runtime: patina_plugin_host::Runtime,
    calls: Vec<(PluginId, Call, Why)>,
    instance: u64,
) -> Vec<Answer> {
    calls
        .into_iter()
        .map(|(plugin, call, why)| {
            let (result, took) = runtime.call_timed(&plugin, call, CALL_WAIT);
            Answer {
                plugin,
                instance,
                why,
                result,
                took,
            }
        })
        .collect()
}

impl App {
    /// Reads the installed plugins in the background and starts the enabled ones.
    pub(crate) fn start_plugins(&mut self, no_plugins: bool) -> Task<Message> {
        let data_dir = crate::plugin::data_dir();
        self.plugins = Plugins::new(data_dir.clone(), no_plugins, Deps::production());
        self.plugins.off = !self.settings.plugins.enabled;
        match (no_plugins, data_dir) {
            (false, Some(dir)) => self.plugin_listing(dir),
            _ => Task::none(),
        }
    }

    /// Reads the folder of the plugins (again).
    pub(crate) fn plugin_listing(&mut self, dir: std::path::PathBuf) -> Task<Message> {
        self.plugins.listing = true;
        Task::perform(
            crate::updater::blocking(move || crate::plugin::install::list(&dir)),
            |result| {
                let (installed, problems) = result.unwrap_or_default();
                Message::Plugin(Msg::Listed(installed, problems))
            },
        )
    }

    /// Starts the plugins that are switched on and not running.
    pub(crate) fn plugin_start_enabled(&mut self) -> Task<Message> {
        let ids: Vec<String> = self
            .plugins
            .list
            .iter()
            .filter(|p| p.state == State::Off && p.installed.enabled())
            .map(|p| p.id().to_owned())
            .collect();
        Task::batch(ids.into_iter().map(|id| self.plugin_load(&id)))
    }

    /// Loads one plugin in the background.
    pub(crate) fn plugin_load(&mut self, id: &str) -> Task<Message> {
        let Some(job) = self.plugins.prepare_load(id) else {
            return Task::none();
        };
        let id = id.to_owned();
        let instance = job.instance();
        Task::perform(crate::updater::blocking(move || job.run()), move |result| {
            Message::Plugin(Msg::Loaded {
                id: id.clone(),
                instance,
                result: result.unwrap_or_else(Err),
            })
        })
    }

    pub(crate) fn plugin_message(&mut self, message: Msg) -> Task<Message> {
        let task = self.plugin_message_inner(message);
        self.plugin_sync_bars();
        self.plugin_page_refresh();
        if self.plugins.marks_seen != self.plugins.generation {
            self.plugins.marks_seen = self.plugins.generation;
            self.clear_pane_caches();
        }
        task
    }

    fn plugin_message_inner(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Listed(installed, problems) => {
                if problems.is_empty() {
                    let ids = installed.iter().map(|i| i.id().to_owned()).collect();
                    crate::rights_app::forget_plugins_not_installed(&ids);
                }
                self.plugins.set_listed(installed, problems);
                self.plugin_start_enabled()
            }
            Msg::Loaded {
                id,
                instance,
                result,
            } => {
                self.plugins.finish_load(&id, instance, result);
                self.sync_plugin_keys();
                self.plugin_fetch_trees()
            }
            Msg::Tick => self.plugin_tick(),
            Msg::Answered(answers) => self.plugin_answered_calls(answers),
            Msg::Ui { key, msg } => self.plugin_ui(key, msg),
            Msg::InputDue { key, seq } => self.plugin_input_due(&key, seq),
            Msg::ClosePane(id) => match self.locate(id) {
                Some((_, handle)) => self.close_pane(handle),
                None => Task::none(),
            },
            Msg::PaneSplit(id, delta) => {
                self.plugin_pane_split(id, delta);
                Task::none()
            }
            Msg::Page(msg) => self.plugin_page_message(msg),
            Msg::Card {
                plugin,
                command,
                text,
                args: button_args,
            } => {
                self.w.plugin_card = None;
                // The arguments of the button first (checked when the card came in; `match` is
                // never one of them). The marked text is output of the terminal: it goes to the
                // command only with the right to read panes.
                let args =
                    card_command_args(button_args, text, self.plugin_may(&plugin, "pane.read"));
                self.run_plugin_command_with(&plugin, &command, args)
            }
        }
    }

    pub(crate) fn plugin_subscription(&self) -> Subscription<Message> {
        if self.plugins.busy() {
            Subscription::run(plugin_ticks)
        } else {
            Subscription::none()
        }
    }

    /// Calls into plugins, off the UI thread: one thread per plugin, its calls one after the
    /// other, so a plugin that takes its time holds up its own calls and no other's.
    pub(crate) fn plugin_calls(&mut self, calls: Vec<(PluginId, Call, Why)>) -> Task<Message> {
        let Some(runtime) = self.plugins.runtime_handle() else {
            return Task::none();
        };
        let mut groups: std::collections::BTreeMap<PluginId, Vec<(PluginId, Call, Why)>> =
            std::collections::BTreeMap::new();
        for call in calls {
            groups.entry(call.0.clone()).or_default().push(call);
        }
        Task::batch(groups.into_iter().map(|(plugin, group)| {
            let runtime = runtime.clone();
            let instance = self.plugins.instance_of(&plugin);
            Task::perform(
                crate::updater::blocking(move || run_calls(runtime, group, instance)),
                move |answers| {
                    // A group that never answered must not leave its plugin deaf to events.
                    Message::Plugin(Msg::Answered(answers.unwrap_or_else(|_| {
                        vec![Answer {
                            plugin: plugin.clone(),
                            instance,
                            why: Why::Event,
                            result: Err(CallError::Crashed),
                            took: Duration::ZERO,
                        }]
                    })))
                },
            )
        }))
    }

    /// What happens every 100 ms: requests of plugins, timers, events.
    fn plugin_tick(&mut self) -> Task<Message> {
        let (task, calls) = self.plugin_tick_calls();
        Task::batch([task, self.plugin_calls(calls)])
    }

    /// The tick without the calls: what it did on the UI thread (the task) and the calls into
    /// plugins it wants made (timers, events, marks), which the caller runs off the UI thread.
    pub(crate) fn plugin_tick_calls(&mut self) -> (Task<Message>, Vec<(PluginId, Call, Why)>) {
        self.plugin_flush_toasts();
        self.plugin_poll_events();
        self.plugin_poll_streams(Instant::now());
        let mut tasks = Vec::new();
        for request in self.plugins.take_requests() {
            tasks.push(self.plugin_request_handle(request));
        }
        let now = Instant::now();
        let masker = self.present_masker_shared();
        let timers = self.plugins.due_timers(now);
        let mut calls: Vec<(PluginId, Call, Why)> = self
            .plugins
            .events_to_deliver(timers)
            .into_iter()
            .map(|(id, e)| {
                let e = match &masker {
                    Some(masker) => super::mask_event(e, masker),
                    None => e,
                };
                (id, Call::Event(e), Why::Event)
            })
            .collect();
        calls.extend(self.plugin_code_marks_due(now));
        if now >= self.plugins.daily_next {
            self.plugins.daily_next = now + Duration::from_secs(6 * 60 * 60);
            tasks.push(self.plugin_daily_check());
        }
        (Task::batch(tasks), calls)
    }

    fn plugin_answered_calls(&mut self, answers: Vec<Answer>) -> Task<Message> {
        let mut tasks = Vec::new();
        for answer in answers {
            // The answer of a run that is over (the plugin was stopped, maybe started again):
            // it belongs to nothing that exists now.
            if answer.instance != self.plugins.instance_of(&answer.plugin) {
                continue;
            }
            self.plugins
                .note_result(&answer.plugin, &answer.result, answer.took);
            if let Why::Tree(key) = &answer.why {
                // The answer of a plugin that was switched off meanwhile leaves nothing: an entry
                // would keep the tree from being asked for when the plugin runs again.
                if !self.plugins.find(&key.plugin).is_some_and(|p| p.running()) {
                    continue;
                }
                // Even a failed call leaves an entry: it is not asked for again at once.
                self.plugins.trees.entry(key.clone()).or_default();
            }
            match (&answer.why, answer.result) {
                (Why::Event, _) => self.plugins.events_done(&answer.plugin, answer.instance),
                (Why::Marks { pane, shown }, result) => {
                    self.plugin_marks_answered(&answer.plugin, *pane, shown, &result);
                }
                (Why::Hover { pane, id, text }, result) => {
                    self.plugin_hover_answered(&answer.plugin, *pane, id, text, result);
                }
                (Why::Tree(key), Ok(Reply::Tree(change))) => {
                    let state = self.plugins.trees.entry(key.clone()).or_default();
                    if let Err(problem) = state.apply(change) {
                        self.plugin_note(
                            &answer.plugin,
                            &fill(
                                tr("Plugin “{plugin}”: its view was refused: {problem}"),
                                &[("plugin", &answer.plugin.0), ("problem", &problem)],
                            ),
                        );
                    }
                }
                (Why::Command | Why::Ui, Err(CallError::Plugin(e))) => {
                    let text = fill(
                        tr("Plugin “{plugin}”: {message}"),
                        &[
                            ("plugin", &self.plugin_title(&answer.plugin.0)),
                            ("message", &crate::plugin::shown(&e.message, 200)),
                        ],
                    );
                    self.show_toast(text);
                }
                (_, Err(e)) if !matches!(e, CallError::Plugin(_)) => {
                    log::warn!("plugin {}: {e}", answer.plugin.0);
                }
                _ => {}
            }
        }
        // A stopped plugin may have left a sidebar open that no longer exists.
        self.plugin_drop_gone_views();
        self.plugin_drop_gone_file_dialog();
        tasks.push(self.plugin_fetch_trees());
        Task::batch(tasks)
    }

    /// A notice of a plugin in the toast. It never takes the place of a notice of Patina that is
    /// shown: it waits (a few at most, in order) until the slot is free.
    pub(crate) fn show_plugin_toast(&mut self, plugin: &PluginId, text: String) {
        if self
            .w
            .toast
            .as_ref()
            .is_some_and(|toast| !toast.from_plugin && toast.shown_at(Instant::now()))
        {
            self.plugins.hold_toast(plugin, text);
        } else {
            self.w.toast = Some(crate::toast::Toast::from_plugin(text, Instant::now()));
        }
    }

    /// The next waiting notice of a plugin goes to the slot when no notice of Patina is in it.
    fn plugin_flush_toasts(&mut self) {
        if self.plugins.held_toasts.is_empty() {
            return;
        }
        let now = Instant::now();
        if self
            .w
            .toast
            .as_ref()
            .is_some_and(|toast| toast.shown_at(now))
        {
            return;
        }
        if let Some((_, text)) = self.plugins.held_toasts.pop_front() {
            self.w.toast = Some(crate::toast::Toast::from_plugin(text, now));
        }
    }

    /// The title of a plugin for texts to the user, with its id (the folder name, which no plugin
    /// can choose twice) unless the title is the id: a plugin titled like another one, or like
    /// Patina, cannot pass for it in a toast or a question.
    pub(crate) fn plugin_title(&self, id: &str) -> String {
        self.plugins
            .find(id)
            .map(|p| crate::plugin::labelled(p.title(), id))
            .unwrap_or_else(|| id.to_owned())
    }

    fn plugin_note(&mut self, plugin: &PluginId, text: &str) {
        log::warn!("plugin {}: {text}", plugin.0);
    }

    /// One request of a plugin, on the UI thread.
    pub(crate) fn plugin_request_handle(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::Pane { plugin, op, reply } => {
                let answer = self.plugin_pane_op(&plugin, op);
                let _ = reply.send(answer);
                Task::none()
            }
            Request::Run {
                plugin,
                id,
                args,
                reply,
            } => {
                let (answer, task) = self.plugin_run_by_plugin(&plugin, &id, args);
                let _ = reply.send(answer);
                task
            }
            Request::SettingChanged { plugin } => {
                let _ = plugin;
                self.plugins.rebuild();
                Task::none()
            }
            Request::OpenView { plugin, id, reply } => {
                let (answer, task) = self.plugin_open_view(&plugin, &id);
                let _ = reply.send(answer);
                task
            }
            Request::File { plugin, ask, reply } => {
                let instance = self.plugins.instance_of(&plugin);
                let answer = self.plugin_file_dialog(&plugin, instance, ask);
                let _ = reply.send(answer);
                Task::none()
            }
            Request::Toast {
                plugin,
                level,
                text,
            } => {
                let _ = level;
                let text = format!(
                    "{}: {}",
                    self.plugin_title(&plugin.0),
                    crate::plugin::shown(&text, 200)
                );
                self.show_plugin_toast(&plugin, text);
                Task::none()
            }
            Request::Clipboard { plugin, text } => {
                let notice = fill(
                    tr("Plugin “{plugin}” copied text to the clipboard."),
                    &[("plugin", &self.plugin_title(&plugin.0))],
                );
                self.show_plugin_toast(&plugin, notice);
                self.copy_to_clipboard(text)
            }
            Request::Publish { plugin, name, data } => {
                // Data for the AI agent: kept only for the plugins the user listed.
                if name.starts_with(crate::modules::ai::plugindata::PREFIX) {
                    self.ai.plugin_data.retain(&self.settings.agent.plugins);
                    if self.settings.agent.plugins.contains(&plugin.0) {
                        self.ai.plugin_data.publish(&plugin.0, &name, &data);
                    }
                }
                if let Ok(event) = BusEvent::custom(&format!("plugin.{}.{name}", plugin.0), &data) {
                    self.plugins.publish(event);
                    if self.plugins.counter_update(&plugin.0, &name, &data) {
                        self.plugin_sync_bars();
                    }
                    // The rules' channel trigger names a channel `<plugin>.<name>`; the engine
                    // keeps the event only if a rule watches that channel.
                    self.rules.queue(crate::rules_app::Queued::Channel {
                        channel: format!("{}.{name}", plugin.0),
                        data,
                    });
                }
                Task::none()
            }
            Request::Subscribe { plugin, kinds } => {
                self.plugins.subscribe(&plugin, &kinds);
                Task::none()
            }
            Request::Refresh { plugin, id } => {
                let local = super::convert::local(&plugin, &id)
                    .unwrap_or(&id)
                    .to_owned();
                let keys: Vec<TreeKey> = self
                    .plugins
                    .trees
                    .keys()
                    .filter(|k| {
                        k.plugin == plugin.0
                            && (k.id == local || k.id.split('#').next() == Some(local.as_str()))
                    })
                    .cloned()
                    .collect();
                self.plugin_refresh_trees(keys)
            }
        }
    }

    /// What a plugin may do with a pane: the text of its screen, its selection, its directory;
    /// typing into it goes through the same question as text of a rule does.
    fn plugin_pane_op(&mut self, plugin: &PluginId, op: PaneOp) -> Result<PaneAnswer, wit::Error> {
        let unavailable = |m: &str| error(wit::ErrorCode::Unavailable, m);
        match op {
            PaneOp::Read { pane, lines } => {
                let p = self
                    .any_pane(pane)
                    .ok_or_else(|| unavailable("no such pane"))?;
                if p.is_content_only() {
                    return Err(unavailable("this pane has no terminal"));
                }
                if p.session
                    .mode()
                    .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
                {
                    return Err(unavailable("a full-screen program has the screen"));
                }
                let term = p.session.term.lock();
                let (text, _) = crate::scrollback_io::scrollback_text(
                    &term,
                    crate::scrollback_io::MAX_TEXT_BYTES,
                );
                let lines = lines.min(patina_plugin_host::limits::MAX_READ_LINES) as usize;
                let all: Vec<&str> = text.lines().collect();
                let from = all.len().saturating_sub(lines);
                Ok(PaneAnswer::Text(all[from..].join("\n")))
            }
            PaneOp::Selection { pane } => {
                let p = self
                    .any_pane(pane)
                    .ok_or_else(|| unavailable("no such pane"))?;
                Ok(PaneAnswer::Maybe(p.session.copy_text(false)))
            }
            PaneOp::Cwd { pane } => {
                let p = self
                    .any_pane(pane)
                    .ok_or_else(|| unavailable("no such pane"))?;
                Ok(PaneAnswer::Maybe(
                    p.session.reported_cwd().map(|r| r.cwd.path),
                ))
            }
            PaneOp::Host { pane } => {
                let p = self
                    .any_pane(pane)
                    .ok_or_else(|| unavailable("no such pane"))?;
                Ok(PaneAnswer::Host(self.plugin_pane_host(p)))
            }
            PaneOp::Send { pane, text } => self
                .plugin_send(plugin, pane, &text)
                .map(|()| PaneAnswer::Done),
        }
    }

    /// The host a pane connects to, for a plugin with the right `pane.host`: what the connection
    /// is (the name, the login name when it names one, the kind, a port other than the standard
    /// one) and nothing of how it logs in. Masked as the screen is while presenting.
    fn plugin_pane_host(&self, pane: &crate::Pane) -> Option<wit::PaneHost> {
        use crate::hosts::Connect;
        let (name, user, connect) = match &pane.connection {
            Some(seen) => (seen.host.clone(), seen.user.clone(), seen.connect),
            None => (
                pane.host.clone().filter(|h| !h.is_empty())?,
                None,
                Connect::Ssh,
            ),
        };
        let (protocol, port) = match connect {
            Connect::SshPort(port) => ("ssh", Some(port)),
            Connect::Telnet(port) => ("telnet", Some(port)),
            Connect::Mosh => ("mosh", None),
            // `tsh ssh` is ssh; a serial console has no host to tell.
            Connect::Ssh | Connect::Tsh => ("ssh", None),
            Connect::Serial => return None,
        };
        Some(wit::PaneHost {
            name: self.present_text(name),
            user: user.map(|u| self.present_text(u)),
            protocol: protocol.to_owned(),
            port,
        })
    }

    /// The commands of the plugins as the palette lists them.
    pub(crate) fn plugin_palette_commands(&self) -> Vec<crate::palette_entries::PluginCommandInfo> {
        use crate::palette_entries::PluginCommandInfo;
        let mut out = Vec::new();
        for owned in &self.plugins.active.views {
            let Some(id) = owned.owner.as_str().strip_prefix("plugin.") else {
                continue;
            };
            let Some(local) =
                super::convert::local(&PluginId(id.to_owned()), owned.value.id.as_str())
            else {
                continue;
            };
            out.push(PluginCommandInfo {
                plugin: id.to_owned(),
                plugin_title: self.plugin_title(id),
                id: local.to_owned(),
                title: self.plugins.text(id, owned.value.title.as_str()),
                powerful: self.plugin_powerful(id),
                panel: true,
                pane: false,
            });
        }
        for owned in &self.plugins.active.pane_types {
            let Some(id) = owned.owner.as_str().strip_prefix("plugin.") else {
                continue;
            };
            let Some(local) =
                super::convert::local(&PluginId(id.to_owned()), owned.value.kind.as_str())
            else {
                continue;
            };
            out.push(PluginCommandInfo {
                plugin: id.to_owned(),
                plugin_title: self.plugin_title(id),
                id: local.to_owned(),
                title: self.plugins.text(id, owned.value.title.as_str()),
                powerful: self.plugin_powerful(id),
                panel: false,
                pane: true,
            });
        }
        for owned in &self.plugins.active.commands {
            let Some(id) = owned.owner.as_str().strip_prefix("plugin.") else {
                continue;
            };
            let Some(local) =
                super::convert::local(&PluginId(id.to_owned()), owned.value.id.as_str())
            else {
                continue;
            };
            out.push(PluginCommandInfo {
                plugin: id.to_owned(),
                plugin_title: self.plugin_title(id),
                id: local.to_owned(),
                title: self.plugins.text(id, owned.value.title.as_str()),
                powerful: self.plugin_powerful(id),
                panel: false,
                pane: false,
            });
        }
        out
    }

    fn plugin_powerful(&self, id: &str) -> crate::palette_entries::Powerful {
        self.plugins
            .find(id)
            .map(|p| crate::palette_entries::Powerful::of(&p.installed.consent.granted))
            .unwrap_or(crate::palette_entries::Powerful::No)
    }

    /// Runs the command `command` of the plugin `plugin` (the palette, a shortcut, a menu entry,
    /// a button): the plugin's `on-command`, off the UI thread.
    pub(crate) fn run_plugin_command(&mut self, plugin: &str, command: &str) -> Task<Message> {
        self.run_plugin_command_with(plugin, command, Vec::new())
    }

    pub(crate) fn run_plugin_command_with(
        &mut self,
        plugin: &str,
        command: &str,
        args: Vec<(String, String)>,
    ) -> Task<Message> {
        self.run_plugin_command_as(plugin, command, args, true)
    }

    /// `by_user`: the user started it (palette, key, click). A command a script, the agent or
    /// another plugin started is no user action (see `Gated::open_view`).
    pub(crate) fn run_plugin_command_as(
        &mut self,
        plugin: &str,
        command: &str,
        args: Vec<(String, String)>,
        by_user: bool,
    ) -> Task<Message> {
        let known = self.plugins.find(plugin).is_some_and(|p| p.running())
            && self.plugins.active.commands.iter().any(|c| {
                c.owner.as_str() == format!("plugin.{plugin}")
                    && c.value.id.as_str()
                        == super::convert::global(&PluginId(plugin.to_owned()), command)
            });
        if !known {
            self.show_toast(fill(
                tr("Plugin “{plugin}” does not run, or it has no such command."),
                &[("plugin", &self.plugin_title(plugin))],
            ));
            return Task::none();
        }
        let (id, args) = (command.to_owned(), args);
        let call = if by_user {
            Call::Command { id, args }
        } else {
            Call::PluginCommand { id, args }
        };
        self.plugin_calls(vec![(PluginId(plugin.to_owned()), call, Why::Command)])
    }

    /// A plugin runs a command through `commands.run`: a command of a plugin (its own or
    /// another's, the latter only when it holds the right the command names), or one of Patina
    /// (API 7.1, with the user's confirmation).
    fn plugin_run_by_plugin(
        &mut self,
        caller: &PluginId,
        id: &str,
        args: Vec<(String, String)>,
    ) -> (Result<(), wit::Error>, Task<Message>) {
        let refused = |m: &str| (Err(error(wit::ErrorCode::Denied, m)), Task::none());
        // A command of Patina itself: the right `commands.patina`, the manifest's list and the
        // user's confirmation (`patina_run.rs`).
        if !id.starts_with("plugin.") {
            return self.plugin_run_patina(caller, id, args);
        }
        let Some((plugin, command)) = id.strip_prefix("plugin.").and_then(|rest| {
            self.plugins.list.iter().find_map(|p| {
                rest.strip_prefix(p.id())?
                    .strip_prefix('.')
                    .map(|c| (p.id().to_owned(), c.to_owned()))
            })
        }) else {
            return refused("only commands of plugins can be run by a plugin");
        };
        let Some(owned) = self
            .plugins
            .active
            .commands
            .iter()
            .find(|c| c.value.id.as_str() == id)
        else {
            return (
                Err(error(wit::ErrorCode::NotFound, "no such command")),
                Task::none(),
            );
        };
        if let Some(right) = &owned.value.right {
            if plugin != caller.0 && !self.plugins.gate().granted(caller, right.0.as_str()) {
                return refused("the command asks for a right this plugin does not hold");
            }
        }
        (
            Ok(()),
            self.plugin_calls(vec![(
                PluginId(plugin),
                Call::PluginCommand { id: command, args },
                Why::Command,
            )]),
        )
    }

    /// The commands of the plugins with their default shortcuts, for the keymap (after plugins
    /// loaded or stopped).
    pub(crate) fn sync_plugin_keys(&mut self) {
        let commands = self.plugin_key_commands();
        self.keymap.sync_plugin_commands(commands);
    }

    fn plugin_key_commands(&self) -> Vec<crate::keymap::PluginCommand> {
        self.plugins
            .active
            .commands
            .iter()
            .filter_map(|c| {
                let owner = c.owner.as_str().strip_prefix("plugin.")?;
                let id = PluginId(owner.to_owned());
                let command = super::convert::local(&id, c.value.id.as_str())?;
                let binding = self
                    .plugins
                    .active
                    .bindings
                    .iter()
                    .find(|b| b.owner == c.owner && b.value.command == c.value.id)
                    .map(|b| &b.value);
                let default =
                    binding.and_then(|b| crate::keymap::Chord::parse(&b.chord.to_string()).ok());
                Some(crate::keymap::PluginCommand {
                    plugin: owner.to_owned(),
                    command: command.to_owned(),
                    title: fill(
                        tr("{plugin}: {entry}"),
                        &[
                            ("plugin", &self.plugin_title(owner)),
                            ("entry", &self.plugins.text(owner, c.value.title.as_str())),
                        ],
                    ),
                    default,
                    when: c.value.when.clone(),
                    specs: c.value.args.clone(),
                    key_when: binding.map(|b| b.when.clone()).unwrap_or_default(),
                    key_args: binding.map(|b| b.args.clone()).unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Tells the plugins what happened (they get it if they asked for it and may have it).
    pub(crate) fn plugin_event(&mut self, event: BusEvent) {
        self.plugins.publish(event);
    }

    /// Looks at the panes and tells the plugins what changed since the last look: panes that
    /// opened or closed, the focus, titles, folders and hosts. One look is cheap; it runs with
    /// the tick, and only while some plugin listens.
    pub(crate) fn plugin_poll_events(&mut self) {
        use super::{Seen, SeenPane};
        use patina_ids::{HostKey, PaneKind};
        // Looks while a plugin listens, and while a pane of a plugin is (or was) open: the plugin
        // is told when that pane closes, whatever it subscribed to.
        let plugin_panes = self.all_panes().any(|pane| pane.plugin_view.is_some())
            || self
                .plugins
                .seen
                .as_ref()
                .is_some_and(|seen| seen.panes.values().any(|pane| pane.owner.is_some()));
        if !self.plugins.listening() && !plugin_panes {
            self.plugins.seen = None;
            return;
        }
        let mut now = Seen {
            focus: Some(self.focused().id),
            ..Seen::default()
        };
        let mut kinds = std::collections::BTreeMap::new();
        for pane in self.all_panes() {
            let kind = match pane.plugin_view.as_deref() {
                Some(open) => super::global(&PluginId(open.plugin.clone()), &open.kind),
                None => "terminal".to_owned(),
            };
            kinds.insert(pane.id, kind);
            now.panes.insert(
                pane.id,
                SeenPane {
                    title: pane.title.clone(),
                    cwd: pane.session.reported_cwd().map(|r| r.cwd.path),
                    host: pane.host.clone().filter(|_| pane.status.is_running()),
                    owner: pane
                        .plugin_view
                        .as_deref()
                        .map(|open| (open.plugin.clone(), open.kind.clone())),
                },
            );
        }
        let Some(before) = self.plugins.seen.replace(now.clone()) else {
            return;
        };
        let mut events = Vec::new();
        for (id, pane) in &now.panes {
            let pid = PaneId(*id);
            match before.panes.get(id) {
                None => events.push(BusEvent::PaneOpened {
                    pane: pid,
                    kind: PaneKind(kinds.get(id).cloned().unwrap_or_default()),
                }),
                Some(old) => {
                    if old.title != pane.title {
                        events.push(BusEvent::TitleChanged { pane: pid });
                    }
                    if old.cwd != pane.cwd {
                        if let Some(cwd) = &pane.cwd {
                            events.push(BusEvent::CwdChanged {
                                pane: pid,
                                cwd: cwd.clone(),
                            });
                        }
                    }
                    if old.host != pane.host {
                        if let Some(host) = old.host.as_deref().and_then(|h| HostKey::parse(h).ok())
                        {
                            events.push(BusEvent::HostDisconnected { pane: pid, host });
                        }
                        if let Some(host) =
                            pane.host.as_deref().and_then(|h| HostKey::parse(h).ok())
                        {
                            events.push(BusEvent::HostConnected { pane: pid, host });
                        }
                    }
                }
            }
        }
        for (id, old) in before
            .panes
            .iter()
            .filter(|(id, _)| !now.panes.contains_key(id))
        {
            events.push(BusEvent::PaneClosed { pane: PaneId(*id) });
            if let Some((plugin, kind)) = &old.owner {
                self.plugins.pane_closed(plugin, kind, *id);
            }
        }
        if before.focus != now.focus {
            events.push(BusEvent::FocusChanged {
                pane: now.focus.map(PaneId),
            });
        }
        for event in events {
            self.plugins.publish(event);
        }
    }

    /// Asks the plugins that have a tree open for a new one.
    pub(crate) fn plugin_fetch_trees(&mut self) -> Task<Message> {
        // The tree of a pane that is closed is not kept (pane numbers are never used twice).
        let open = self.plugin_pane_keys();
        self.plugins
            .trees
            .retain(|key, _| key.kind != super::TreeKind::Pane || open.contains(key));
        let keys = self.plugin_wanted_trees();
        self.plugin_refresh_trees(keys)
    }

    pub(crate) fn plugin_refresh_trees(&mut self, keys: Vec<TreeKey>) -> Task<Message> {
        let calls = self.plugin_tree_calls(keys);
        self.plugin_calls(calls)
    }

    /// The calls that ask the running plugins for the trees `keys`.
    pub(crate) fn plugin_tree_calls(&self, keys: Vec<TreeKey>) -> Vec<(PluginId, Call, Why)> {
        keys.into_iter()
            .filter(|k| self.plugins.find(&k.plugin).is_some_and(|p| p.running()))
            .map(|key| {
                let plugin = PluginId(key.plugin.clone());
                let call = match key.kind {
                    super::TreeKind::View => Call::View {
                        id: key.id.clone(),
                        size: VIEW_SIZE,
                    },
                    super::TreeKind::Item => Call::View {
                        id: key.id.clone(),
                        size: ITEM_SIZE,
                    },
                    super::TreeKind::Pane => {
                        let (kind, pane) = key.id.split_once('#').unwrap_or((&key.id, "0"));
                        Call::Pane {
                            kind: kind.to_owned(),
                            pane: pane.parse().unwrap_or(0),
                            size: VIEW_SIZE,
                        }
                    }
                };
                (plugin, call, Why::Tree(key))
            })
            .collect()
    }

    /// The user did something in a tree of a plugin.
    fn plugin_ui(&mut self, key: TreeKey, msg: crate::plugin_ui::UiMsg) -> Task<Message> {
        let Some(state) = self.plugins.trees.get_mut(&key) else {
            return Task::none();
        };
        let debounce = msg.debounce_ms().filter(|d| *d > 0);
        let Some(event) = state.update(&msg) else {
            return Task::none();
        };
        match debounce {
            Some(ms) => {
                self.plugins.input_seq += 1;
                let seq = self.plugins.input_seq;
                self.plugins.pending_input.insert(key.clone(), (seq, event));
                Task::perform(
                    crate::updater::blocking(move || {
                        std::thread::sleep(Duration::from_millis(u64::from(ms)))
                    }),
                    move |_| {
                        Message::Plugin(Msg::InputDue {
                            key: key.clone(),
                            seq,
                        })
                    },
                )
            }
            None => self.plugin_send_ui(&key, event),
        }
    }

    fn plugin_input_due(&mut self, key: &TreeKey, seq: u64) -> Task<Message> {
        match self.plugins.pending_input.get(key) {
            Some((latest, _)) if *latest == seq => {
                let (_, event) = self.plugins.pending_input.remove(key).expect("checked");
                self.plugin_send_ui(key, event)
            }
            _ => Task::none(),
        }
    }

    fn plugin_send_ui(&mut self, key: &TreeKey, event: wit::UiEvent) -> Task<Message> {
        let view = match key.kind {
            super::TreeKind::Pane => key.id.split('#').next().unwrap_or(&key.id).to_owned(),
            _ => key.id.clone(),
        };
        self.plugin_calls(vec![(
            PluginId(key.plugin.clone()),
            Call::Ui { view, event },
            Why::Ui,
        )])
    }
}

impl Installed {
    #[allow(dead_code, reason = "used by the page")]
    pub(crate) fn title(&self) -> &str {
        &self.package.manifest.name
    }
}

impl App {
    /// Whether the plugin `plugin` runs and the user allowed it `right`.
    pub(crate) fn plugin_may(&self, plugin: &str, right: &str) -> bool {
        self.plugins.find(plugin).is_some_and(|p| p.running())
            && self
                .plugins
                .gate()
                .granted(&PluginId(plugin.to_owned()), right)
    }

    /// A rule of the user hands an event (`data`, JSON) to the plugin `plugin`; it arrives as the
    /// custom event `rule.fired`, to this plugin only and only with the right `events.custom`.
    pub(crate) fn plugin_rule_event(
        &mut self,
        plugin: &str,
        data: &str,
    ) -> Result<Task<Message>, crate::rules::runtime::Outcome> {
        use crate::rules::runtime::Outcome;
        let known = self.plugins.find(plugin).is_some_and(|p| p.running());
        if !known {
            return Err(Outcome::Gone);
        }
        let event = BusEvent::custom("rule.fired", data).map_err(|_| Outcome::Refused)?;
        let Some(wit_event) = super::event_to_wit(&event) else {
            return Err(Outcome::Refused);
        };
        if self.plugins.deliver(plugin, event.kind(), wit_event) {
            Ok(Task::none())
        } else {
            Err(Outcome::Refused)
        }
    }
}

/// What a button of a hover card hands to its command: the arguments the plugin put on the
/// button (never one named `match`), then the marked text as `match` when the plugin may read
/// panes. The marked text is output of the terminal, so it is not given to a plugin that may not
/// read it, and a button cannot pass its own text off as it.
pub(super) fn card_command_args(
    button: Vec<(String, String)>,
    marked: String,
    may_read: bool,
) -> Vec<(String, String)> {
    let mut args: Vec<(String, String)> = button
        .into_iter()
        .filter(|(name, _)| name != "match")
        .collect();
    if may_read {
        args.push(("match".to_owned(), marked));
    }
    args
}
