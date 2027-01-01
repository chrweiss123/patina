// SPDX-License-Identifier: GPL-3.0-or-later
//! The AI agent in the application: its sidebar panel, its messages, its requests, and the
//! approval of its commands (see `mod.rs` and `docs/ai-agent.md`).
//!
//! The panel opens from the AI chat (its header button) and the palette ("AI agent"). The
//! user chooses a folder (optional) and writes the task; "Start" lists the folder and sends
//! the task with the listing. The run then goes on by itself only as far as reading goes: the
//! files the model asks for are read and sent, within the limits. Proposed commands wait in the
//! step log: "Run…" opens the approval dialog (the confirmation of rule runs, `guard.rs`), and
//! its answer comes back through `rules_app::rule_answered` to [`App::agent_outcome`]. What an
//! approved command printed goes to the model only with "Send output to the agent".
//!
//! Stop cancels the request under way and every pending step, closes an open approval dialog
//! of the agent and ends the agent's command that still runs in the pane (`stop.rs`), with a
//! line in the step log. Patina never stops anything else in the pane.
//!
//! Opening and listing the folder and reading its files are blocking work (a folder on a slow
//! network share): they run on a thread, and their result comes back as a message
//! ([`Msg::Listed`], [`Msg::Read`]) of the run's request number, so a stopped run drops it.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::Task;

use super::draft_app::Source;
use super::folder::{Excerpt, Folder, Listing, Refused as FolderRefused};
use super::panic::Abort;
use super::session::{DraftKind, Why};
use super::tools_app::Way;
use super::{
    files_message, first_message, output_message, proposals, read_requests, stop, Output, Phase,
    Proposal, ProposalState, Reach, ReplyState, Run, Step, StepRef, Target, MAX_FILES,
    MAX_FILE_BYTES, MAX_INPUT_CHARS, MAX_OUTPUT_BYTES, MAX_PANES, MAX_ROUNDS, OUTPUT_LINES,
    SYSTEM_PROMPT,
};
use crate::blocks::FinishedBlock;
use crate::i18n::tr;
use crate::modules::ai::chat_app::{Event, Job, Route};
use crate::modules::ai::client::{self, AiError, Answer, ChatMessage, Role};
use crate::modules::ai::context;
use crate::modules::ai::exec;
use crate::modules::ai::gate::{self, Purpose, Refused};
use crate::modules::ai::hints::{Hint, Kind};
use crate::modules::ai::injection;
use crate::modules::ai::rights::{AgentReach, Rights};
use crate::modules::ai::toolcall;
use crate::modules::broadcast::ring::Origin;
use crate::rules::ask::Ask;
use crate::rules::runtime::Outcome;
use crate::rules::template::Part;
use crate::session::PaneId;
use crate::sidebar::{self, Panel};
use crate::{focus, guard, App, Message, Win};

/// Id of the task (and message) field.
pub const INPUT_FIELD: &str = "agent-input";
/// Id of the folder field.
pub(super) const FOLDER_FIELD: &str = "agent-folder";
/// Id of the scrollable of the step log.
pub(super) const SCROLL: &str = "agent-scroll";
/// Longest path or command shown in one line of the log, in characters.
const SHOWN_CHARS: usize = 60;

/// An action of a draft's text editor. Its pointer positions are floats, which only keeps the
/// message from being `Eq`; a position is never NaN, so equality is reflexive in practice.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorAction(pub iced::widget::text_editor::Action);

impl Eq for EditorAction {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Show the panel (the AI chat's button, the palette).
    Open,
    /// "AI assistance for this pane" (its context menu): the panel for this pane alone.
    OpenFor(PaneId),
    /// The rights chosen in the panel; `Autonomous` opens the warning first.
    Rights(Rights),
    /// The warning's answer: switch autonomous mode on (for this window's session, until the
    /// user ends it) or not.
    Autonomous(bool),
    Reach(Reach),
    /// Tick or untick a pane for [`Reach::Several`].
    Choose(PaneId, bool),
    /// "Put into input" (rights "Suggest"): the proposal at this step into its pane's input
    /// line, never with Enter.
    Suggest(usize),
    /// Run the next command that may run without the dialog, or send the outputs of those
    /// that ran (after one of them ended).
    Advance,
    /// Back to the AI chat.
    Chat,
    Folder(String),
    Input(String),
    /// Start a run with the task, or send the message to an idle one.
    Submit,
    /// Stop the run: the request under way and every pending step.
    Stop,
    /// Forget the run.
    NewRun,
    /// The panic button of the bar (the same as `ai.panic`).
    Panic,
    /// Hide the panic report.
    DismissReport,
    /// Open or close the card of the step (a command's output).
    Toggle(usize),
    /// Once a second while the agent is active: the bar's elapsed times move on.
    Tick,
    /// Open the approval dialog for the proposal at this step.
    Review(usize),
    Skip(usize),
    /// Send the output of the command at this step to the model.
    SendOutput(usize),
    /// An event of the window's agent request number `gen`.
    Reply {
        gen: u64,
        event: Event,
    },
    /// The folder of the run was opened and listed (on a thread) for request number `gen`.
    Listed {
        gen: u64,
        result: Result<(Folder, Listing), FolderRefused>,
    },
    /// The files the model asked for were read (on a thread) for request number `gen`.
    Read {
        gen: u64,
        files: Vec<(String, Result<Excerpt, FolderRefused>)>,
    },
    /// The grace after Stop sent `SIGTERM` to process group `group` in `pane` is over.
    Grace {
        pane: PaneId,
        group: u32,
    },
    /// The read command of the proposal at step `index` of run `run` ended on the invisible
    /// channel (on a thread).
    Exec {
        run: u64,
        index: usize,
        result: Result<exec::Output, exec::Failed>,
    },
    /// Ask the model of the session to draft a runbook or a host note (`draft_app.rs`).
    Document(Source, DraftKind),
    /// The draft with this number: edit its text, leave the editor, an action of the editor,
    /// change the host of a note, write it, throw it away.
    DraftEdit(u64),
    DraftDone(u64),
    DraftEditor(u64, EditorAction),
    DraftHost(u64, String),
    DraftSave(u64),
    DraftDiscard(u64),
    /// The answer to "Save this session to the case file?" (`end_app.rs`).
    KeepHistory(bool),
}

pub(super) fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Agent(message))
}

impl App {
    /// The panel was opened: the task field takes the keys.
    pub(crate) fn agent_opened(&mut self) -> Task<Message> {
        iced::widget::operation::focus(iced::widget::Id::from(INPUT_FIELD))
    }

