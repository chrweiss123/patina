// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules in the application: the engine built from `settings.rules`, the events of panes,
//! connections and plugin channels, and what a rule does (see `rules/`).
//!
//! Nothing reaches a pane without the user: a suggestion is put into an empty command line
//! without Enter, a run asks first (Cancel is the default) and then still passes the live host
//! guard. A rule's command goes to the pane of its event only, never to a broadcast.

use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::grid::Dimensions;
use iced::Task;

use crate::blocks::{self, BlockId, FinishedBlock};
use crate::cleantext::{one_line_max, same_name};
use crate::i18n::{fill, tr};
use crate::modules::broadcast::ring::Origin;
use crate::plugin::api;
use crate::rules::ask::Ask;
use crate::rules::engine::{
    Action, BuildOptions, Engine, Event, Facts, Rule, Suggestion, Trigger, EVENT_BUDGET,
    MAX_SCAN_BYTES,
};
use crate::rules::gate::{self, Gate, Why};
use crate::rules::runtime::{Admit, Budget, Fired, Outcome, PromptMark, Runtime};
use crate::rules::template::{self, Values};
use crate::rules::{ActionKind, ConnEvent, MarkTarget, RuleSet, TriggerKind, MAX_MESSAGE_CHARS};
use crate::session::PaneId;
use crate::toast::Toast;
use crate::{focus, guard, App, Message, Pane, Tab};

/// Events kept until they are handled; more are dropped (oldest first).
const MAX_QUEUE: usize = 256;
/// Longest command line handed to a plugin, in characters.
const MAX_EVENT_COMMAND_CHARS: usize = 256;
/// Longest command shown in the hint after an automatic run, in characters.
const MAX_SHOWN_COMMAND_CHARS: usize = 80;

/// The rules while Patina runs.
#[derive(Debug, Default)]
pub(crate) struct RulesState {
    pub(crate) engine: Engine,
    pub(crate) runtime: Runtime,
    /// The rule log on disk (`rules.log`), shown on the Rules page.
    pub(crate) log_file: crate::rulelog::RuleLog,
    /// The rule suggestions of plugins the user accepted or dismissed.
    pub(crate) suggestions: crate::rules_suggest::Store,
    /// Suggestions (`<plugin>/<id>`) a notice told about in this run.
    pub(crate) noticed: std::collections::HashSet<String>,
    queue: Vec<Queued>,
    /// Commands that ran without asking (pane, command), for the tests.
    #[cfg(test)]
    pub(crate) ran: Vec<(PaneId, String)>,
    /// Events handled and the longest time one took, for the stress test.
    #[cfg(test)]
    pub(crate) handled: (u64, std::time::Duration),
}

/// Something rules may react to, kept until the current message is handled.
#[derive(Clone, Debug)]
pub(crate) enum Queued {
    CommandEnd {
        pane: PaneId,
        info: FinishedBlock,
    },
    /// `facts`: taken before the pane went away with its connection.
    Connection {
        pane: PaneId,
        event: ConnEvent,
        facts: Option<Facts>,
    },
    Channel {
        channel: String,
        data: String,
    },
}

impl Queued {
    fn pane(&self) -> Option<PaneId> {
        match self {
            Queued::CommandEnd { pane, .. } | Queued::Connection { pane, .. } => Some(*pane),
            Queued::Channel { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// A queued event, sent to the window of its pane.
    Event(Box<Queued>),
}

/// What a firing is about (one event, the same for all its rules).
#[derive(Clone, Debug, Default)]
struct Firing {
    pane: Option<PaneId>,
    block: Option<BlockId>,
    host: Option<String>,
    /// How many rule commands led to the event (0: the user's own).
    depth: u8,
    exit: Option<i32>,
    command: Option<String>,
    connection: Option<ConnEvent>,
    channel: Option<(String, String)>,
}

impl RulesState {
    pub(crate) fn new(set: &RuleSet) -> Self {
        Self {
            engine: Engine::build(set, build_options()),
            log_file: crate::rulelog::RuleLog::open(crate::logging::state_dir().as_deref()),
            suggestions: crate::rules_suggest::Store::open(crate::logging::state_dir().as_deref()),
            ..Self::default()
        }
    }

    /// Remembers an event; nothing when no rule could fire for it.
    pub(crate) fn queue(&mut self, event: Queued) {
        let wanted = match &event {
            Queued::CommandEnd { .. } => !self.engine.is_empty(),
            Queued::Connection { .. } => self.engine.wants_connections(),
            Queued::Channel { channel, .. } => self.engine.watches_channel(channel),
        };
        if !wanted {
            return;
        }
        if self.queue.len() >= MAX_QUEUE {
            self.queue.remove(0);
            log::warn!("rules: too many events at once, the oldest one was dropped");
        }
        self.queue.push(event);
    }
}

fn build_options() -> BuildOptions {
    BuildOptions {
        plugin_rules: crate::rights_app::would_allow("rules.plugin", None),
    }
}

impl Pane {
    /// Whether a command can be put into the shell now: no full-screen program, a prompt
    /// waits (marked, or an unmarked `user@host` prompt) and the command line is empty (the
    /// first checks of "Run again").
    pub(crate) fn rule_prompt_ready(&self) -> bool {
        let Some(marked) = self.session.marked_prompt_waits() else {
            return false;
        };
        (marked || self.prompt.unmarked_prompt().is_some())
            && !self.line.uncertain()
            && self.line.line().is_empty()
    }

    /// Which prompt waits for a command now (see [`PromptMark`]), if one does.
    pub(crate) fn rule_prompt_mark(&self) -> Option<PromptMark> {
        if let Some(block) = self.session.open_prompt_block() {
            return Some(PromptMark::Marked(block));
        }
        self.prompt.unmarked_prompt().map(PromptMark::Unmarked)
    }
}

impl App {
    /// Builds the engine again after `settings.rules` changed.
    pub(crate) fn rules_rebuild(&mut self) {
        self.rules.engine = Engine::build(&self.settings.rules, build_options());
        let list = &self.settings.rules.list;
        self.rules
            .runtime
            .retain_rules(|name| list.iter().any(|spec| same_name(&spec.name, name)));
    }

    /// Handles the remembered events (after every message). An event of a pane in another
    /// window goes there, so that questions and hints open where the pane is.
    pub(crate) fn rules_flush(&mut self) -> Task<Message> {
        if self.rules.queue.is_empty() {
            return Task::none();
        }
        let queued = std::mem::take(&mut self.rules.queue);
        let mut tasks = Vec::with_capacity(queued.len());
        for event in queued {
            match event.pane().and_then(|pane| self.owner_of(pane)) {
                Some(owner) if owner != self.w.key => tasks.push(Task::done(Message::For(
                    owner,
                    Box::new(Message::Rules(Msg::Event(Box::new(event)))),
                ))),
                _ => tasks.push(self.rules_handle(event)),
            }
        }
        Task::batch(tasks)
    }

    pub(crate) fn rules_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Event(event) => self.rules_handle(*event),
        }
    }

    /// What the rules know about `pane` of `tab`.
    pub(crate) fn rule_facts(&self, tab: &Tab, pane: &Pane) -> Facts {
        let target = self.scope_target(tab, pane);
        let user = pane
            .prompt
            .current()
            .map(|identity| identity.user.clone())
            .or_else(|| pane.launch.as_ref().and_then(|launch| launch.user.clone()));
        Facts {
            ssh: !target.hosts.is_empty() || pane.launch.is_some(),
            hosts: target.hosts,
            user,
            group: target.group,
        }
    }

    /// One line of the rule log (memory and `rules.log`); the Rules page shows it at once.
    pub(crate) fn rule_record(&mut self, fired: Fired) {
        self.rules.log_file.push(&fired);
        self.rules.runtime.record(fired);
        self.rules_page_refresh();
    }

    fn rule_line(
        &self,
        rule: &str,
        firing: &Firing,
        action: ActionKind,
        outcome: Outcome,
    ) -> Fired {
        Fired {
            at: crate::clock::now_secs(),
            rule: rule.to_owned(),
            pane: firing
                .pane
                .and_then(|id| self.any_pane(id))
                .map(Self::pane_label),
            host: firing.host.clone(),
            action,
            outcome,
        }
    }

    fn rules_handle(&mut self, event: Queued) -> Task<Message> {
        #[cfg(test)]
        let started = Instant::now();
        let task = self.rules_handle_timed(event);
        #[cfg(test)]
        {
            let (count, longest) = &mut self.rules.handled;
            *count += 1;
            *longest = (*longest).max(started.elapsed());
        }
        task
    }

    fn rules_handle_timed(&mut self, event: Queued) -> Task<Message> {
        let now = Instant::now();
        let (facts, firing, output) = match &event {
            Queued::CommandEnd { pane, info } => {
                // Rules leave tunnel consoles alone.
                let Some((tab, p)) = self
                    .tab_and_pane(*pane)
                    .filter(|(_, p)| !p.is_tunnel() && !p.is_content_only())
                else {
                    return Task::none();
                };
                let facts = self.rule_facts(tab, p);
                let output = if self.rules.engine.wants_output(&facts) {
                    p.session
                        .block_output(info.block.id, MAX_SCAN_BYTES)
                        .map(|(text, _)| text)
                } else {
                    None
                };
                let firing = Firing {
                    pane: Some(*pane),
                    block: Some(info.block.id),
                    host: facts.hosts.first().cloned(),
                    exit: info.exit,
                    command: Some(info.command.clone()),
                    ..Firing::default()
                };
                (Some(facts), firing, output)
            }
            Queued::Connection { pane, event, facts } => {
                let facts = match facts {
                    Some(facts) => facts.clone(),
                    None => match self.tab_and_pane(*pane) {
                        Some((tab, p)) => self.rule_facts(tab, p),
                        None => return Task::none(),
                    },
                };
                let firing = Firing {
                    pane: Some(*pane),
                    host: facts.hosts.first().cloned(),
                    connection: Some(*event),
                    ..Firing::default()
                };
                (Some(facts), firing, None)
            }
            Queued::Channel { channel, data } => {
                let firing = Firing {
                    channel: Some((channel.clone(), data.clone())),
                    ..Firing::default()
                };
                (None, firing, None)
            }
        };
        // Loop protection: the rule whose command caused this block does not fire on it.
        let caused = match &event {
            Queued::CommandEnd { pane, info } => {
                self.rules
                    .runtime
                    .caused_by(*pane, info.block.started_at, now)
            }
            _ => None,
        };
        let firing = Firing {
            depth: caused.as_ref().map_or(0, |caused| caused.depth),
            ..firing
        };
        let evaluation = {
            let happened = match &event {
                Queued::CommandEnd { info, .. } => Event::CommandEnd {
                    command: &info.command,
                    exit: info.exit,
                    output: output.as_deref(),
                },
                Queued::Connection { event, .. } => Event::Connection(*event),
                Queued::Channel { channel, data } => Event::Channel { channel, data },
            };
            self.rules.engine.evaluate(
                facts.as_ref(),
                &happened,
                caused.as_ref().map(|caused| caused.rule.as_str()),
                EVENT_BUDGET,
            )
        };
        for index in evaluation.over_budget {
            if let Some(rule) = self.rules.engine.rule(index) {
                let line = self.rule_line(
                    &rule.name,
                    &firing,
                    action_kind(&rule.action),
                    Outcome::OverBudget,
                );
                self.rule_record(line);
            }
        }
        let tasks: Vec<Task<Message>> = evaluation
            .hits
            .into_iter()
            .map(|hit| self.rule_fire(hit.index, hit.values, &firing))
            .collect();
        Task::batch(tasks)
    }

    fn rule_fire(&mut self, index: usize, values: Values, firing: &Firing) -> Task<Message> {
        let Some(rule) = self.rules.engine.rule(index).cloned() else {
            return Task::none();
        };
        let kind = action_kind(&rule.action);
        let admitted =
            self.rules
                .runtime
                .admit(&rule.name, firing.pane, rule.cooldown, Instant::now());
        let (outcome, task) = match admitted {
            Admit::Cooldown => (Outcome::Cooldown, Task::none()),
            Admit::RateLimited => (Outcome::RateLimited, Task::none()),
            Admit::Yes => match &rule.action {
                Action::Notice { message } => {
                    (self.rule_notice(&rule, message, firing), Task::none())
                }
                Action::Mark { target } => (self.rule_mark(*target, firing), Task::none()),
                Action::HostNote => (self.rule_host_note(firing), Task::none()),
                Action::Suggest { command } => (
                    self.rule_suggest(&rule, command, &values, firing),
                    Task::none(),
                ),
                Action::Run { command } => {
                    (self.rule_run(&rule, command, &values, firing), Task::none())
                }
                Action::Plugin { name } => self.rule_plugin(&rule, name, values, firing),
            },
        };
        let line = self.rule_line(&rule.name, firing, kind, outcome);
        self.rule_record(line);
        task
    }

    /// A hint at the bottom of the pane's window; a click shows the pane.
    fn rule_toast(&mut self, text: String, pane: Option<PaneId>) {
        match pane.filter(|id| self.any_pane(*id).is_some()) {
            Some(pane) => self.w.toast = Some(Toast::with_action(text, Instant::now(), pane)),
            None => self.show_toast(text),
        }
    }

    fn rule_notice(&mut self, rule: &Rule, message: &str, firing: &Firing) -> Outcome {
        let text = fill(
            tr("Rule “{rule}”: {text}"),
            &[
                ("text", &one_line_max(message, MAX_MESSAGE_CHARS)),
                ("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS)),
            ],
        );
        self.rule_toast(text, firing.pane);
        Outcome::Shown
    }

    fn rule_host_note(&mut self, firing: &Firing) -> Outcome {
        let Some(host) = firing.host.clone() else {
            return Outcome::Gone;
        };
        let Some(note) = self.note_for(Some(&host)) else {
            return Outcome::Gone;
        };
        let text = fill(
            tr("Note for {host}: {note}"),
            &[
                ("note", &one_line_max(&note, MAX_MESSAGE_CHARS)),
                ("host", &one_line_max(&host, MAX_MESSAGE_CHARS)),
            ],
        );
        self.rule_toast(text, firing.pane);
        Outcome::Shown
    }

    fn rule_mark(&mut self, target: MarkTarget, firing: &Firing) -> Outcome {
        let Some((index, handle)) = firing.pane.and_then(|pane| self.w.locate(pane)) else {
            return Outcome::Gone;
        };
        let shown = index == self.w.active;
        let cap = self.fx.options.scrollback_lines;
        let tab = &mut self.w.tabs[index];
        let Some(pane) = tab.panes.get_mut(handle) else {
            return Outcome::Gone;
        };
        match target {
            MarkTarget::Block => {
                let Some(block) = firing.block else {
                    return Outcome::Gone;
                };
                let marked = {
                    let term = pane.session.term.lock();
                    let line = {
                        let mut list = blocks::lock(pane.session.blocks());
                        list.sync(&term);
                        list.get(block)
                            .map(|block| list.grid_line(block.prompt_line))
                    };
                    let history = term.history_size() as i64;
                    match line.filter(|line| (-history..i64::from(i32::MAX)).contains(line)) {
                        Some(line) => {
                            let mut marks = pane.bookmarks.borrow_mut();
                            marks.set_scrollback(cap);
                            marks.mark(&term, line as i32)
                        }
                        None => false,
                    }
                };
                pane.cache.clear();
                if !marked {
                    return Outcome::Gone;
                }
            }
            MarkTarget::Pane => {
                pane.bell_at = Some(Instant::now());
                if !shown {
                    tab.bell = true;
                }
            }
            MarkTarget::Tab => {
                if shown {
                    pane.bell_at = Some(Instant::now());
                } else {
                    tab.bell = true;
                }
            }
        }
        Outcome::Shown
    }

    /// Whether a question is open in the acting window (a rule then types nothing).
    fn rule_question_open(&self) -> bool {
        self.w.pending_run.is_some()
            || self.w.pending_paste.is_some()
            || self.w.snippet_card.is_some()
            || self.w.snippet_scope_confirm.is_some()
            || self.w.link_confirm.is_some()
    }

    /// Whether a rule already put a command into the prompt that waits in `pane`.
    fn rule_pane_busy(&mut self, pane: PaneId) -> bool {
        let now = self.any_pane(pane).and_then(Pane::rule_prompt_mark);
        self.rules.runtime.is_busy(pane, now)
    }

    /// A rule is about to put a command into `pane`: the prompt waiting there takes no other.
    fn rule_mark_busy(&mut self, pane: PaneId) {
        if let Some(at) = self.any_pane(pane).and_then(Pane::rule_prompt_mark) {
            self.rules.runtime.mark_busy(pane, at);
        }
    }

    /// The command of a suggestion or a run with the values put in, if the pane can take it now.
    fn rule_command(
        &mut self,
        rule: &Rule,
        template: &str,
        values: &Values,
        firing: &Firing,
    ) -> Result<(PaneId, template::Rendered), Outcome> {
        let Some(pane) = firing.pane else {
            return Err(Outcome::Gone);
        };
        let rendered = match template::render(template, values) {
            Ok(rendered) => rendered,
            Err(template::RenderError::Value) => {
                // No command is built: nothing is put in, no question opens.
                let text = fill(
                    tr("Rule “{rule}”: a value holds a backslash, a single quote, a backtick, $( or ${, or starts with a dash, so no command was built."),
                    &[("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS))],
                );
                self.rule_toast(text, Some(pane));
                return Err(Outcome::Refused);
            }
            Err(_) => {
                // A snippet's text is not checked when the rule is saved: say why it fails.
                let text = fill(
                    tr("Rule “{rule}” built no command: {reason}"),
                    &[
                        ("reason", &template::failure_reason(template, values)),
                        ("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS)),
                    ],
                );
                self.rule_toast(text, Some(pane));
                return Err(Outcome::Refused);
            }
        };
        let Some(ready) = self
            .any_pane(pane)
            .filter(|p| p.status.is_running())
            .map(Pane::rule_prompt_ready)
        else {
            return Err(Outcome::Gone);
        };
        if self.rule_question_open() || self.held_elsewhere(&[pane]) {
            return Err(Outcome::Refused);
        }
        // One command per prompt: a rule already sent one to this prompt (it may be running
        // without the screen showing it yet).
        if self.rule_pane_busy(pane) {
            return Err(Outcome::Busy);
        }
        if !ready {
            let text = fill(
                tr("Rule “{rule}” has a suggestion, but the command line is busy."),
                &[("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS))],
            );
            self.rule_toast(text, Some(pane));
            return Err(Outcome::Busy);
        }
        Ok((pane, rendered))
    }

    fn rule_suggest(
        &mut self,
        rule: &Rule,
        command: &Suggestion,
        values: &Values,
        firing: &Firing,
    ) -> Outcome {
        let template = match command {
            Suggestion::Command(text) => text.clone(),
            Suggestion::Snippet(name) => match self.settings.snippets.named(name) {
                Some(snippet) => snippet.text.clone(),
                None => {
                    // Renamed or deleted since the rule was saved.
                    let text = fill(
                        tr("Rule “{rule}”: the snippet “{snippet}” was not found."),
                        &[
                            ("snippet", &one_line_max(name, MAX_MESSAGE_CHARS)),
                            ("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS)),
                        ],
                    );
                    self.rule_toast(text, firing.pane);
                    return Outcome::Gone;
                }
            },
        };
        let (pane, rendered) = match self.rule_command(rule, &template, values, firing) {
            Ok(found) => found,
            Err(outcome) => return outcome,
        };
        // Pasted without Enter, into this pane only (never its broadcast).
        self.rule_mark_busy(pane);
        self.deliver(
            &[pane],
            rendered.command.as_bytes(),
            Origin::Snippet(pane, false),
        );
        let focused = self
            .w
            .tabs
            .get(self.w.active)
            .and_then(|tab| tab.panes.get(tab.focus()))
            .map(|p| p.id);
        if focused != Some(pane) {
            let label = self
                .any_pane(pane)
                .map(Self::pane_label)
                .unwrap_or_default();
            let text = fill(
                tr("Rule “{rule}” put a command into {pane}."),
                &[
                    ("pane", &one_line_max(&label, MAX_MESSAGE_CHARS)),
                    ("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS)),
                ],
            );
            self.rule_toast(text, Some(pane));
        }
        Outcome::Inserted
    }

    /// Automatic is switched on and the policy allows it (the header pill shows, the shortcut
    /// applies).
    pub(crate) fn automatic_active(&self) -> bool {
        self.settings.rules.automatic.enabled && crate::rights_app::would_allow("rules.auto", None)
    }

    /// For the header bar: `Some(paused)` while automatic is active.
    pub(crate) fn automatic_pill(&self) -> Option<bool> {
        self.automatic_active().then_some(self.rules.runtime.paused)
    }

    /// The pill or the shortcut: pauses or resumes automatic rules (until Patina ends).
    pub(crate) fn toggle_automatic_pause(&mut self) -> Task<Message> {
        if !self.automatic_active() {
            return Task::none();
        }
        let paused = !self.rules.runtime.paused;
        self.rules.runtime.paused = paused;
        log::info!(
            "rules: automatic {}",
            if paused { "paused" } else { "resumed" }
        );
        self.show_toast(
            if paused {
                tr("Automatic paused.")
            } else {
                tr("Automatic resumed.")
            }
            .to_owned(),
        );
        Task::none()
    }

    /// Runs the command without asking if every condition of the gate holds, else asks (Cancel
    /// is the default).
    fn rule_run(
        &mut self,
        rule: &Rule,
        command: &str,
        values: &Values,
        firing: &Firing,
    ) -> Outcome {
        let (pane, rendered) = match self.rule_command(rule, command, values, firing) {
            Ok(found) => found,
            Err(outcome) => return outcome,
        };
        let Some(p) = self.any_pane(pane) else {
            return Outcome::Gone;
        };
        let pane_label = Self::pane_label(p);
        let live = self.guard_live(p);
        let broadcast = p.ring.is_some();
        let now = Instant::now();
        let budget = self.rules.runtime.auto_budget(&rule.name, pane, now);
        let has_placeholders = command.contains("{{")
            || rendered
                .parts
                .iter()
                .any(|part| matches!(part, template::Part::Value { .. }));
        let decision = gate::gate(&gate::Inputs {
            global_on: self.settings.rules.automatic.enabled,
            paused: self.rules.runtime.paused,
            policy_allows: crate::rights_app::would_allow("rules.auto", None),
            rule_allows: rule.automatic,
            has_placeholders,
            command: &rendered.command,
            allow: &self.settings.rules.automatic.allow,
            live,
            broadcast,
            depth: firing.depth,
            budget_left: budget == Budget::Left,
        });
        let why = match decision {
            Gate::Run => return self.rule_run_now(rule, pane, &pane_label, rendered, firing),
            Gate::Ask(why) => why,
        };
        if why == Why::Budget && budget == Budget::GlobalFull && !self.rules.runtime.paused {
            // Something keeps triggering: automatic stops itself until the user resumes it.
            self.rules.runtime.paused = true;
            log::warn!("rules: automatic paused itself after too many runs");
            self.add_notice(
                tr("Automatic was paused: more than 20 automatic runs in 10 minutes.").to_owned(),
            );
        }
        let ask = Ask {
            rule: rule.name.clone(),
            pane,
            pane_label: pane_label.clone(),
            host: firing.host.clone(),
            live,
            broadcast,
            parts: rendered.parts,
            changed: rendered.changed,
            unusual: rendered.unusual,
            depth: firing.depth,
            why: (rule.automatic && why != Why::NotInRule).then_some(why),
            agent: None,
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.pending_run = Some(guard::PendingRun {
            origin: Origin::Snippet(pane, true),
            bytes: rendered.command.clone().into_bytes(),
            targets: vec![pane],
            warning: guard::LiveWarning {
                line: rendered.command,
                rule: String::new(),
                hosts: vec![pane_label],
                uncertain: false,
                plugin: None,
                from_rule: Some(Box::new(ask)),
                after_rule: None,
            },
        });
        // Cancel (the first button) has the focus; Enter keeps cancelling.
        self.w.confirm_focus = focus::Ring::starting_at(0);
        focus::clear(focus::Scope::RunConfirm);
        Outcome::Asked
    }

    /// The gate let the command through: it runs in `pane` alone, as if typed with Enter.
    fn rule_run_now(
        &mut self,
        rule: &Rule,
        pane: PaneId,
        pane_label: &str,
        rendered: template::Rendered,
        firing: &Firing,
    ) -> Outcome {
        let origin = Origin::Snippet(pane, true);
        let bytes = rendered.command.as_bytes();
        // Cannot hold here (the pane is no live host), but the live host guard has the last
        // word: if it holds, its question opens instead (and that answer counts nothing).
        if self.guard_hold(&[pane], bytes, origin) {
            return Outcome::Asked;
        }
        let now = Instant::now();
        self.rules.runtime.auto_take(&rule.name, pane, now);
        // Set before the command is written: the block it starts is this rule's.
        self.rules
            .runtime
            .note_sent(pane, &rule.name, firing.depth.saturating_add(1), now);
        self.rule_mark_busy(pane);
        self.deliver(&[pane], bytes, origin);
        log::info!("rules: a rule ran its command without asking");
        let text = fill(
            tr("Rule “{rule}” ran “{command}” in {pane}."),
            &[
                (
                    "command",
                    &one_line_max(&rendered.command, MAX_SHOWN_COMMAND_CHARS),
                ),
                ("pane", &one_line_max(pane_label, MAX_MESSAGE_CHARS)),
                ("rule", &one_line_max(&rule.name, MAX_MESSAGE_CHARS)),
            ],
        );
        self.rule_toast(text, Some(pane));
        #[cfg(test)]
        self.rules.ran.push((pane, rendered.command));
        Outcome::RanAutomatically
    }

    /// Hands the event to a plugin (right `rule.events`).
    fn rule_plugin(
        &mut self,
        rule: &Rule,
        name: &str,
        values: Values,
        firing: &Firing,
    ) -> (Outcome, Task<Message>) {
        let live = firing
            .pane
            .and_then(|id| self.any_pane(id))
            .is_some_and(|pane| self.guard_live(pane));
        let trigger = match &rule.trigger {
            Trigger::Output { .. } => TriggerKind::Output,
            Trigger::CommandEnd { .. } => TriggerKind::CommandEnd,
            Trigger::Connection { .. } => TriggerKind::Connection,
            Trigger::Channel { .. } => TriggerKind::Channel,
        };
        let (channel, data) = match &firing.channel {
            Some((channel, data)) => (
                Some(channel.clone()),
                serde_json::from_str(data).ok().map(Arc::new),
            ),
            None => (None, None),
        };
        let event = api::RuleEvent {
            rule: rule.name.clone(),
            trigger: trigger.id(),
            event: firing.connection.map(ConnEvent::id),
            host: firing.host.clone(),
            live,
            exit: firing.exit,
            command: firing
                .command
                .as_deref()
                .map(|command| one_line_max(command, MAX_EVENT_COMMAND_CHARS)),
            values: values
                .0
                .into_iter()
                .map(|(name, value)| (name, template::clean_value(&value).0))
                .collect(),
            channel,
            data,
        };
        match self.plugin_rule_event(name, event, firing.pane) {
            Ok(task) => (Outcome::Sent, task),
            Err(outcome) => (outcome, Task::none()),
        }
    }

    /// The answer to the question before a rule's command runs, or to the live warning that
    /// followed it (from `guard_message`).
    pub(crate) fn rule_answered(&mut self, pending: guard::PendingRun, run: bool) -> Task<Message> {
        let (ask, second) = match (&pending.warning.from_rule, &pending.warning.after_rule) {
            (Some(ask), _) => ((**ask).clone(), false),
            (None, Some(ask)) => ((**ask).clone(), true),
            (None, None) => return Task::none(),
        };
        let firing = Firing {
            pane: Some(ask.pane),
            host: ask.host.clone(),
            ..Firing::default()
        };
        // The AI agent's command (same questions, same checks): its answer goes to the agent.
        let record = |app: &mut App, outcome| match ask.agent {
            Some(step) => app.agent_outcome(step, outcome),
            None => {
                let line = app.rule_line(&ask.rule, &firing, ActionKind::Run, outcome);
                app.rule_record(line);
            }
        };
        if !run {
            record(self, Outcome::Declined);
            return Task::none();
        }
        let ready = self
            .any_pane(ask.pane)
            .is_some_and(|pane| pane.status.is_running() && pane.rule_prompt_ready());
        if !ready || self.rule_pane_busy(ask.pane) {
            self.show_toast(
                tr("The pane is no longer waiting for a command; nothing was sent.").to_owned(),
            );
            record(self, Outcome::Busy);
            return Task::none();
        }
        if self.held_elsewhere(&pending.targets) {
            record(self, Outcome::Refused);
            return Task::none();
        }
        // An agent's command is checked once more right before it is written.
        if ask
            .agent
            .is_some_and(|step| !self.agent_may_run(step, &pending))
        {
            record(self, Outcome::Refused);
            return Task::none();
        }
        let origin = Origin::Snippet(ask.pane, true);
        // A dangerous command on a live host still gets the live warning as a second question;
        // its answer comes back here.
        if !second && self.guard_hold(&pending.targets, &pending.bytes, origin) {
            if let Some(held) = self.w.pending_run.as_mut() {
                held.warning.after_rule = Some(Box::new(ask.clone()));
            }
            return Task::none();
        }
        // Set right before the command is written: the block it starts is this rule's.
        if ask.agent.is_none() {
            self.rules.runtime.note_sent(
                ask.pane,
                &ask.rule,
                ask.depth.saturating_add(1),
                Instant::now(),
            );
        }
        self.rule_mark_busy(ask.pane);
        self.deliver(&pending.targets, &pending.bytes, origin);
        record(self, Outcome::Ran);
        Task::none()
    }
}

fn action_kind(action: &Action) -> ActionKind {
    match action {
        Action::Notice { .. } => ActionKind::Notice,
        Action::Mark { .. } => ActionKind::Mark,
        Action::HostNote => ActionKind::HostNote,
        Action::Suggest { .. } => ActionKind::Suggest,
        Action::Run { .. } => ActionKind::Run,
        Action::Plugin { .. } => ActionKind::Plugin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::tests::{command_output, feed_session};
    use crate::rules::engine::tests::spec;
    use crate::rules::{check, Spec};
    use std::time::Duration;

    /// An app whose panes run `sleep` (the terminal itself echoes what is typed).
    fn app() -> App {
        let shell = crate::session::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        let mut app = App::with_shell(Some(shell)).0;
        app.w.window = Some(iced::window::Id::unique());
        app
    }

    fn set_rules(app: &mut App, list: Vec<Spec>) {
        let mut set = RuleSet {
            list,
            ..RuleSet::default()
        };
        check::check_set(&mut set);
        for spec in &set.list {
            assert_eq!(spec.problem, None, "{}", spec.name);
        }
        app.settings.rules = set;
        app.rules_rebuild();
    }

    /// The shell integration reports `command` with `output` and `exit`, then a prompt waits;
    /// the finished block reaches the app as the event loop would bring it.
    fn finish(app: &mut App, pane: PaneId, command: &str, output: &str, exit: i32) {
        let session = &app.any_pane(pane).expect("pane").session;
        feed_session(session, &command_output(command, output, exit));
        feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        let finished = app.any_pane(pane).expect("pane").session.take_finished();
        assert!(!finished.is_empty());
        for info in finished {
            let _ = app.update(Message::CommandFinished { pane, info });
        }
    }

    #[test]
    fn only_wanted_events_are_queued_and_the_queue_is_bounded() {
        let mut set = RuleSet {
            list: vec![spec("Alarm", |s| {
                s.trigger = "channel".into();
                s.channel = "feed.alarms".into();
            })],
            ..RuleSet::default()
        };
        check::check_set(&mut set);
        assert_eq!(set.list[0].problem, None);
        let mut rules = RulesState {
            engine: Engine::build(&set, build_options()),
            ..RulesState::default()
        };
        // No rule could fire for these: nothing is kept.
        rules.queue(Queued::Channel {
            channel: "feed.other".into(),
            data: "{}".into(),
        });
        rules.queue(Queued::Connection {
            pane: 1,
            event: ConnEvent::Opened,
            facts: None,
        });
        assert!(rules.queue.is_empty());
        // A flood keeps the newest MAX_QUEUE events.
        for n in 0..MAX_QUEUE + 10 {
            rules.queue(Queued::Channel {
                channel: "feed.alarms".into(),
                data: n.to_string(),
            });
        }
        assert_eq!(rules.queue.len(), MAX_QUEUE);
        let Queued::Channel { data, .. } = &rules.queue[0] else {
            panic!("a channel event");
        };
        assert_eq!(data, "10");
        assert_eq!(rules.queue[0].pane(), None);
    }

    fn outcomes(app: &App) -> Vec<(String, Outcome)> {
        app.rules
            .runtime
            .log
            .iter()
            .map(|fired| (fired.rule.clone(), fired.outcome))
            .collect()
    }

    fn toast(app: &App) -> String {
        app.w
            .toast
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default()
    }

    fn wait_for_echo(app: &App, pane: PaneId, text: &str) {
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end {
            if app
                .any_pane(pane)
                .expect("pane")
                .session
                .visible_text()
                .contains(text)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("no echo of {text:?}");
    }

    #[test]
    fn an_output_rule_shows_a_notice_and_counts_a_hit() {
        let mut app = app();
        let pane = app.focused().id;
        set_rules(
            &mut app,
            vec![spec("errors", |s| s.message = "Build broke".into())],
        );
        finish(&mut app, pane, "make", "all fine\r\n", 0);
        assert!(outcomes(&app).is_empty());
        finish(&mut app, pane, "make", "error: x\r\n", 2);
        assert_eq!(toast(&app), "Rule “errors”: Build broke");
        assert_eq!(app.w.toast.as_ref().unwrap().action, Some(pane));
        assert_eq!(outcomes(&app), [("errors".to_owned(), Outcome::Shown)]);
        assert_eq!(app.rules.runtime.stats("errors").unwrap().hits, 1);
        // The cooldown holds it back in the same pane.
        finish(&mut app, pane, "make", "error: y\r\n", 2);
        assert_eq!(outcomes(&app)[1].1, Outcome::Cooldown);
        assert_eq!(app.rules.runtime.stats("errors").unwrap().hits, 1);
        // The log never holds output.
        assert!(!format!("{:?}", app.rules.runtime.log).contains("error: x"));
    }

    #[test]
    fn a_rule_out_of_scope_does_nothing() {
        let mut app = app();
        let pane = app.focused().id;
        set_rules(
            &mut app,
            vec![
                spec("web", |s| s.hosts = vec!["web-*".into()]),
                spec("ssh", |s| s.panes = "ssh".into()),
                spec("group", |s| s.groups = vec!["Prod".into()]),
                spec("local", |s| s.panes = "local".into()),
            ],
        );
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(outcomes(&app), [("local".to_owned(), Outcome::Shown)]);
    }

    #[test]
    fn an_estimated_block_fires_output_rules_but_not_exit_rules() {
        let mut app = app();
        let pane = app.focused().id;
        set_rules(
            &mut app,
            vec![
                spec("output", |_| {}),
                spec("failed", |s| s.exit = "!=0".into()),
            ],
        );
        let feed = |app: &mut App, text: &str| {
            feed_session(&app.any_pane(pane).expect("pane").session, text);
            let _ = app.update(Message::Term(pane, crate::TermEvent::Wakeup));
        };
        feed(&mut app, "admin@web-01:~$ ");
        app.deliver(&[pane], b"make", Origin::Typed(pane));
        app.deliver(&[pane], b"\r", Origin::Typed(pane));
        wait_for_echo(&app, pane, "make");
        feed(&mut app, "\r\nerror here\r\nadmin@web-01:~$ ");
        // The event loop's report of the guessed block, as `term_message` makes it.
        let block = blocks::lock(app.any_pane(pane).unwrap().session.blocks())
            .iter()
            .next()
            .cloned()
            .unwrap();
        assert!(block.estimated);
        let info = FinishedBlock {
            block,
            command: "make".into(),
            exit: None,
            duration: None,
        };
        let _ = app.update(Message::CommandFinished { pane, info });
        assert_eq!(outcomes(&app), [("output".to_owned(), Outcome::Shown)]);
    }

    fn suggest(app: &mut App) {
        set_rules(
            app,
            vec![spec("open", |s| {
                s.pattern = r"cannot open (\S+)".into();
                s.regex = true;
                s.action = "suggest".into();
                s.message.clear();
                s.command = "ls {{g1}}".into();
            })],
        );
    }

    #[test]
    fn suggest_types_the_quoted_command_without_enter() {
        let mut app = app();
        let pane = app.focused().id;
        suggest(&mut app);
        finish(&mut app, pane, "cat", "cannot open /var/x;rm\r\n", 1);
        assert_eq!(app.focused().line.line(), "ls '/var/x;rm'");
        assert!(app.w.pending_run.is_none());
        assert_eq!(outcomes(&app), [("open".to_owned(), Outcome::Inserted)]);
        wait_for_echo(&app, pane, "ls '/var/x;rm'");
        assert!(app.rules.runtime.log.len() == 1);
    }

    #[test]
    fn a_snippet_that_cannot_be_suggested_says_why() {
        let snippet = |name: &str, text: &str| crate::snippets::Snippet {
            name: name.into(),
            text: text.into(),
            ..crate::snippets::Snippet::default()
        };
        let rule = |name: &str| {
            spec("restart", |s| {
                s.pattern = r"unit (\S+) failed".into();
                s.regex = true;
                s.action = "suggest".into();
                s.message.clear();
                s.snippet = name.into();
            })
        };
        // Its own placeholder, a line break: a notice with the reason, nothing put in.
        for (text, why) in [
            (
                "systemctl restart {{service}}",
                "Unknown placeholder {{service}}",
            ),
            ("df -h\nfree -m", "The command must be one line."),
        ] {
            let mut app = app();
            let pane = app.focused().id;
            app.settings.snippets.list = vec![snippet("Restart unit", text)];
            set_rules(&mut app, vec![rule("Restart unit")]);
            finish(&mut app, pane, "make", "unit nginx failed\r\n", 1);
            assert_eq!(outcomes(&app), [("restart".to_owned(), Outcome::Refused)]);
            let shown = toast(&app);
            assert!(
                shown.starts_with("Rule “restart” built no command: ") && shown.contains(why),
                "{shown}"
            );
            assert_eq!(app.focused().line.line(), "", "{text}");
        }
        // A name typed in another case finds the snippet.
        let mut found = app();
        let pane = found.focused().id;
        found.settings.snippets.list = vec![snippet("Restart unit", "systemctl restart {{g1}}")];
        set_rules(&mut found, vec![rule("restart UNIT")]);
        finish(&mut found, pane, "make", "unit nginx failed\r\n", 1);
        assert_eq!(
            outcomes(&found),
            [("restart".to_owned(), Outcome::Inserted)]
        );
        assert_eq!(found.focused().line.line(), "systemctl restart 'nginx'");
        // A snippet deleted since: a notice, nothing put in.
        let mut gone = app();
        let pane = gone.focused().id;
        set_rules(&mut gone, vec![rule("Restart unit")]);
        finish(&mut gone, pane, "make", "unit nginx failed\r\n", 1);
        assert_eq!(outcomes(&gone), [("restart".to_owned(), Outcome::Gone)]);
        assert_eq!(
            toast(&gone),
            "Rule “restart”: the snippet “Restart unit” was not found."
        );
    }

    #[test]
    fn suggest_waits_for_an_empty_command_line() {
        let mut app = app();
        let pane = app.focused().id;
        suggest(&mut app);
        let session = &app.any_pane(pane).unwrap().session;
        feed_session(session, &command_output("cat", "cannot open /x\r\n", 1));
        feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        app.deliver(&[pane], b"abc", Origin::Typed(pane));
        for info in app.any_pane(pane).unwrap().session.take_finished() {
            let _ = app.update(Message::CommandFinished { pane, info });
        }
        assert_eq!(app.focused().line.line(), "abc");
        assert_eq!(outcomes(&app), [("open".to_owned(), Outcome::Busy)]);
        assert!(toast(&app).contains("busy"));
    }

    #[test]
    fn suggest_puts_in_nothing_for_a_value_that_starts_with_a_dash() {
        let mut app = app();
        let pane = app.focused().id;
        suggest(&mut app);
        // `ls '-oX'` would still be an option to ls: no command is built.
        finish(&mut app, pane, "cat", "cannot open -oX\r\n", 1);
        assert_eq!(app.focused().line.line(), "");
        assert!(app.w.pending_run.is_none());
        assert_eq!(outcomes(&app), [("open".to_owned(), Outcome::Refused)]);
        assert!(
            toast(&app).contains("starts with a dash"),
            "{}",
            toast(&app)
        );
        assert_eq!(app.w.toast.as_ref().unwrap().action, Some(pane));
    }

    #[test]
    fn suggest_never_reaches_the_other_panes_of_a_broadcast() {
        let mut app = app();
        let first = app.focused().id;
        app.split_focused(crate::pages::Axis::Horizontal);
        let second = app.focused().id;
        assert_ne!(first, second);
        app.set_ring(
            &[first, second],
            Some(crate::modules::broadcast::ring::Ring {
                id: crate::modules::broadcast::ring::RingId(1),
                whole: true,
            }),
        );
        suggest(&mut app);
        finish(&mut app, first, "cat", "cannot open /x\r\n", 1);
        assert_eq!(app.any_pane(first).unwrap().line.line(), "ls '/x'");
        assert_eq!(app.any_pane(second).unwrap().line.line(), "");
        // The pane is not the focused one: a hint says where the command went.
        assert!(toast(&app).contains("put a command into"));
    }

    fn run_rule(app: &mut App, command: &str) {
        set_rules(
            app,
            vec![spec("fix", |s| {
                s.action = "run".into();
                s.message.clear();
                s.command = command.into();
            })],
        );
    }

    #[test]
    fn run_asks_with_cancel_as_default_and_enter_cancels() {
        let mut app = app();
        let pane = app.focused().id;
        run_rule(&mut app, "uptime");
        finish(&mut app, pane, "make", "error\r\n", 1);
        let pending = app.w.pending_run.as_ref().expect("asks first");
        let ask = pending.warning.from_rule.as_ref().expect("from the rule");
        assert_eq!(
            (ask.rule.as_str(), ask.pane, ask.live),
            ("fix", pane, false)
        );
        assert_eq!(pending.targets, [pane]);
        assert_eq!(guard::send_label(pending), "Run");
        assert_eq!(
            guard::question(pending),
            "Rule “fix” wants to run this command:"
        );
        assert_eq!(
            app.w.confirm_focus,
            focus::Ring::starting_at(0),
            "Cancel has the focus"
        );
        let _ = app.update(crate::test_env::key_press(
            iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter),
            iced::keyboard::Modifiers::empty(),
            None,
        ));
        assert!(app.w.pending_run.is_none());
        assert_eq!(app.focused().line.line(), "");
        assert_eq!(
            outcomes(&app),
            [
                ("fix".to_owned(), Outcome::Asked),
                ("fix".to_owned(), Outcome::Declined)
            ]
        );
        assert_eq!(app.rules.runtime.stats("fix").unwrap().hits, 1);
    }

    #[test]
    fn run_after_approval_types_the_command_with_enter_into_that_pane_only() {
        let mut app = app();
        let pane = app.focused().id;
        app.split_focused(crate::pages::Axis::Horizontal);
        let other = app.focused().id;
        app.set_ring(
            &[pane, other],
            Some(crate::modules::broadcast::ring::Ring {
                id: crate::modules::broadcast::ring::RingId(1),
                whole: true,
            }),
        );
        run_rule(&mut app, "echo ran-$((6*7))");
        finish(&mut app, pane, "make", "error\r\n", 1);
        let ask = app
            .w
            .pending_run
            .as_ref()
            .unwrap()
            .warning
            .from_rule
            .clone()
            .unwrap();
        assert!(ask.broadcast);
        assert!(guard::rule_hints(&ask)
            .contains(&"Only this pane gets the command, never a broadcast.".to_owned()));
        assert_eq!(guard::rule_lines(&ask), [format!("Pane: #{pane}")]);
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none());
        wait_for_echo(&app, pane, "echo ran-$((6*7))");
        assert_eq!(app.any_pane(other).unwrap().line.line(), "");
        assert_eq!(outcomes(&app).last().unwrap().1, Outcome::Ran);
        assert_eq!(app.rules.runtime.stats("fix").unwrap().hits, 1);
    }

    #[test]
    fn run_on_a_live_pane_shows_the_live_badge_and_the_live_warning_follows() {
        let mut app = app();
        let pane = app.focused().id;
        app.focused_mut().live = true;
        app.focused_mut().host = Some("db-live-1".to_owned());
        run_rule(&mut app, "rm -rf /tmp/x");
        finish(&mut app, pane, "make", "error\r\n", 1);
        let ask = app
            .w
            .pending_run
            .as_ref()
            .unwrap()
            .warning
            .from_rule
            .clone()
            .unwrap();
        assert!(ask.live);
        assert!(guard::rule_hints(&ask).contains(&"This pane is a live host.".to_owned()));
        let _ = app.update(Message::Guard(guard::Msg::Run));
        // The live warning for the dangerous command comes on top.
        let second = app.w.pending_run.as_ref().expect("the live warning");
        assert!(second.warning.from_rule.is_none());
        assert_eq!(second.warning.hosts, ["db-live-1"]);
        assert_eq!(app.focused().line.line(), "", "nothing typed yet");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(app.focused().line.line(), "");
        assert!(app.w.pending_run.is_none());
        // The live warning's answer is the rule's: logged, and a cancel leaves no loop
        // protection entry behind (the user's next command is the user's).
        assert_eq!(
            outcomes(&app),
            [
                ("fix".to_owned(), Outcome::Asked),
                ("fix".to_owned(), Outcome::Declined)
            ]
        );
        assert_eq!(
            app.rules.runtime.caused_by(pane, None, Instant::now()),
            None
        );
    }

    #[test]
    fn an_approved_live_warning_after_a_rule_question_logs_the_run() {
        let mut app = app();
        let pane = app.focused().id;
        app.focused_mut().live = true;
        app.focused_mut().host = Some("db-live-1".to_owned());
        run_rule(&mut app, "rm -rf /tmp/x");
        finish(&mut app, pane, "make", "error\r\n", 1);
        let _ = app.update(Message::Guard(guard::Msg::Run));
        let second = app.w.pending_run.as_ref().expect("the live warning");
        assert_eq!(second.warning.after_rule.as_ref().unwrap().rule, "fix");
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none());
        wait_for_echo(&app, pane, "rm -rf /tmp/x");
        assert_eq!(
            outcomes(&app).last().unwrap(),
            &("fix".to_owned(), Outcome::Ran)
        );
        let caused = app.rules.runtime.caused_by(pane, None, Instant::now());
        assert_eq!(caused.map(|c| c.rule), Some("fix".to_owned()));
    }

    #[test]
    fn a_rule_question_runs_only_on_a_click_or_ctrl_enter() {
        use iced::keyboard::{key::Named, Key, Modifiers};
        let key = |app: &mut App, named: Named, modifiers: Modifiers| {
            let _ = app.update(crate::test_env::key_press(
                Key::Named(named),
                modifiers,
                None,
            ));
        };
        let open = |app: &mut App, pane: PaneId| {
            fresh(app);
            finish(app, pane, "make", "error\r\n", 1);
            let pending = app.w.pending_run.as_ref().expect("asks");
            // A view pass registers the buttons that take the focus.
            let _ = guard::confirm_dialog(pending, 1.0, None);
        };
        let mut app = app();
        let pane = app.focused().id;
        run_rule(&mut app, "uptime");
        // Tab never reaches Run: Tab + Enter and Tab + Space cancel.
        for second in [Named::Enter, Named::Space] {
            open(&mut app, pane);
            key(&mut app, Named::Tab, Modifiers::empty());
            assert_eq!(
                app.w.confirm_focus.shown(),
                Some(0),
                "Cancel keeps the focus"
            );
            assert_eq!(focus::slots(focus::Scope::RunConfirm).len(), 1);
            key(&mut app, second, Modifiers::empty());
            assert!(app.w.pending_run.is_none(), "{second:?}");
            assert_eq!(outcomes(&app).last().unwrap().1, Outcome::Declined);
            assert_eq!(app.focused().line.line(), "");
        }
        // Ctrl+Enter runs it.
        open(&mut app, pane);
        key(&mut app, Named::Enter, Modifiers::CTRL);
        assert!(app.w.pending_run.is_none());
        assert_eq!(outcomes(&app).last().unwrap().1, Outcome::Ran);
        wait_for_echo(&app, pane, "uptime");
    }

    #[test]
    fn one_rule_command_per_prompt() {
        let mut app = app();
        let pane = app.focused().id;
        let auto = |name: &str, command: &str| {
            let command = command.to_owned();
            spec(name, move |s| {
                s.action = "run".into();
                s.message.clear();
                s.command = command;
                s.automatic = true;
                s.cooldown = 30;
            })
        };
        set_rules(
            &mut app,
            vec![
                auto("first", "echo one"),
                auto("second", "echo two"),
                spec("hint", |s| {
                    s.action = "suggest".into();
                    s.message.clear();
                    s.command = "echo three".into();
                }),
            ],
        );
        app.settings.rules.automatic.enabled = true;
        app.settings.rules.automatic.allow = vec!["echo one".to_owned(), "echo two".to_owned()];
        finish(&mut app, pane, "make", "error\r\n", 1);
        // Only the first rule types; the others find the prompt taken.
        assert_eq!(app.rules.ran, [(pane, "echo one".to_owned())]);
        assert_eq!(
            outcomes(&app),
            [
                ("first".to_owned(), Outcome::RanAutomatically),
                ("second".to_owned(), Outcome::Busy),
                ("hint".to_owned(), Outcome::Busy)
            ]
        );
        wait_for_echo(&app, pane, "echo one");
        assert!(!app.focused().session.visible_text().contains("echo two"));
        // The next prompt frees the pane again.
        let mark = app.focused().rule_prompt_mark();
        assert!(app.rules.runtime.is_busy(pane, mark));
        finish(&mut app, pane, "echo", "one\r\n", 0);
        let mark = app.focused().rule_prompt_mark();
        assert!(mark.is_some());
        assert!(!app.rules.runtime.is_busy(pane, mark));
    }

    #[test]
    fn the_same_rule_does_not_fire_on_the_output_of_its_own_run() {
        let mut app = app();
        let pane = app.focused().id;
        set_rules(
            &mut app,
            vec![
                spec("fix", |s| {
                    s.action = "run".into();
                    s.message.clear();
                    s.command = "uptime".into();
                    s.cooldown = 1;
                }),
                spec("other", |s| s.cooldown = 1),
            ],
        );
        finish(&mut app, pane, "make", "error\r\n", 1);
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert_eq!(outcomes(&app).last().unwrap().1, Outcome::Ran);
        let before = outcomes(&app).len();
        std::thread::sleep(Duration::from_millis(1100));
        // The block the rule's command started: "fix" stays quiet, "other" fires.
        finish(&mut app, pane, "uptime", "error again\r\n", 1);
        let new: Vec<_> = outcomes(&app).split_off(before);
        assert_eq!(new, [("other".to_owned(), Outcome::Shown)]);
        assert!(app.w.pending_run.is_none());
    }

    /// A rule "auto" that may run `command` without asking, automatic on and `command` on the
    /// allow list.
    fn automatic(app: &mut App, command: &str) {
        set_rules(
            app,
            vec![spec("auto", |s| {
                s.action = "run".into();
                s.message.clear();
                s.command = command.into();
                s.automatic = true;
                s.cooldown = 30;
            })],
        );
        app.settings.rules.automatic.enabled = true;
        app.settings.rules.automatic.allow = vec![command.to_owned()];
    }

    /// Why the open question did not run the command without asking.
    fn asked_why(app: &App) -> Option<Why> {
        app.w
            .pending_run
            .as_ref()
            .expect("asks")
            .warning
            .from_rule
            .as_ref()
            .expect("from the rule")
            .why
    }

    /// Forgets cooldowns, limits and the block a rule caused (keeps the pause).
    fn fresh(app: &mut App) {
        let paused = app.rules.runtime.paused;
        app.rules.runtime = Runtime::default();
        app.rules.runtime.paused = paused;
    }

    #[test]
    fn automatic_runs_an_allowed_command_once_and_respects_the_cooldown() {
        let mut app = app();
        let pane = app.focused().id;
        automatic(&mut app, "echo auto-$((6*7))");
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert!(app.w.pending_run.is_none(), "no question");
        assert_eq!(app.rules.ran, [(pane, "echo auto-$((6*7))".to_owned())]);
        wait_for_echo(&app, pane, "echo auto-$((6*7))");
        assert_eq!(
            outcomes(&app),
            [("auto".to_owned(), Outcome::RanAutomatically)]
        );
        assert_eq!(app.rules.runtime.stats("auto").unwrap().hits, 1);
        assert!(toast(&app).contains("ran “echo auto-$((6*7))”"));
        // The block of its own command: the rule stays quiet.
        finish(&mut app, pane, "echo", "error 42\r\n", 0);
        assert_eq!(app.rules.ran.len(), 1);
        // The next error: the cooldown holds it back.
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(outcomes(&app).last().unwrap().1, Outcome::Cooldown);
        assert_eq!(app.rules.ran.len(), 1);
        assert!(app.w.pending_run.is_none());
    }

    #[test]
    fn automatic_never_runs_on_a_live_host() {
        type Variant = fn(&mut App);
        let variants: [(&str, Variant); 3] = [
            ("marked live", |app| app.focused_mut().live = true),
            ("live host name", |app| {
                app.focused_mut().host = Some("db-live-01".to_owned());
            }),
            ("prompt of a live host", |app| {
                let pane = app.focused_mut();
                feed_session(&pane.session, "\r\nroot@db-live-01:~# ");
                let term = pane.session.term.lock();
                pane.prompt.refresh(&term, pane.session.blocks());
            }),
        ];
        for (name, make_live) in variants {
            let mut app = app();
            let pane = app.focused().id;
            make_live(&mut app);
            assert!(app.guard_live(app.focused()), "{name}");
            automatic(&mut app, "uptime");
            finish(&mut app, pane, "make", "error\r\n", 1);
            assert!(app.rules.ran.is_empty(), "{name}");
            assert_eq!(asked_why(&app), Some(Why::Live), "{name}");
            assert_eq!(app.focused().line.line(), "", "{name}");
            let hints = guard::rule_hints(
                app.w
                    .pending_run
                    .as_ref()
                    .unwrap()
                    .warning
                    .from_rule
                    .as_ref()
                    .unwrap(),
            );
            assert!(
                hints.contains(&"Not run automatically: The pane is a live host.".to_owned()),
                "{name}"
            );
        }
    }

    #[test]
    fn automatic_never_runs_in_a_broadcast() {
        let mut app = app();
        let pane = app.focused().id;
        app.split_focused(crate::pages::Axis::Horizontal);
        let other = app.focused().id;
        app.set_ring(
            &[pane, other],
            Some(crate::modules::broadcast::ring::Ring {
                id: crate::modules::broadcast::ring::RingId(1),
                whole: true,
            }),
        );
        automatic(&mut app, "uptime");
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert!(app.rules.ran.is_empty());
        assert_eq!(asked_why(&app), Some(Why::Broadcast));
        assert_eq!(app.any_pane(pane).unwrap().line.line(), "");
        assert_eq!(app.any_pane(other).unwrap().line.line(), "");
    }

    #[test]
    fn automatic_never_runs_with_placeholders() {
        // Such a rule is switched off when it is read.
        let invalid = spec("auto", |s| {
            s.action = "run".into();
            s.message.clear();
            s.pattern = r"cannot open (\S+)".into();
            s.regex = true;
            s.command = "ls {{g1}}".into();
            s.automatic = true;
            s.cooldown = 30;
        });
        assert!(check::check(&invalid).is_err());
        // Built by hand, it still asks, even with the typed command on the allow list.
        let mut app = app();
        let pane = app.focused().id;
        set_rules(&mut app, Vec::new());
        finish(&mut app, pane, "true", "", 0);
        app.settings.rules.automatic.enabled = true;
        app.settings.rules.automatic.allow = vec!["ls '/x'".to_owned(), "ls /x".to_owned()];
        let rule = Rule {
            name: "auto".to_owned(),
            scope: crate::rules::engine::Scope {
                hosts: Vec::new(),
                groups: Vec::new(),
                panes: crate::rules::PaneKind::All,
            },
            trigger: Trigger::CommandEnd {
                exit: None,
                command: None,
            },
            action: Action::Run {
                command: "ls {{g1}}".to_owned(),
            },
            cooldown: Duration::from_secs(30),
            automatic: true,
        };
        let values = Values([("g1".to_owned(), "/x".to_owned())].into_iter().collect());
        let firing = Firing {
            pane: Some(pane),
            ..Firing::default()
        };
        assert_eq!(
            app.rule_run(&rule, "ls {{g1}}", &values, &firing),
            Outcome::Asked
        );
        assert!(app.rules.ran.is_empty());
        assert_eq!(asked_why(&app), Some(Why::Placeholders));
        assert_eq!(app.focused().line.line(), "");
    }

    #[test]
    fn automatic_needs_the_global_switch_and_stops_when_paused() {
        let mut app = app();
        let pane = app.focused().id;
        automatic(&mut app, "uptime");
        app.settings.rules.automatic.enabled = false;
        assert_eq!(app.automatic_pill(), None);
        assert!(!app.shortcut_applies(crate::keymap::Action::PauseAutomatic));
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(asked_why(&app), Some(Why::Off));
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        // Switched on: it runs.
        fresh(&mut app);
        app.settings.rules.automatic.enabled = true;
        assert_eq!(app.automatic_pill(), Some(false));
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(app.rules.ran.len(), 1);
        wait_for_echo(&app, pane, "uptime");
        // Paused with the shortcut: it asks.
        let _ = app.update(crate::test_env::key_press(
            iced::keyboard::Key::Character("Z".into()),
            iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::SHIFT,
            None,
        ));
        assert!(app.rules.runtime.paused);
        assert_eq!(app.automatic_pill(), Some(true));
        assert_eq!(toast(&app), "Automatic paused.");
        fresh(&mut app);
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(asked_why(&app), Some(Why::Paused));
        assert_eq!(app.rules.ran.len(), 1);
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        // The pill resumes it.
        let _ = app.update(Message::Title(crate::titlebar::Event::AutomaticPause));
        assert!(!app.rules.runtime.paused);
        assert_eq!(toast(&app), "Automatic resumed.");
        fresh(&mut app);
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(app.rules.ran.len(), 2);
        assert!(app.w.pending_run.is_none());
    }

    #[test]
    fn the_policy_can_forbid_automatic() {
        crate::policy::set_policy_for_test(crate::policy::Policy::denying(&["rules.auto"]));
        let mut app = app();
        let pane = app.focused().id;
        automatic(&mut app, "uptime");
        assert_eq!(app.automatic_pill(), None, "no pill");
        assert!(!app.shortcut_applies(crate::keymap::Action::PauseAutomatic));
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert!(app.rules.ran.is_empty());
        assert_eq!(asked_why(&app), Some(Why::Policy));
    }

    #[test]
    fn a_chain_of_automatic_runs_stops_at_depth_two() {
        let mut app = app();
        let pane = app.focused().id;
        let rule = |name: &str, pattern: &str, command: &str| {
            let (pattern, command) = (pattern.to_owned(), command.to_owned());
            spec(name, move |s| {
                s.pattern = pattern;
                s.action = "run".into();
                s.message.clear();
                s.command = command;
                s.automatic = true;
                s.cooldown = 30;
            })
        };
        set_rules(
            &mut app,
            vec![
                rule("first", "error-a", "echo step-b"),
                rule("second", "error-b", "echo step-c"),
                rule("third", "error-c", "echo step-d"),
            ],
        );
        app.settings.rules.automatic.enabled = true;
        app.settings.rules.automatic.allow = ["echo step-b", "echo step-c", "echo step-d"]
            .map(String::from)
            .to_vec();
        // The user's command (depth 0) and the block of the first rule's run (depth 1) may
        // still run alone; the block of the second rule's run asks.
        finish(&mut app, pane, "make", "error-a\r\n", 1);
        wait_for_echo(&app, pane, "echo step-b");
        finish(&mut app, pane, "echo", "error-b\r\n", 1);
        wait_for_echo(&app, pane, "echo step-c");
        assert_eq!(app.rules.ran.len(), 2);
        finish(&mut app, pane, "echo", "error-c\r\n", 1);
        assert_eq!(app.rules.ran.len(), 2);
        assert_eq!(asked_why(&app), Some(Why::Chain));
    }

    #[test]
    fn twenty_automatic_runs_pause_automatic() {
        let mut app = app();
        let pane = app.focused().id;
        automatic(&mut app, "uptime");
        let now = Instant::now();
        for other in 0..crate::rules::runtime::AUTO_GLOBAL_MAX {
            app.rules
                .runtime
                .auto_take("elsewhere", 1000 + other as PaneId, now);
        }
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert!(app.rules.ran.is_empty());
        assert_eq!(asked_why(&app), Some(Why::Budget));
        assert!(app.rules.runtime.paused);
        assert_eq!(app.automatic_pill(), Some(true));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("more than 20 automatic runs")));
    }

    #[test]
    fn the_shortcut_reaches_the_program_while_automatic_is_off() {
        let mut app = app();
        let pane = app.focused().id;
        assert!(!app.shortcut_applies(crate::keymap::Action::PauseAutomatic));
        let _ = app.update(crate::test_env::key_press(
            iced::keyboard::Key::Character("Z".into()),
            iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::SHIFT,
            None,
        ));
        assert!(!app.rules.runtime.paused);
        assert!(app.w.toast.is_none());
        let _ = pane;
    }

    #[test]
    fn marks_and_host_notes() {
        let mut app = app();
        let pane = app.focused().id;
        set_rules(
            &mut app,
            vec![
                spec("block", |s| {
                    s.action = "mark".into();
                    s.mark = "block".into();
                }),
                spec("tab", |s| {
                    s.action = "mark".into();
                    s.mark = "tab".into();
                }),
                spec("note", |s| s.action = "host_note".into()),
            ],
        );
        app.new_tab();
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(
            outcomes(&app),
            [
                ("block".to_owned(), Outcome::Shown),
                ("tab".to_owned(), Outcome::Shown),
                ("note".to_owned(), Outcome::Gone)
            ]
        );
        let (tab, p) = app.tab_and_pane(pane).unwrap();
        assert!(tab.bell, "the hidden tab is marked");
        let term = p.session.term.lock();
        assert_eq!(p.bookmarks.borrow_mut().infos(&term).len(), 1);
    }

    #[test]
    fn a_host_note_is_shown_for_the_pane_host() {
        let mut app = app();
        let pane = app.focused().id;
        app.focused_mut().host = Some("web-01".to_owned());
        let notes = crate::hosts::lists::Notes::new(&[crate::hosts::lists::HostNote {
            host: "web-01".to_owned(),
            text: "Backup at 2:00".to_owned(),
        }]);
        app.set_host_notes(&notes);
        set_rules(
            &mut app,
            vec![spec("note", |s| s.action = "host_note".into())],
        );
        finish(&mut app, pane, "make", "error\r\n", 1);
        assert_eq!(toast(&app), "Note for web-01: Backup at 2:00");
    }

    /// Host panes start `sh -c script` instead of ssh (no network in tests).
    fn open_host(app: &mut App, name: &str, script: &str) -> PaneId {
        app.launch_program = Some(crate::session::Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        ));
        let host = crate::hosts::Host {
            name: name.to_owned(),
            user: None,
            source: crate::hosts::SourceId::History,
            connect: crate::hosts::Connect::Ssh,
        };
        let _ = app.open_hosts(String::new(), vec![host], Some("admin".to_owned()));
        let _ = app.rules_flush();
        app.focused().id
    }

    /// Waits for the end of pane `id`'s process and reports it as the event stream would.
    fn ended(app: &mut App, id: PaneId) {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(code) = app.any_pane(id).and_then(|pane| pane.session.exit()) {
                let _ = app.update(Message::Term(id, crate::TermEvent::Exit(code)));
                return;
            }
            assert!(Instant::now() < end, "pane {id} did not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn connection_events_fire_for_opened_failed_closed() {
        let mut app = app();
        let connection = |name: &str, event: &str, hosts: &[&str]| {
            spec(name, |s| {
                s.trigger = "connection".into();
                s.event = event.into();
                s.pattern.clear();
                s.hosts = hosts.iter().map(|h| (*h).to_owned()).collect();
            })
        };
        set_rules(
            &mut app,
            vec![
                connection("opened", "opened", &[]),
                connection("failed", "failed", &["db*"]),
                connection("closed", "closed", &[]),
            ],
        );
        let db = open_host(&mut app, "db1", "exit 3");
        assert_eq!(outcomes(&app), [("opened".to_owned(), Outcome::Shown)]);
        ended(&mut app, db);
        assert_eq!(outcomes(&app)[1], ("failed".to_owned(), Outcome::Shown));
        assert!(toast(&app).contains("“failed”"));
        let web = open_host(&mut app, "web1", "exit 0");
        ended(&mut app, web);
        let names: Vec<String> = outcomes(&app).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["opened", "failed", "opened", "closed"]);
    }

    /// Answers every call with no actions.
    struct Quiet;

    impl crate::plugin::Caller for Quiet {
        fn call(
            &self,
            _: &str,
            _: Vec<u8>,
            _: Duration,
        ) -> Result<Vec<u8>, crate::plugin::CallError> {
            Ok(br#"{"actions":[]}"#.to_vec())
        }
    }

    #[test]
    fn a_channel_rule_calls_the_plugin_only_with_the_channel_it_may_read() {
        use crate::plugin::fixtures::installed_from;
        const FEED: &str = "api = 2\nname = \"feed\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"channel.publish\", \"status\"]\n\n[[channel]]\nname = \"alarms\"\ndescription = \"Open alarms\"\n";
        const READER: &str = "api = 2\nname = \"reader\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Rules.\"\nrights = [\"rule.events\", \"channel.read\"]\nreads = [\"feed.alarms\"]\n";
        const BLIND: &str = "api = 2\nname = \"blind\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Rules.\"\nrights = [\"rule.events\"]\n";
        let mut app = app();
        app.plugins = crate::plugin_app::Plugins::with(
            vec![
                installed_from(FEED),
                installed_from(READER),
                installed_from(BLIND),
            ],
            Arc::new(Quiet),
        );
        let channel = |name: &str, action: &str, plugin: &str| {
            spec(name, |s| {
                s.trigger = "channel".into();
                s.channel = "feed.alarms".into();
                s.pattern = "crit".into();
                s.action = action.into();
                s.plugin = plugin.into();
            })
        };
        let mut quiet = channel("quiet", "notice", "");
        quiet.pattern = "nothing like it".into();
        set_rules(
            &mut app,
            vec![
                channel("reader", "plugin", "reader"),
                channel("blind", "plugin", "blind"),
                quiet,
                channel("note", "notice", ""),
            ],
        );
        let answer = serde_json::json!({"actions": [{"publish": {"channel": "alarms", "data": {"level": "crit"}}}]});
        let _ = app.update(Message::Plugin(crate::plugin_app::Msg::Reply {
            plugin: "feed".to_owned(),
            load: app.plugins.generation,
            kind: crate::plugin_app::Kind::Status,
            pane: None,
            result: Ok(answer.to_string().into_bytes()),
        }));
        assert_eq!(
            outcomes(&app),
            [
                ("reader".to_owned(), Outcome::Sent),
                ("blind".to_owned(), Outcome::Refused),
                ("note".to_owned(), Outcome::Shown)
            ]
        );
        assert_eq!(toast(&app), "Rule “note”: Look");
    }

    #[test]
    fn automated_sends_into_a_shell_without_bracketed_paste_carry_no_tab_and_no_meta_bytes() {
        let mut app = app();
        let pane = app.focused().id;
        let session = &app.any_pane(pane).expect("pane").session;
        let _ = session.take_sent();
        // A tab would complete and join words: it goes as a space.
        app.deliver(&[pane], b"find . -\tname x", Origin::Snippet(pane, true));
        let sent = app.any_pane(pane).unwrap().session.take_sent();
        assert_eq!(sent, b"find . - name x\r");
        // Letters beyond ASCII would be read as Meta keys: nothing goes, a notice says why.
        app.deliver(
            &[pane],
            "grep 'Prüfung' x".as_bytes(),
            Origin::Snippet(pane, true),
        );
        assert!(app.any_pane(pane).unwrap().session.take_sent().is_empty());
        let toast = app.w.toast.as_ref().map(|toast| toast.text.clone());
        assert!(toast.is_some_and(|text| text.contains("bracketed paste")));
        // Text that waits in the command line (no Enter, one line) goes as it is: the user sees
        // it before pressing Enter.
        app.deliver(
            &[pane],
            "Prüfung\t".as_bytes(),
            Origin::Snippet(pane, false),
        );
        assert_eq!(
            app.any_pane(pane).unwrap().session.take_sent(),
            "Prüfung\t".as_bytes()
        );
        // With bracketed paste the shell takes the text as it is.
        feed_session(&app.any_pane(pane).unwrap().session, "\x1b[?2004h");
        app.deliver(
            &[pane],
            "grep 'Prüfung'\tx".as_bytes(),
            Origin::Snippet(pane, true),
        );
        assert_eq!(
            app.any_pane(pane).unwrap().session.take_sent(),
            "\x1b[200~grep 'Prüfung'\tx\x1b[201~\r".as_bytes()
        );
    }
}