    /// A key while the panel has the keyboard: with "Chosen panes" before a run, the arrow keys
    /// move through the list of panes (the text fields give up the keys) and Space or Enter
    /// ticks the pane; Escape leaves the list (and the sidebar, as in every panel).
    pub(crate) fn agent_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        // The warning before autonomous mode takes every key: Escape and Enter on the focused
        // button (Cancel at first) decide, Tab moves between the two buttons.
        if self.w.agent.confirm_autonomous {
            let cancel = panel_message(Msg::Autonomous(false));
            if matches!(key, Key::Named(Named::Escape)) {
                return Some(self.update_message(cancel));
            }
            let message = focus::card_key(
                &mut self.w.agent.focus,
                focus::Scope::Agent,
                key,
                modifiers,
                (Named::Enter, cancel),
            );
            let slots = focus::slots(focus::Scope::Agent);
            return Some(match message {
                Some(message) => self.update_message(message),
                None => match (
                    matches!(key, Key::Named(Named::Tab)),
                    self.w.agent.focus.current(),
                ) {
                    (true, Some(index)) => focus::move_task(&slots, index),
                    _ => Task::none(),
                },
            });
        }
        if let Some(task) = self.agent_shortcut(key, modifiers) {
            return Some(task);
        }
        if let Some(task) = self.agent_focus_key(key, modifiers) {
            return Some(task);
        }
        let state = &self.w.agent;
        let starting = state
            .run
            .as_ref()
            .is_none_or(|run| run.phase == Phase::Stopped);
        if !starting || state.reach != Reach::Several || modifiers.control() || modifiers.alt() {
            self.w.agent.choice_cursor = None;
            return None;
        }
        let rows: Vec<PaneId> = self.agent_window_panes().collect();
        let last = rows.len().checked_sub(1)?;
        let cursor = state.choice_cursor.map(|at| at.min(last));
        match key {
            Key::Named(Named::ArrowDown) => {
                self.w.agent.choice_cursor = Some(cursor.map_or(0, |at| (at + 1).min(last)));
            }
            Key::Named(Named::ArrowUp) => {
                self.w.agent.choice_cursor = Some(cursor.map_or(last, |at| at.saturating_sub(1)));
            }
            Key::Named(Named::Space | Named::Enter) => {
                let pane = rows[cursor?];
                let on = !self.w.agent.chosen.contains(&pane);
                return Some(self.agent_message(Msg::Choose(pane, on)));
            }
            Key::Named(Named::Escape) => {
                self.w.agent.choice_cursor = None;
                return None;
            }
            _ => return None,
        }
        Some(focus::release_text())
    }

    /// Alt+R, Alt+E and Alt+D answer the first command that waits for the user: run (the
    /// approval dialog opens), edit (into the input line of its pane), deny.
    fn agent_shortcut(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        if !modifiers.alt() || modifiers.control() || modifiers.shift() || modifiers.logo() {
            return None;
        }
        let Key::Character(letter) = key else {
            return None;
        };
        let letter = letter.to_lowercase();
        let run = self.w.agent.run.as_ref()?;
        let step = run
            .steps
            .iter()
            .enumerate()
            .find_map(|(index, step)| match step {
                Step::Proposal(p) if p.state == ProposalState::Open && p.verdict.is_ok() => {
                    Some(index)
                }
                _ => None,
            })?;
        let message = match letter.as_str() {
            "r" if self.agent_rights() >= Rights::Confirm => Msg::Review(step),
            "e" if self.agent_rights() >= Rights::Suggest => Msg::Suggest(step),
            "d" => Msg::Skip(step),
            _ => return None,
        };
        Some(self.agent_message(message))
    }

    /// Tab moves the keyboard focus over the panel's buttons; Enter and Space press the focused
    /// one, the arrow keys step a value (the rights). A text field keeps its own keys.
    fn agent_focus_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let slots = focus::slots(focus::Scope::Agent);
        let ring = &mut self.w.agent.focus;
        let on_button = ring
            .shown()
            .and_then(|index| slots.get(index))
            .is_some_and(|slot| slot.kind != focus::Kind::Text);
        if matches!(key, Key::Named(Named::Escape)) {
            ring.reset();
            return None;
        }
        if !on_button && !matches!(key, Key::Named(Named::Tab)) {
            return None;
        }
        match ring.key(key, modifiers, &slots) {
            focus::Effect::Moved => {
                let index = ring.current()?;
                Some(focus::move_task(&slots, index))
            }
            focus::Effect::Press(index) | focus::Effect::Choose(index) => {
                let message = focus::press::<Message>(focus::Scope::Agent, index)?;
                Some(self.update_message(message))
            }
            focus::Effect::Adjust(index, delta) => {
                let message = focus::adjust::<Message>(focus::Scope::Agent, index, delta)?;
                Some(self.update_message(message))
            }
            focus::Effect::Ignored => None,
        }
    }

    /// Shows the panel (without closing it when it is open); the folder field starts with the
    /// focused pane's directory when the pane is on this computer.
    fn agent_show(&mut self) -> Task<Message> {
        if self.w.agent.folder.is_empty() && self.w.agent.run.is_none() {
            let pane = self.focused();
            if pane.host.is_none() && pane.foreground_connection().is_none() {
                if let Some(dir) = pane.session.working_directory() {
                    self.w.agent.folder = dir.to_string_lossy().into_owned();
                }
            }
        }
        if self.w.sidebar.shows(Panel::Agent) {
            self.w.sidebar.focused = true;
            self.w.input_line_focused = false;
            return self.agent_opened();
        }
        self.toggle_sidebar(Panel::Agent)
    }

    pub(crate) fn agent_message(&mut self, message: Msg) -> Task<Message> {
        if !self.ai_enabled() {
            return Task::none();
        }
        match message {
            Msg::Open => {
                // Only the context menu names a pane; opened otherwise, "This pane" is the
                // focused one again (no pane of an earlier context menu).
                let state = &mut self.w.agent;
                if state
                    .run
                    .as_ref()
                    .is_none_or(|run| run.phase == Phase::Stopped)
                {
                    state.target = None;
                    state.reach = match self.settings.agent.reach {
                        AgentReach::One => Reach::One,
                        AgentReach::All => Reach::All,
                    };
                }
                return self.agent_show();
            }
            Msg::OpenFor(pane) => {
                let state = &mut self.w.agent;
                if state
                    .run
                    .as_ref()
                    .is_none_or(|run| run.phase == Phase::Stopped)
                {
                    state.reach = Reach::One;
                    state.target = Some(pane);
                }
                return self.agent_show();
            }
            Msg::Rights(rights) => {
                if rights == Rights::Autonomous && !self.settings.agent.autonomous {
                    self.w.agent.notice = Some(
                        tr("Autonomous mode is switched off in Settings → AI assistant.")
                            .to_owned(),
                    );
                    return Task::none();
                }
                let state = &mut self.w.agent;
                state.confirm_autonomous = rights == Rights::Autonomous;
                state.focus = focus::Ring::starting_at(0);
                if rights != Rights::Autonomous {
                    state.rights = rights;
                    state.autonomous_since = None;
                }
                return self.agent_advance();
            }
            Msg::Autonomous(on) => {
                let forbidden = self.agent_forbidden();
                let state = &mut self.w.agent;
                let allowed = !forbidden.contains(&Rights::Autonomous);
                if on && state.confirm_autonomous && allowed {
                    state.rights = Rights::Autonomous;
                    state.autonomous_since = Some(std::time::SystemTime::now());
                    if let Some(run) = state.run.as_mut() {
                        run.steps.push(Step::Note(
                            crate::modules::ai::t("autonomous-mode-is-on").to_owned(),
                        ));
                    }
                }
                state.confirm_autonomous = false;
                return self.agent_advance();
            }
            Msg::Reach(reach) => {
                let focused = self.focused().id;
                let state = &mut self.w.agent;
                state.reach = reach;
                if reach == Reach::Several && state.chosen.is_empty() {
                    state.chosen.push(focused);
                }
            }
            Msg::Choose(pane, on) => {
                let chosen = &mut self.w.agent.chosen;
                chosen.retain(|id| *id != pane);
                if on && chosen.len() < MAX_PANES {
                    chosen.push(pane);
                }
            }
            Msg::Suggest(index) => return self.agent_suggest(index),
            Msg::Advance => return self.agent_advance(),
            Msg::Chat => {
                if !self.w.sidebar.shows(Panel::Ai) {
                    return self.toggle_sidebar(Panel::Ai);
                }
            }
            Msg::Folder(path) => {
                self.w.agent.folder = path.chars().take(MAX_INPUT_CHARS).collect();
            }
            Msg::Input(value) => {
                self.w.agent.input = value.chars().take(MAX_INPUT_CHARS).collect();
            }
            Msg::Submit => return self.agent_submit(),
            Msg::Stop => return self.agent_stop(),
            Msg::NewRun => {
                // The session ends (it stops first); its history is handled by the setting.
                let task = self.agent_end_session(Why::NewRun);
                let stop = self.agent_stop();
                self.w.agent.run = None;
                self.w.agent.notice = None;
                return Task::batch([task, stop]);
            }
            Msg::Panic => return self.agent_panic(),
            Msg::DismissReport => self.w.agent.panic = None,
            Msg::Toggle(step) => {
                let open = &mut self.w.agent.expanded;
                if !open.remove(&step) {
                    open.insert(step);
                }
            }
            Msg::Tick => {}
            Msg::Review(index) => self.agent_review(index),
            Msg::Skip(index) => {
                if let Some(proposal) = self
                    .w
                    .agent
                    .run
                    .as_mut()
                    .and_then(|run| run.proposal_mut(index))
                    .filter(|proposal| proposal.state == ProposalState::Open)
                {
                    proposal.state = ProposalState::Skipped;
                }
                return self.agent_advance();
            }
            Msg::SendOutput(index) => return self.agent_send_output(index),
            Msg::Reply { gen, event } => return self.agent_event(gen, event),
            Msg::Listed { gen, result } => return self.agent_listed(gen, Some(result)),
            Msg::Read { gen, files } => return self.agent_files_read(gen, files),
            Msg::Grace { pane, group } => self.agent_grace(pane, group),
            Msg::Exec { run, index, result } => return self.agent_exec_done(run, index, result),
            Msg::Document(source, kind) => return self.agent_document(source, kind),
            Msg::KeepHistory(save) => return self.agent_offer_answer(save),
            message @ (Msg::DraftEdit(_)
            | Msg::DraftDone(_)
            | Msg::DraftEditor(..)
            | Msg::DraftHost(..)
            | Msg::DraftSave(_)
            | Msg::DraftDiscard(_)) => return self.agent_draft_message(message),
        }
        Task::none()
    }

    /// Starts a run with the task, or sends the message to an idle run.
    fn agent_submit(&mut self) -> Task<Message> {
        let input = self.w.agent.input.trim().to_owned();
        if input.is_empty() {
            return Task::none();
        }
        match self.w.agent.run.as_ref().map(|run| run.phase) {
            Some(Phase::Waiting) => Task::none(),
            Some(Phase::Idle) => {
                let Some(run) = self.w.agent.run.as_mut() else {
                    return Task::none();
                };
                run.steps.push(Step::Message(input.clone()));
                run.push_user(input);
                self.w.agent.input.clear();
                self.agent_send()
            }
            Some(Phase::Stopped) | None => self.agent_start(input),
        }
    }

    /// Why no run can start now, if none can.
    pub(super) fn agent_blocked(&self) -> Option<String> {
        if let Some(why) = self.ai.not_ready() {
            return Some(why.to_owned());
        }
        if !crate::rights_app::ai_agent_allowed() {
            return Some(Refused::AgentPolicy.message());
        }
        let provider = self.ai_provider(&self.w.ai)?;
        provider.model.is_empty().then(|| {
            crate::modules::ai::t("choose-a-model-for-this-provider-in-settings").to_owned()
        })
    }

    /// Starts a run; with a folder, the folder is opened and listed on a thread first
    /// ([`App::agent_listed`]), and the task stays in the field until that worked.
    fn agent_start(&mut self, task: String) -> Task<Message> {
        if let Some(why) = self.agent_blocked() {
            self.w.agent.notice = Some(why);
            return Task::none();
        }
        let Some(provider) = self.ai_provider(&self.w.ai).cloned() else {
            return Task::none();
        };
        let path = self.w.agent.folder.trim().to_owned();
        let targets = self.agent_targets();
        if targets.is_empty() {
            self.w.agent.notice =
                Some(crate::modules::ai::t("choose-at-least-one-pane").to_owned());
            return Task::none();
        }
        // A session that is still in memory (stopped, not ended) ends with the new run.
        let ended = self.agent_end_session(Why::NewRun);
        let state = &mut self.w.agent;
        let id = state.next_run;
        state.next_run += 1;
        state.notice = None;
        state.run = Some(Run {
            id,
            task,
            folder: None,
            targets,
            provider: provider.id.clone(),
            provider_label: provider.label(),
            messages: vec![ChatMessage {
                role: Role::System,
                content: SYSTEM_PROMPT.to_owned(),
            }],
            steps: Vec::new(),
            phase: Phase::Waiting,
            rounds: 0,
            files_read: 0,
            file_bytes: 0,
            sent: 0,
            received: 0,
            suspect: false,
            levels: Vec::new(),
            hints: Default::default(),
            watched: Default::default(),
            unclassified: false,
            case_entries: 0,
            ran: Vec::new(),
            results_waiting: false,
            started: Default::default(),
            drafts_made: 0,
            ended: None,
        });
        state.panic = None;
        if path.is_empty() {
            return Task::batch([ended, self.agent_listed(self.w.agent.gen, None)]);
        }
        self.w.agent.gen += 1;
        let gen = self.w.agent.gen;
        let guard = self.agent_guard();
        let listed = self.agent_io(move || Msg::Listed {
            gen,
            result: Folder::open_with(&path, &guard).map(|folder| {
                let listing = folder.list();
                (folder, listing)
            }),
        });
        Task::batch([ended, listed])
    }

    /// The panes a run starting now works in (see [`Reach`]), at most [`MAX_PANES`].
    fn agent_targets(&self) -> Vec<Target> {
        let state = &self.w.agent;
        let focused = self.focused().id;
        let ids: Vec<PaneId> = match state.reach {
            Reach::One => vec![state
                .target
                .filter(|id| self.pane_by_id(*id).is_some())
                .unwrap_or(focused)],
            Reach::Several => state.chosen.clone(),
            Reach::All => std::iter::once(focused)
                .chain(self.agent_window_panes().filter(|id| *id != focused))
                .collect(),
        };
        ids.into_iter()
            .filter_map(|id| self.pane_by_id(id))
            .take(MAX_PANES)
            .map(|pane| Target {
                pane: pane.id,
                label: Self::pane_label(pane),
                remote: pane.host.is_some() || pane.foreground_connection().is_some(),
            })
            .collect()
    }

    /// The panes of this window, tab by tab.
    fn agent_window_panes(&self) -> impl Iterator<Item = PaneId> + '_ {
        self.w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane.id))
    }

    /// The rights in force now (the chosen ones as far as the policy allows).
    pub(crate) fn agent_rights(&self) -> Rights {
        self.w.agent.rights_now(&self.agent_forbidden())
    }

    /// The levels that cannot be chosen: those the policy closes, and "Autonomous" while the
    /// setting does not offer it.
    pub(crate) fn agent_forbidden(&self) -> Vec<Rights> {
        let mut forbidden = crate::rights_app::agent_forbidden();
        if !self.settings.agent.autonomous && !forbidden.contains(&Rights::Autonomous) {
            forbidden.push(Rights::Autonomous);
        }
        forbidden
    }

    /// Runs blocking folder work on a thread; the message it makes comes back to the window.
    pub(super) fn agent_io(
        &mut self,
        work: impl FnOnce() -> Msg + Send + 'static,
    ) -> Task<Message> {
        let key = self.w.key;
        let job: Job =
            Box::new(move |emit| emit(Message::For(key, Box::new(panel_message(work())))));
        #[cfg(not(test))]
        return self.ai_job(job);
        // Tests: the work waits for the test to run it.
        #[cfg(test)]
        {
            self.ai.agent_io.push(job);
            Task::none()
        }
    }

    /// The folder of the starting run was listed (`None`: no folder was chosen): the first
    /// message goes out, or the run is dropped when the folder cannot be read.
    fn agent_listed(
        &mut self,
        gen: u64,
        result: Option<Result<(Folder, Listing), FolderRefused>>,
    ) -> Task<Message> {
        let forbidden = self.agent_forbidden();
        let state = &mut self.w.agent;
        if gen != state.gen {
            return Task::none();
        }
        let Some(run) = state
            .run
            .as_mut()
            .filter(|run| run.phase == Phase::Waiting && run.rounds == 0 && run.steps.is_empty())
        else {
            return Task::none();
        };
        let folder = match result {
            None => None,
            Some(Ok(listed)) => Some(listed),
            Some(Err(refused)) => {
                state.run = None;
                state.notice = Some(refused.message());
                return Task::none();
            }
        };
        if let Some((_, listing)) = &folder {
            run.steps.push(Step::Listed {
                files: listing.files.len(),
                cut: listing.cut,
            });
        }
        let rights = state.rights_now(&forbidden);
        let Some(run) = state.run.as_mut() else {
            return Task::none();
        };
        let first = first_message(
            &run.task,
            &run.targets,
            rights,
            folder
                .as_ref()
                .map(|(folder, listing)| (folder.path(), listing)),
        );
        run.push_user(first);
        run.folder = folder.map(|(folder, _)| folder);
        run.phase = Phase::Idle;
        state.input.clear();
        self.agent_send()
    }

    /// Sends the run's conversation as the next request (through the gate).
    pub(super) fn agent_send(&mut self) -> Task<Message> {
        let key = self.w.key;
        let hints_on = self.settings.agent.hints;
        let state = &mut self.w.agent;
        let Some(run) = state.run.as_mut() else {
            return Task::none();
        };
        if run.rounds >= MAX_ROUNDS {
            run.steps.push(Step::Note(crate::modules::ai::ta(
                "the-agent-reached-its-limit-of-count-requests",
                &[("count", &MAX_ROUNDS.to_string())],
            )));
            run.phase = Phase::Stopped;
            state.end_autonomous();
            return Task::none();
        }
        // Events since the last request ride along (a message of its own, never a request).
        if let Some(events) = run.hints.take(Instant::now()) {
            if hints_on {
                run.steps.push(Step::Hint(events.clone()));
                run.push_user(events);
            }
        }
        run.results_waiting = false;
        let bytes = context::size(&run.messages);
        if bytes > context::MAX_REQUEST_BYTES {
            run.steps.push(Step::Note(
                crate::modules::ai::t("the-conversation-is-too-long-start-a-new-run").to_owned(),
            ));
            run.phase = Phase::Stopped;
            state.end_autonomous();
            return Task::none();
        }
        let messages = run.messages.clone();
        let provider_id = run.provider.clone();
        let Some(provider) = self.ai.config.provider(&provider_id).cloned() else {
            if let Some(run) = self.w.agent.run.as_mut() {
                run.steps
                    .push(Step::Note(Refused::UnknownProvider.message()));
                run.phase = Phase::Idle;
            }
            return Task::none();
        };
        let gen = self.w.agent.gen + 1;
        let route: Route = Arc::new(move |event| {
            Message::For(key, Box::new(panel_message(Msg::Reply { gen, event })))
        });
        // The level of the run's pane; the folder's listing and files are unclassified, so a
        // run with a folder counts as the highest level.
        let with_folder = self
            .w
            .agent
            .run
            .as_ref()
            .is_some_and(|run| run.folder.is_some());
        let level = self.w.agent.run.as_ref().and_then(|run| {
            if run.folder.is_some() || run.unclassified {
                return None;
            }
            let panes: Vec<PaneId> = run.targets.iter().map(|target| target.pane).collect();
            self.ai_level_of_panes(
                &self.ai_level_rules(),
                &panes,
                run.levels.iter().map(Option::as_deref),
            )
        });
        let request = gate::Request {
            provider,
            purpose: Purpose::Agent,
            messages,
            level,
        };
        let result = self.ai_request(request, route);
        let state = &mut self.w.agent;
        let Some(run) = state.run.as_mut() else {
            return Task::none();
        };
        match result {
            Err(refused) => {
                let mut note = refused.message();
                if with_folder && matches!(refused, Refused::Level { .. }) {
                    note.push(' ');
                    note.push_str(crate::modules::ai::t("the-files-of-the-chosen-folder-are"));
                }
                run.steps.push(Step::Note(note));
                run.phase = Phase::Idle;
                Task::none()
            }
            Ok((task, cancel)) => {
                state.gen = gen;
                state.cancel = Some(cancel);
                run.rounds += 1;
                run.sent += bytes;
                run.steps.push(Step::Sent { bytes });
                run.steps.push(Step::Reply {
                    text: String::new(),
                    state: ReplyState::Streaming,
                });
                run.phase = Phase::Waiting;
                Task::batch([
                    task,
                    iced::widget::operation::snap_to_end(iced::widget::Id::from(SCROLL)),
                ])
            }
        }
    }

    fn agent_event(&mut self, gen: u64, event: Event) -> Task<Message> {
        let forbidden = self.agent_forbidden();
        let state = &mut self.w.agent;
        if gen != state.gen {
            return Task::none();
        }
        let Some(run) = state.run.as_mut().filter(|run| run.phase == Phase::Waiting) else {
            return Task::none();
        };
        let Some(Step::Reply { text, state: reply }) = run.steps.last_mut() else {
            return Task::none();
        };
        let result = match event {
            Event::Text(piece) => {
                if text.len() + piece.len() <= client::MAX_TEXT {
                    text.push_str(&piece);
                }
                return Task::none();
            }
            Event::Finished(result) => result,
        };
        state.cancel = None;
        let (answer, cut) = match result {
            Ok(Answer::Text { text: answer, cut }) => (answer, cut),
            Ok(Answer::Models(_) | Answer::Embeddings(_)) => {
                *reply = ReplyState::Failed(AiError::BadReply.message());
                run.phase = Phase::Idle;
                return Task::none();
            }
            Err(AiError::Cancelled) => {
                *reply = ReplyState::Cancelled;
                run.phase = Phase::Idle;
                return Task::none();
            }
            Err(error) => {
                *reply = ReplyState::Failed(error.message());
                run.phase = Phase::Idle;
                return Task::none();
            }
        };
        text.clone_from(&answer);
        *reply = ReplyState::Done;
        run.received += answer.len();
        run.messages.push(ChatMessage {
            role: Role::Assistant,
            content: answer.clone(),
        });
        if cut {
            run.steps.push(Step::Note(
                crate::modules::ai::t("the-answer-was-too-long-and-is-cut-off").to_owned(),
            ));
        }
        let calls = toolcall::parse(&answer, run.targets.len());
        if !calls.is_empty() {
            // Tool calls take precedence: shell blocks of the same answer are not proposals.
            let read_only = state.rights_now(&forbidden) == Rights::Read;
            let calls = if read_only {
                calls
                    .into_iter()
                    .map(|call| match call {
                        Ok(toolcall::Call::Run { .. } | toolcall::Call::ReadFile { .. }) => Err(
                            crate::modules::ai::t("the-agent-proposed-commands-with-the-rights")
                                .to_owned(),
                        ),
                        other => other,
                    })
                    .collect()
            } else {
                calls
            };
            return Task::batch([
                iced::widget::operation::snap_to_end(iced::widget::Id::from(SCROLL)),
                self.agent_tools(calls),
            ]);
        }
        let found = proposals(&answer, run.targets.len());
        let read_only = state.rights_now(&forbidden) == Rights::Read;
        let Some(run) = state.run.as_mut() else {
            return Task::none();
        };
        if read_only && !found.is_empty() {
            run.steps.push(Step::Note(
                crate::modules::ai::t("the-agent-proposed-commands-with-the-rights").to_owned(),
            ));
        } else {
            run.steps.extend(found.into_iter().map(Step::Proposal));
        }
        run.phase = Phase::Idle;
        let reads = read_requests(&answer);
        if reads.is_empty() {
            return Task::batch([
                iced::widget::operation::snap_to_end(iced::widget::Id::from(SCROLL)),
                self.agent_advance(),
            ]);
        }
        self.agent_read(reads)
    }

    /// Reads the files the model asked for on a thread ([`App::agent_files_read`]); without a
    /// folder each gets its refusal right away.
    fn agent_read(&mut self, paths: Vec<String>) -> Task<Message> {
        let Some(run) = self.w.agent.run.as_mut() else {
            return Task::none();
        };
        let Some(folder) = run.folder.clone() else {
            let files = paths
                .into_iter()
                .map(|path| (path, Err(FolderRefused::NoFolder)))
                .collect();
            return self.agent_files_read(self.w.agent.gen, files);
        };
        run.phase = Phase::Waiting;
        self.w.agent.gen += 1;
        let gen = self.w.agent.gen;
        self.agent_io(move || Msg::Read {
            gen,
            files: paths
                .into_iter()
                .map(|path| {
                    let result = folder.read(&path);
                    (path, result)
                })
                .collect(),
        })
    }

    /// The files of a round were read: within the limits they are added to the conversation,
    /// each gets its step, and the next request goes out.
    fn agent_files_read(
        &mut self,
        gen: u64,
        read: Vec<(String, Result<Excerpt, FolderRefused>)>,
    ) -> Task<Message> {
        let state = &mut self.w.agent;
        if gen != state.gen {
            return Task::none();
        }
        let Some(run) = state.run.as_mut().filter(|run| run.phase != Phase::Stopped) else {
            return Task::none();
        };
        let mut files = Vec::new();
        let mut suspicious = Vec::new();
        for (path, result) in read {
            let result = match result {
                Err(FolderRefused::NoFolder) if run.folder.is_none() => {
                    Err(crate::modules::ai::t("no-folder-was-chosen").to_owned())
                }
                _ if run.files_read >= MAX_FILES => Err(crate::modules::ai::ta(
                    "the-agent-reached-its-limit-of-count-files",
                    &[("count", &MAX_FILES.to_string())],
                )),
                Err(refused) => Err(refused.message()),
                Ok(excerpt) if run.file_bytes + excerpt.text.len() > MAX_FILE_BYTES => Err(
                    crate::modules::ai::t("the-agent-reached-its-limit-of-bytes-sent").to_owned(),
                ),
                Ok(excerpt) => {
                    run.files_read += 1;
                    run.file_bytes += excerpt.text.len();
                    if injection::suspicious(&excerpt.text) {
                        suspicious.push(path.clone());
                    }
                    Ok(excerpt)
                }
            };
            run.steps.push(Step::Read {
                path: path.clone(),
                result: result
                    .as_ref()
                    .map(|excerpt| (excerpt.text.len(), excerpt.size))
                    .map_err(Clone::clone),
            });
            files.push((path, result));
        }
        run.push_user(files_message(&files));
        for path in suspicious {
            run.suspect = true;
            run.steps.push(Step::Note(injection_note(&path)));
        }
        run.phase = Phase::Idle;
        self.agent_send()
    }

    /// Stops the run: the request under way, every pending step, an open approval dialog of
    /// the agent, and the agent's command that still runs in the pane ([`App::agent_end`]).
    pub(crate) fn agent_stop(&mut self) -> Task<Message> {
        self.agent_stop_inner().0
    }

    /// [`App::agent_stop`], and the commands that still ran and how each was ended.
    pub(super) fn agent_stop_inner(&mut self) -> (Task<Message>, Vec<(String, Abort)>) {
        // The processes of the invisible channel end at once.
        self.agent_cancel_exec();
        let mut aborted: Vec<(String, Abort)> = Vec::new();
        let state = &mut self.w.agent;
        state.end_autonomous();
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        // Whatever the cancelled request still sends is dropped.
        state.gen += 1;
        // The run that stops now: the commands that were written and have not ended yet, with
        // their panes.
        let mut stopping = None;
        if let Some(run) = state.run.as_mut() {
            let mut running = Vec::new();
            for step in &mut run.steps {
                match step {
                    Step::Reply {
                        state: reply @ ReplyState::Streaming,
                        ..
                    } => *reply = ReplyState::Cancelled,
                    Step::Proposal(proposal) => match proposal.state {
                        ProposalState::Open | ProposalState::Asked => {
                            proposal.state = ProposalState::Cancelled;
                        }
                        ProposalState::Executing => {
                            proposal.state = ProposalState::Cancelled;
                            aborted.push((proposal.command.clone(), Abort::Killed));
                        }
                        ProposalState::Ran { output: None } => {
                            if let Some(target) = run.targets.get(proposal.target) {
                                running.push((
                                    target.pane,
                                    target.remote,
                                    proposal.command.clone(),
                                    proposal.block,
                                ));
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            if run.phase != Phase::Stopped {
                run.phase = Phase::Stopped;
                stopping = Some(running);
            }
        }
        let mut tasks = Vec::new();
        if let Some(running) = stopping {
            let mut notes = Vec::new();
            for (pane, remote, command, block) in running {
                let (note, grace, how) = self.agent_end(pane, remote, &command, block);
                aborted.push((command, how));
                tasks.push(grace);
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
            if notes.is_empty() {
                notes.push(tr("Stopped.").to_owned());
            }
            if let Some(run) = self.w.agent.run.as_mut() {
                run.steps.extend(notes.into_iter().map(Step::Note));
            }
        }
        let task = Task::batch(tasks);
        let agent_asks = self.w.pending_run.as_ref().is_some_and(|pending| {
            let warning = &pending.warning;
            warning
                .from_rule
                .iter()
                .chain(&warning.after_rule)
                .any(|ask| ask.agent.is_some())
        });
        if agent_asks {
            self.w.pending_run = None;
        }
        (task, aborted)
    }

    /// Ends the agent's `command` that still runs in `pane` (see `stop.rs`): the line for the
    /// step log, and the task that sends `SIGKILL` after the grace. Only while `block`, the
    /// block the shell marked for it, is still open: without marks its end is never seen, and
    /// what runs may be the user's.
    fn agent_end(
        &mut self,
        pane: PaneId,
        remote: bool,
        command: &str,
        block: Option<crate::blocks::BlockId>,
    ) -> (String, Task<Message>, Abort) {
        let stopped = || (tr("Stopped.").to_owned(), Task::none(), Abort::Left);
        let Some(found) = self.any_pane(pane).filter(|p| p.status.is_running()) else {
            return stopped();
        };
        let Some(block) = block else {
            return (
                crate::modules::ai::t("stopped-the-shell-in-this-pane-does-not-mark").to_owned(),
                Task::none(),
                Abort::Left,
            );
        };
        if found.session.open_marked_block() != Some(block) {
            // Its block has ended: so has the command.
            return stopped();
        }
        if remote {
            self.deliver(&[pane], b"\x03", Origin::Typed(pane));
            return (
                crate::modules::ai::t("stopped-ctrl-c-was-sent-to-the-running-command").to_owned(),
                Task::none(),
                Abort::Interrupted,
            );
        }
        let Some((group, argvs)) = found.session.foreground_group() else {
            // The shell is in front again: the command has ended.
            return stopped();
        };
        if !stop::runs_one_of(&argvs, &programs_of(command)) {
            return (
                crate::modules::ai::t("stopped-a-command-that-already-runs-in-the").to_owned(),
                Task::none(),
                Abort::Left,
            );
        }
        if !stop::signal_group(group, libc::SIGTERM) {
            return stopped();
        }
        let key = self.w.key;
        let grace = Task::perform(
            crate::updater::blocking(|| std::thread::sleep(stop::GRACE)),
            move |_| Message::For(key, Box::new(panel_message(Msg::Grace { pane, group }))),
        );
        (
            crate::modules::ai::t("stopped-the-running-command-was-ended").to_owned(),
            grace,
            Abort::Ended,
        )
    }

    /// The grace after `SIGTERM` is over: a group that is still the pane's foreground group
    /// gets `SIGKILL` (a group id that came free and was given again is never hit).
    fn agent_grace(&mut self, pane: PaneId, group: u32) {
        let still = self
            .any_pane(pane)
            .and_then(|pane| pane.session.foreground_group())
            .is_some_and(|(front, _)| front == group);
        if still {
            stop::signal_group(group, libc::SIGKILL);
        }
    }

    /// Opens the approval dialog for the proposal at step `index` (only a read-only one, only
    /// while the run goes on with rights that run commands, only when no other question is
    /// open).
    fn agent_review(&mut self, index: usize) {
        if self.w.pending_run.is_some() {
            self.w.agent.notice = Some(tr("Answer the open question first.").to_owned());
            return;
        }
        if self.agent_rights() < Rights::Confirm {
            return;
        }
        let Some((pending, step)) = self.agent_pending(index) else {
            return;
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.pending_run = Some(pending);
        // Cancel (the first button) has the focus; Enter keeps cancelling.
        self.w.confirm_focus = focus::Ring::starting_at(0);
        focus::clear(focus::Scope::RunConfirm);
        self.w.agent.notice = None;
        if let Some(proposal) = self.agent_proposal_mut(step) {
            proposal.state = ProposalState::Asked;
        }
    }

    /// The question about the open proposal at step `index` of a run that goes on (the dialog
    /// of rule runs, for its pane alone): the line that will be typed, as `agent_way` says.
    /// A proposal that may never run, or whose pane is gone, is marked.
    fn agent_pending(&mut self, index: usize) -> Option<(guard::PendingRun, StepRef)> {
        let run = self
            .w
            .agent
            .run
            .as_ref()
            .filter(|run| run.phase != Phase::Stopped)?;
        let proposal = run
            .proposal(index)
            .filter(|p| p.state == ProposalState::Open && p.verdict.is_ok())?;
        let step = StepRef {
            run: run.id,
            step: index,
        };
        let Some(pane) = run
            .target_of(proposal)
            .and_then(|target| self.any_pane(target.pane))
        else {
            if let Some(proposal) = self.agent_proposal_mut(step) {
                proposal.state = ProposalState::NotSent(tr("The pane is gone.").to_owned());
            }
            return None;
        };
        let line = match self.agent_way(run, proposal) {
            Way::Never(why) => {
                if let Some(proposal) = self.agent_proposal_mut(step) {
                    proposal.state = ProposalState::NotSent(why);
                }
                return None;
            }
            Way::Hold => return None,
            Way::Dialog(line) | Way::Typed(line) => line,
            Way::Channel(plan, _) => plan.line_for_pane(),
        };
        if !pasted_as_is(pane, &line) {
            if let Some(proposal) = self.agent_proposal_mut(step) {
                proposal.state = ProposalState::NotSent(
                    crate::modules::ai::t("the-command-holds-letters-beyond-ascii-and").to_owned(),
                );
            }
            return None;
        }
        let pane_id = pane.id;
        let pane_label = Self::pane_label(pane);
        let ask = Ask {
            rule: String::new(),
            pane: pane_id,
            pane_label: pane_label.clone(),
            host: pane.host.clone(),
            live: self.guard_live(pane),
            broadcast: pane.ring.is_some(),
            parts: vec![Part::Text(line.clone())],
            changed: false,
            unusual: false,
            depth: 0,
            why: None,
            agent: Some(step),
        };
        let pending = guard::PendingRun {
            origin: Origin::Snippet(pane_id, true),
            bytes: line.clone().into_bytes(),
            targets: vec![pane_id],
            warning: guard::LiveWarning {
                line,
                rule: String::new(),
                hosts: vec![pane_label],
                uncertain: false,
                plugin: None,
                from_rule: Some(Box::new(ask)),
                after_rule: None,
            },
        };
        Some((pending, step))
    }

    fn agent_proposal_mut(&mut self, step: StepRef) -> Option<&mut Proposal> {
        self.w
            .agent
            .run
            .as_mut()
            .filter(|run| run.id == step.run)
            .and_then(|run| run.proposal_mut(step.step))
    }

    /// Goes on by itself as far as the rights allow: starts every proposal that may run
    /// without the dialog (up to [`toolcall::MAX_PARALLEL`] beside the panes at once; typed
    /// commands one at a time), and once none runs, sends what they printed and the results of
    /// the tool calls in one request.
    pub(super) fn agent_advance(&mut self) -> Task<Message> {
        let idle = self
            .w
            .agent
            .run
            .as_ref()
            .is_some_and(|run| run.phase == Phase::Idle);
        if !idle || self.w.pending_run.is_some() {
            return Task::none();
        }
        let states = |app: &App| -> Vec<(usize, ProposalState, bool)> {
            app.w.agent.run.as_ref().map_or_else(Vec::new, |run| {
                run.steps
                    .iter()
                    .enumerate()
                    .filter_map(|(index, step)| match step {
                        Step::Proposal(p) => Some((index, p.state.clone(), p.auto)),
                        _ => None,
                    })
                    .collect()
            })
        };
        let before = states(self);
        let mut typed_busy = before
            .iter()
            .any(|(_, state, _)| *state == ProposalState::Ran { output: None });
        let mut executing = before
            .iter()
            .filter(|(_, state, _)| *state == ProposalState::Executing)
            .count();
        let mut tasks = Vec::new();
        for (index, state, _) in &before {
            if *state != ProposalState::Open {
                continue;
            }
            let route = {
                let Some(run) = self.w.agent.run.as_ref() else {
                    break;
                };
                match run.proposal(*index).filter(|p| p.verdict.is_ok()) {
                    Some(proposal) => self.agent_way(run, proposal),
                    None => continue,
                }
            };
            match route {
                Way::Never(why) => {
                    if let Some(proposal) = self
                        .w
                        .agent
                        .run
                        .as_mut()
                        .and_then(|run| run.proposal_mut(*index))
                    {
                        proposal.state = ProposalState::NotSent(why);
                    }
                }
                Way::Channel(plan, place) if executing < toolcall::MAX_PARALLEL => {
                    self.agent_exec(*index, plan, place);
                    executing += 1;
                }
                Way::Typed(_) if !typed_busy => {
                    let Some((pending, step)) = self.agent_pending(*index) else {
                        continue;
                    };
                    if let Some(proposal) = self.agent_proposal_mut(step) {
                        proposal.state = ProposalState::Asked;
                        proposal.auto = true;
                    }
                    // The checks of an approved command (prompt waits, the live warning for a
                    // dangerous one) apply as for a click on Run.
                    tasks.push(self.rule_answered(pending, true));
                    typed_busy |= self
                        .w
                        .agent
                        .run
                        .as_ref()
                        .and_then(|run| run.proposal(*index))
                        .is_some_and(|p| p.state == (ProposalState::Ran { output: None }));
                }
                _ => {}
            }
        }
        let now = states(self);
        let in_flight = now.iter().any(|(_, state, _)| {
            matches!(
                state,
                ProposalState::Executing | ProposalState::Ran { output: None }
            )
        });
        if in_flight {
            return Task::batch(tasks);
        }
        let ready: Vec<usize> = now
            .iter()
            .filter(|(_, state, auto)| {
                *auto && matches!(state, ProposalState::Ran { output: Some(_) })
            })
            .map(|(index, ..)| *index)
            .collect();
        if !ready.is_empty() {
            tasks.push(self.agent_send_outputs(&ready));
        } else if self.w.agent.run.as_ref().is_some_and(|run| {
            run.results_waiting
                && !run.steps.iter().any(|step| {
                    matches!(step, Step::Proposal(p)
                        if p.verdict.is_ok()
                            && matches!(p.state, ProposalState::Open | ProposalState::Asked))
                })
        }) {
            tasks.push(self.agent_send());
        }
        Task::batch(tasks)
    }

    /// "Put into input" (rights "Suggest"): the command into its pane's input line, which
    /// must have the focus (the command goes where the user looks).
    fn agent_suggest(&mut self, index: usize) -> Task<Message> {
        let Some(run) = self.w.agent.run.as_ref() else {
            return Task::none();
        };
        let Some(proposal) = run.proposal(index).filter(|p| p.verdict.is_ok()) else {
            return Task::none();
        };
        let Some(target) = run.target_of(proposal) else {
            return Task::none();
        };
        if target.pane != self.focused().id {
            self.w.agent.notice = Some(crate::modules::ai::ta(
                "click-into-the-pane-pane-first",
                &[("pane", &shown_short(&target.label))],
            ));
            return Task::none();
        }
        let command = proposal.command.clone();
        self.w.agent.notice = None;
        self.ai_into_input(command)
    }

    /// Whether the approved command of `step` may be written now: the proposal is the one the
    /// dialog asked about, for its pane, the line is the one `agent_typed` makes of it, the
    /// rights run commands, the policy allows agent mode and the engine lets it run (it has the
    /// last word, and logs it). Called right before the command is written (`rule_answered`).
    pub(crate) fn agent_may_run(&self, step: StepRef, pending: &guard::PendingRun) -> bool {
        if !crate::rights_app::ai_agent_allowed() || self.agent_rights() < Rights::Confirm {
            return false;
        }
        let Some(run) = self
            .w
            .agent
            .run
            .as_ref()
            .filter(|run| run.id == step.run && run.phase != Phase::Stopped)
        else {
            return false;
        };
        run.proposal(step.step).is_some_and(|proposal| {
            let Some(target) = run.target_of(proposal) else {
                return false;
            };
            let Some(pane) = self.any_pane(target.pane) else {
                return false;
            };
            let Ok((cmd, line, _)) = self.agent_typed(pane, &proposal.command) else {
                return false;
            };
            pasted_as_is(pane, &line)
                && proposal.state == ProposalState::Asked
                && proposal.verdict.is_ok()
                && pending.bytes == line.as_bytes()
                && pending.targets == [target.pane]
                && pending.origin == Origin::Snippet(target.pane, true)
                // Last: the engine consumes the approval of one use.
                && crate::rights_app::agent_run_checked(self.agent_rights(), cmd, !proposal.auto)
        })
    }

    /// The answer of the approval dialog for `step` (from `rule_answered`).
    pub(crate) fn agent_outcome(&mut self, step: StepRef, outcome: Outcome) {
        // Written right before: the marked prompt it went to is its block.
        let block = self.w.agent.run.as_ref().and_then(|run| {
            let proposal = run.proposal(step.step)?;
            self.any_pane(run.target_of(proposal)?.pane)?
                .session
                .open_marked_block()
        });
        let Some(proposal) = self.agent_proposal_mut(step) else {
            return;
        };
        proposal.state = match outcome {
            Outcome::Ran => {
                proposal.block = block;
                ProposalState::Ran { output: None }
            }
            Outcome::Declined => ProposalState::Declined,
            Outcome::Busy => ProposalState::NotSent(
                tr("The pane is no longer waiting for a command; nothing was sent.").to_owned(),
            ),
            _ => ProposalState::NotSent(
                crate::modules::ai::t("not-allowed-nothing-was-sent").to_owned(),
            ),
        };
        if outcome == Outcome::Ran {
            if let Some(run) = self.w.agent.run.as_mut() {
                run.started.entry(step.step).or_insert_with(Instant::now);
            }
        }
    }

    /// A command ended in `pane`: the agent's command that ran there last takes its output
    /// (kept here; it goes to the model only when the user sends it, or by itself for a
    /// command that ran without the dialog: the task that goes on with the run).
    pub(crate) fn agent_command_finished(
        &mut self,
        pane: PaneId,
        info: &FinishedBlock,
    ) -> Task<Message> {
        // The model hears that a command ended in a pane of its run (not for its own commands:
        // their output comes back anyway).
        for win in self.windows_mut() {
            let Some(run) = win
                .agent
                .run
                .as_mut()
                .filter(|run| run.phase != Phase::Stopped)
            else {
                continue;
            };
            let Some(index) = run.targets.iter().position(|t| t.pane == pane) else {
                continue;
            };
            let own = run.steps.iter().any(|step| {
                matches!(step, Step::Proposal(p)
                    if p.target == index && p.state == (ProposalState::Ran { output: None }))
            });
            if !own {
                run.hints.push(Hint {
                    pane: index + 1,
                    kind: Kind::Finished(info.exit),
                });
                if info.exit.is_some_and(|code| code != 0) {
                    run.hints.push(Hint {
                        pane: index + 1,
                        kind: Kind::Error,
                    });
                }
            }
        }
        let waits = |win: &Win| {
            win.agent.run.as_ref().is_some_and(|run| {
                run.steps.iter().any(|step| match step {
                    Step::Proposal(proposal) => {
                        proposal.state == (ProposalState::Ran { output: None })
                            && run.target_of(proposal).is_some_and(|t| t.pane == pane)
                    }
                    _ => false,
                })
            })
        };
        if !self.windows().any(waits) {
            return Task::none();
        }
        let text = self
            .any_pane(pane)
            .and_then(|p| p.session.block_output(info.block.id, 4 * MAX_OUTPUT_BYTES))
            .map(|(text, _)| text)
            .unwrap_or_default();
        let level = self.ai_level_of_panes(&self.ai_level_rules(), &[pane], std::iter::empty());
        let mut advance = Vec::new();
        for win in self.windows_mut() {
            let key = win.key;
            let Some(run) = win.agent.run.as_mut() else {
                continue;
            };
            let target = run.targets.iter().position(|t| t.pane == pane);
            let newest = run.steps.iter_mut().rev().find_map(|step| match step {
                Step::Proposal(proposal)
                    if Some(proposal.target) == target
                        && proposal.state == (ProposalState::Ran { output: None })
                        // With marks only its own block's end counts (not another command's).
                        && proposal.block.is_none_or(|block| block == info.block.id) =>
                {
                    Some(proposal)
                }
                _ => None,
            });
            if let Some(proposal) = newest {
                proposal.state = ProposalState::Ran {
                    output: Some(Output {
                        text: text.clone(),
                        exit: info.exit,
                        level: level.clone(),
                    }),
                };
                // Goes on with the commands that run alone (and sends their outputs once
                // none runs), also after one the user approved.
                advance.push(Task::done(Message::For(
                    key,
                    Box::new(panel_message(Msg::Advance)),
                )));
            }
        }
        Task::batch(advance)
    }

    /// Sends what the command at step `index` printed (the user's consent for this step): the
    /// command's block when the shell marked it, else the pane's last lines.
    fn agent_send_output(&mut self, index: usize) -> Task<Message> {
        let Some(run) = self.w.agent.run.as_ref() else {
            return Task::none();
        };
        if run.phase != Phase::Idle {
            self.w.agent.notice =
                Some(crate::modules::ai::t("wait-for-the-agent-s-answer-first").to_owned());
            return Task::none();
        }
        self.agent_send_outputs(&[index])
    }

    /// Sends the outputs of the commands at the steps `indexes` in one message (the command's
    /// block when the shell marked it, else the pane's last lines); text that may hold
    /// instructions is marked in the step log and keeps every later command of the run from
    /// running without the dialog.
    fn agent_send_outputs(&mut self, indexes: &[usize]) -> Task<Message> {
        let Some(run) = self.w.agent.run.as_ref() else {
            return Task::none();
        };
        let several = run.targets.len() > 1;
        let mut sent = Vec::new();
        for &index in indexes {
            let Some(proposal) = run.proposal(index) else {
                continue;
            };
            let ProposalState::Ran { output } = &proposal.state else {
                continue;
            };
            let Some(target) = run.target_of(proposal) else {
                continue;
            };
            let (text, exit, level) = match output {
                Some(output) => (output.text.clone(), output.exit, output.level.clone()),
                None => {
                    let lines = self
                        .any_pane(target.pane)
                        .map(|pane| pane.session.tail_lines(OUTPUT_LINES))
                        .unwrap_or_default();
                    let level = self.ai_level_of_panes(
                        &self.ai_level_rules(),
                        &[target.pane],
                        std::iter::empty(),
                    );
                    (lines.join("\n"), None, level)
                }
            };
            let pane = several.then_some(proposal.target);
            let message = output_message(&proposal.command, pane, &text, exit);
            sent.push((index, message, level, injection::suspicious(&text)));
        }
        if sent.is_empty() {
            return Task::none();
        }
        let Some(run) = self.w.agent.run.as_mut() else {
            return Task::none();
        };
        let mut messages = Vec::new();
        for (index, message, level, suspicious) in sent {
            let command = run
                .proposal(index)
                .map(|p| p.command.clone())
                .unwrap_or_default();
            if let Some(proposal) = run.proposal_mut(index) {
                proposal.state = ProposalState::OutputSent(message.len());
            }
            if suspicious {
                run.suspect = true;
                run.steps.push(Step::Note(injection_note(&command)));
            }
            run.levels.push(level);
            messages.push(message);
        }
        run.push_user(messages.join("\n\n"));
        self.w.agent.notice = None;
        self.agent_send()
    }
}

/// The step log's line when text sent to the model (`what`: a file or a command) may hold
/// instructions to it.
fn injection_note(what: &str) -> String {
    crate::modules::ai::ta(
        "what-this-text-may-contain-instructions-to",
        &[("what", &shown_short(what))],
    )
}

/// The programs a command line starts (the first word of each command, after assignments and
/// `sudo`-like prefixes are not looked at: Stop only asks whether the pane's foreground group
/// runs one of them). A rough split is enough: a wrong guess only means Stop leaves the group
/// alone.
fn programs_of(line: &str) -> Vec<String> {
    line.split(['|', ';', '&'])
        .filter_map(|command| {
            command
                .split_whitespace()
                .find(|word| !word.contains('='))
                .map(|word| word.trim_matches(['\'', '"']).to_owned())
        })
        .collect()
}

/// Whether `command` reaches the shell of `pane` as it is: ASCII, or the shell takes pasted
/// text literally (bracketed paste). Else readline with `convert-meta` (on in a C locale in
/// older versions) reads each byte above 127 as a Meta key: `Ȉ` is `M-H` `M-C-h`, and
/// `M-C-h` kills the word before it, so `-x` + `Ȉ` + `delete` becomes `-delete`.
fn pasted_as_is(pane: &crate::Pane, command: &str) -> bool {
    command.is_ascii()
        || pane
            .session
            .mode()
            .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE)
}

/// `value` masked (presentation mode) before it is cut to one line.
pub(super) fn shown_short(value: &str) -> String {
    crate::cleantext::one_line_max(&crate::present_view::shown(value), SHOWN_CHARS)
}

#[cfg(test)]
mod tests;
