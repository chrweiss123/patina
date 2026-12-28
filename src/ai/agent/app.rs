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

use crate::present_view::{text, text_input};
use iced::widget::{column, container, row, scrollable};
use iced::{Element, Length, Task};

use super::folder::{Excerpt, Folder, Listing, Refused as FolderRefused};
use super::{
    files_message, first_message, output_message, proposals, read_requests, readonly, stop, Output,
    Phase, Proposal, ProposalState, ReplyState, Run, State, Step, StepRef, MAX_FILES,
    MAX_FILE_BYTES, MAX_INPUT_CHARS, MAX_OUTPUT_BYTES, MAX_ROUNDS, OUTPUT_LINES, SYSTEM_PROMPT,
};
use crate::ai::chat_app::{Event, Job, Route};
use crate::ai::client::{self, AiError, Answer, ChatMessage, Role};
use crate::ai::context;
use crate::ai::gate::{self, Purpose, Refused};
use crate::blocks::FinishedBlock;
use crate::broadcast::Origin;
use crate::i18n::{count_text, fill, tr};
use crate::icons::Glyph;
use crate::overlay;
use crate::rules::ask::Ask;
use crate::rules::runtime::Outcome;
use crate::rules::template::Part;
use crate::session::PaneId;
use crate::sidebar::{self, Content, Panel};
use crate::theme::{self, dim, ButtonKind, PillKind};
use crate::{focus, fonts, guard, App, Message, Win};

/// Id of the task (and message) field.
pub const INPUT_FIELD: &str = "agent-input";
/// Id of the folder field.
const FOLDER_FIELD: &str = "agent-folder";
/// Id of the scrollable of the step log.
const SCROLL: &str = "agent-scroll";
/// Longest path or command shown in one line of the log, in characters.
const SHOWN_CHARS: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Show the panel (the AI chat's button, the palette).
    Open,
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
}

fn panel_message(message: Msg) -> Message {
    Message::Sidebar(sidebar::Msg::Agent(message))
}

impl App {
    /// The panel was opened: the task field takes the keys.
    pub(crate) fn agent_opened(&mut self) -> Task<Message> {
        iced::widget::operation::focus(iced::widget::Id::from(INPUT_FIELD))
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
        match message {
            Msg::Open => return self.agent_show(),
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
                let task = self.agent_stop();
                self.w.agent.run = None;
                self.w.agent.notice = None;
                return task;
            }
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
            }
            Msg::SendOutput(index) => return self.agent_send_output(index),
            Msg::Reply { gen, event } => return self.agent_event(gen, event),
            Msg::Listed { gen, result } => return self.agent_listed(gen, Some(result)),
            Msg::Read { gen, files } => return self.agent_files_read(gen, files),
            Msg::Grace { pane, group } => self.agent_grace(pane, group),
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
    fn agent_blocked(&self) -> Option<String> {
        if let Some(why) = self.ai.not_ready() {
            return Some(why.to_owned());
        }
        if !crate::policy::current().ai_agent_allowed() {
            return Some(Refused::AgentPolicy.message());
        }
        let provider = self.ai_provider(&self.w.ai)?;
        provider
            .model
            .is_empty()
            .then(|| tr("Choose a model for this provider in Settings → AI assistant.").to_owned())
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
        let pane = self.focused();
        let (pane_id, pane_label) = (pane.id, Self::pane_label(pane));
        let remote = pane.host.is_some() || pane.foreground_connection().is_some();
        let state = &mut self.w.agent;
        let id = state.next_run;
        state.next_run += 1;
        state.notice = None;
        state.run = Some(Run {
            id,
            task,
            folder: None,
            pane: pane_id,
            pane_label,
            remote,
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
            ran_block: None,
            levels: Vec::new(),
        });
        if path.is_empty() {
            return self.agent_listed(self.w.agent.gen, None);
        }
        self.w.agent.gen += 1;
        let gen = self.w.agent.gen;
        self.agent_io(move || Msg::Listed {
            gen,
            result: Folder::open(&path).map(|folder| {
                let listing = folder.list();
                (folder, listing)
            }),
        })
    }

    /// Runs blocking folder work on a thread; the message it makes comes back to the window.
    fn agent_io(&mut self, work: impl FnOnce() -> Msg + Send + 'static) -> Task<Message> {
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
        let first = first_message(
            &run.task,
            run.remote,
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
    fn agent_send(&mut self) -> Task<Message> {
        let key = self.w.key;
        let Some(run) = self.w.agent.run.as_mut() else {
            return Task::none();
        };
        if run.rounds >= MAX_ROUNDS {
            run.steps.push(Step::Note(fill(
                tr("The agent reached its limit of {count} requests; start a new run."),
                &[("count", &MAX_ROUNDS.to_string())],
            )));
            run.phase = Phase::Stopped;
            return Task::none();
        }
        let bytes = context::size(&run.messages);
        if bytes > context::MAX_REQUEST_BYTES {
            run.steps.push(Step::Note(
                tr("The conversation is too long; start a new run.").to_owned(),
            ));
            run.phase = Phase::Stopped;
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
            if run.folder.is_some() {
                return None;
            }
            self.ai_level_of_panes(
                &self.ai_level_rules(),
                &[run.pane],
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
                    note.push_str(tr(
                        "The files of the chosen folder are unclassified and count as the highest level.",
                    ));
                }
                run.steps.push(Step::Note(note));
                run.phase = Phase::Idle;
                Task::none()
            }
            Ok((task, cancel)) => {
                state.gen = gen;
                state.cancel = Some(cancel);
                run.rounds += 1;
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
        run.messages.push(ChatMessage {
            role: Role::Assistant,
            content: answer.clone(),
        });
        if cut {
            run.steps.push(Step::Note(
                tr("The answer was too long and is cut off.").to_owned(),
            ));
        }
        for proposal in proposals(&answer) {
            run.steps.push(Step::Proposal(proposal));
        }
        run.phase = Phase::Idle;
        let reads = read_requests(&answer);
        if reads.is_empty() {
            return iced::widget::operation::snap_to_end(iced::widget::Id::from(SCROLL));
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
        for (path, result) in read {
            let result = match result {
                Err(FolderRefused::NoFolder) if run.folder.is_none() => {
                    Err(tr("No folder was chosen.").to_owned())
                }
                _ if run.files_read >= MAX_FILES => Err(fill(
                    tr("The agent reached its limit of {count} files."),
                    &[("count", &MAX_FILES.to_string())],
                )),
                Err(refused) => Err(refused.message()),
                Ok(excerpt) if run.file_bytes + excerpt.text.len() > MAX_FILE_BYTES => {
                    Err(tr("The agent reached its limit of bytes sent from files.").to_owned())
                }
                Ok(excerpt) => {
                    run.files_read += 1;
                    run.file_bytes += excerpt.text.len();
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
        run.phase = Phase::Idle;
        self.agent_send()
    }

    /// Stops the run: the request under way, every pending step, an open approval dialog of
    /// the agent, and the agent's command that still runs in the pane ([`App::agent_end`]).
    fn agent_stop(&mut self) -> Task<Message> {
        let state = &mut self.w.agent;
        if let Some(cancel) = state.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        // Whatever the cancelled request still sends is dropped.
        state.gen += 1;
        // The run that stops now: its pane, and the newest command that was written and has
        // not ended yet.
        let mut stopping = None;
        if let Some(run) = state.run.as_mut() {
            let mut running = None;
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
                        ProposalState::Ran { output: None } => {
                            running = Some(proposal.command.clone());
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            if run.phase != Phase::Stopped {
                run.phase = Phase::Stopped;
                stopping = Some((run.pane, run.remote, running, run.ran_block));
            }
        }
        let mut task = Task::none();
        if let Some((pane, remote, running, block)) = stopping {
            let note = match running {
                Some(command) => {
                    let (note, grace) = self.agent_end(pane, remote, &command, block);
                    task = grace;
                    note
                }
                None => tr("Stopped.").to_owned(),
            };
            if let Some(run) = self.w.agent.run.as_mut() {
                run.steps.push(Step::Note(note));
            }
        }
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
        task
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
    ) -> (String, Task<Message>) {
        let stopped = || (tr("Stopped.").to_owned(), Task::none());
        let Some(found) = self.any_pane(pane).filter(|p| p.status.is_running()) else {
            return stopped();
        };
        let Some(block) = block else {
            return (
                tr("Stopped. The shell in this pane does not mark its commands, so the agent's command may still be running; end it in the pane if it does.")
                    .to_owned(),
                Task::none(),
            );
        };
        if found.session.open_marked_block() != Some(block) {
            // Its block has ended: so has the command.
            return stopped();
        }
        if remote {
            self.deliver(&[pane], b"\x03", Origin::Typed(pane));
            return (
                tr("Stopped: Ctrl+C was sent to the running command.").to_owned(),
                Task::none(),
            );
        }
        let Some((group, argvs)) = found.session.foreground_group() else {
            // The shell is in front again: the command has ended.
            return stopped();
        };
        if !stop::runs_one_of(&argvs, &readonly::programs(command)) {
            return (
                tr("Stopped. A command that already runs in the pane was not stopped; stop it there.")
                    .to_owned(),
                Task::none(),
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
            tr("Stopped: the running command was ended.").to_owned(),
            grace,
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
    /// while the run goes on, only when no other question is open).
    fn agent_review(&mut self, index: usize) {
        if self.w.pending_run.is_some() {
            self.w.agent.notice = Some(tr("Answer the open question first.").to_owned());
            return;
        }
        let Some(run) = self
            .w
            .agent
            .run
            .as_ref()
            .filter(|run| run.phase != Phase::Stopped)
        else {
            return;
        };
        let Some(proposal) = run
            .proposal(index)
            .filter(|p| p.state == ProposalState::Open && p.verdict.is_ok())
        else {
            return;
        };
        let (pane_id, command, step) = (
            run.pane,
            proposal.command.clone(),
            StepRef {
                run: run.id,
                step: index,
            },
        );
        let Some(pane) = self.any_pane(pane_id) else {
            if let Some(proposal) = self.agent_proposal_mut(step) {
                proposal.state = ProposalState::NotSent(tr("The pane is gone.").to_owned());
            }
            return;
        };
        let pane_label = Self::pane_label(pane);
        let ask = Ask {
            rule: String::new(),
            pane: pane_id,
            pane_label: pane_label.clone(),
            host: pane.host.clone(),
            live: self.guard_live(pane),
            broadcast: pane.ring.is_some(),
            parts: vec![Part::Text(command.clone())],
            changed: false,
            unusual: false,
            depth: 0,
            why: None,
            agent: Some(step),
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.pending_run = Some(guard::PendingRun {
            origin: Origin::Snippet(pane_id, true),
            bytes: command.clone().into_bytes(),
            targets: vec![pane_id],
            warning: guard::LiveWarning {
                line: command,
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
        self.w.agent.notice = None;
        if let Some(proposal) = self.agent_proposal_mut(step) {
            proposal.state = ProposalState::Asked;
        }
    }

    fn agent_proposal_mut(&mut self, step: StepRef) -> Option<&mut Proposal> {
        self.w
            .agent
            .run
            .as_mut()
            .filter(|run| run.id == step.run)
            .and_then(|run| run.proposal_mut(step.step))
    }

    /// Whether the approved command of `step` may be written now: the proposal is the one the
    /// dialog asked about, still read-only, for the run's pane, and the policy allows agent
    /// mode. Called right before the command is written (`rule_answered`).
    pub(crate) fn agent_may_run(&self, step: StepRef, pending: &guard::PendingRun) -> bool {
        if !crate::policy::current().ai_agent_allowed() {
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
            proposal.state == ProposalState::Asked
                && proposal.verdict.is_ok()
                && readonly::check(&proposal.command).is_ok()
                && pending.bytes == proposal.command.as_bytes()
                && pending.targets == [run.pane]
                && pending.origin == Origin::Snippet(run.pane, true)
        })
    }

    /// The answer of the approval dialog for `step` (from `rule_answered`).
    pub(crate) fn agent_outcome(&mut self, step: StepRef, outcome: Outcome) {
        if outcome == Outcome::Ran {
            // Written right before: the marked prompt it went to is its block.
            let block = self.w.agent.run.as_ref().and_then(|run| {
                self.any_pane(run.pane)
                    .and_then(|pane| pane.session.open_marked_block())
            });
            if let Some(run) = self.w.agent.run.as_mut().filter(|run| run.id == step.run) {
                run.ran_block = block;
            }
        }
        let Some(proposal) = self.agent_proposal_mut(step) else {
            return;
        };
        proposal.state = match outcome {
            Outcome::Ran => ProposalState::Ran { output: None },
            Outcome::Declined => ProposalState::Declined,
            Outcome::Busy => ProposalState::NotSent(
                tr("The pane is no longer waiting for a command; nothing was sent.").to_owned(),
            ),
            _ => ProposalState::NotSent(tr("Not allowed; nothing was sent.").to_owned()),
        };
    }

    /// A command ended in `pane`: the agent's command that ran there last takes its output
    /// (kept here; it goes to the model only when the user sends it).
    pub(crate) fn agent_command_finished(&mut self, pane: PaneId, info: &FinishedBlock) {
        let waits = |win: &Win| {
            win.agent.run.as_ref().is_some_and(|run| {
                run.pane == pane
                    && run.steps.iter().any(|step| {
                        matches!(
                            step,
                            Step::Proposal(Proposal {
                                state: ProposalState::Ran { output: None },
                                ..
                            })
                        )
                    })
            })
        };
        if !self.windows().any(waits) {
            return;
        }
        let text = self
            .any_pane(pane)
            .and_then(|p| p.session.block_output(info.block.id, 4 * MAX_OUTPUT_BYTES))
            .map(|(text, _)| text)
            .unwrap_or_default();
        let level = self.ai_level_of_panes(&self.ai_level_rules(), &[pane], std::iter::empty());
        for win in self.windows_mut() {
            let Some(run) = win.agent.run.as_mut().filter(|run| run.pane == pane) else {
                continue;
            };
            let newest = run.steps.iter_mut().rev().find_map(|step| match step {
                Step::Proposal(proposal)
                    if proposal.state == (ProposalState::Ran { output: None }) =>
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
            }
        }
    }

    /// Sends what the command at step `index` printed (the user's consent for this step): the
    /// command's block when the shell marked it, else the pane's last lines.
    fn agent_send_output(&mut self, index: usize) -> Task<Message> {
        let Some(run) = self.w.agent.run.as_ref() else {
            return Task::none();
        };
        if run.phase != Phase::Idle {
            self.w.agent.notice = Some(tr("Wait for the agent's answer first.").to_owned());
            return Task::none();
        }
        let Some(proposal) = run.proposal(index) else {
            return Task::none();
        };
        let ProposalState::Ran { output } = &proposal.state else {
            return Task::none();
        };
        let command = proposal.command.clone();
        let (text, exit, level) = match output {
            Some(output) => (output.text.clone(), output.exit, output.level.clone()),
            None => {
                let lines = self
                    .any_pane(run.pane)
                    .map(|pane| pane.session.tail_lines(OUTPUT_LINES))
                    .unwrap_or_default();
                let level =
                    self.ai_level_of_panes(&self.ai_level_rules(), &[run.pane], std::iter::empty());
                (lines.join("\n"), None, level)
            }
        };
        let message = output_message(&command, &text, exit);
        let Some(run) = self.w.agent.run.as_mut() else {
            return Task::none();
        };
        if let Some(proposal) = run.proposal_mut(index) {
            proposal.state = ProposalState::OutputSent(message.len());
        }
        run.levels.push(level);
        run.push_user(message);
        self.w.agent.notice = None;
        self.agent_send()
    }

    /// What the sidebar shows for the agent.
    pub(crate) fn agent_panel<'a>(&'a self, win: &'a Win) -> Content<'a> {
        let state = &win.agent;
        let buttons = vec![
            sidebar::header_button(Glyph::Cpu, tr("AI chat"), panel_message(Msg::Chat)),
            sidebar::header_button(Glyph::Plus, tr("New run"), panel_message(Msg::NewRun)),
        ];
        let hint = match state.run.as_ref().map(|run| run.phase) {
            Some(Phase::Waiting) => tr("Stop cancels the request · Esc terminal"),
            Some(Phase::Idle) => tr("Enter send · Esc terminal"),
            _ => tr("Enter start · Esc terminal"),
        };
        Content {
            title: tr("AI agent").to_owned(),
            buttons,
            body: self.agent_body(state),
            hint: hint.to_owned(),
        }
    }

    fn agent_body<'a>(&'a self, state: &'a State) -> Element<'a, Message> {
        let t = theme::tokens();
        let mut top: Vec<Element<'a, Message>> = Vec::new();
        if let Some(why) = self.agent_blocked() {
            top.push(overlay::hint(why));
            top.push(overlay::compact_action(
                tr("Open AI settings"),
                ButtonKind::Secondary,
                Some(Message::Sidebar(sidebar::Msg::Ai(
                    crate::ai::chat_app::Msg::OpenSettings,
                ))),
            ));
        }
        let mut rows: Vec<Element<'a, Message>> = Vec::new();
        match &state.run {
            None => rows.push(overlay::hint(tr(
                "Give the agent a task. It may read the files of the folder you choose and propose read-only commands; each command runs only after you approve it.",
            ))),
            Some(run) => {
                top.push(run_header(run));
                for (index, step) in run.steps.iter().enumerate() {
                    rows.push(self.agent_step(run, index, step));
                }
            }
        }
        let log = scrollable(column(rows).spacing(dim::space_s()))
            .id(SCROLL)
            .direction(theme::scroll_vertical())
            .style(theme::scrollbar_style)
            .height(Length::Fill);
        let mut bottom: Vec<Element<'a, Message>> = Vec::new();
        if let Some(notice) = &state.notice {
            bottom.push(overlay::hint_colored(notice.clone(), t.copper_text));
        }
        let phase = state.run.as_ref().map(|run| run.phase);
        let starting = matches!(phase, None | Some(Phase::Stopped));
        if starting {
            bottom.push(
                text_input(tr("Folder the agent may read (optional)"), &state.folder)
                    .id(iced::widget::Id::from(FOLDER_FIELD))
                    .on_input(|value| panel_message(Msg::Folder(value)))
                    .size(dim::font_small())
                    .padding(dim::scaled(6.0))
                    .width(Length::Fill)
                    .style(overlay::input_style(dim::radius_button()))
                    .into(),
            );
        }
        let placeholder = if starting {
            tr("Task, e.g. analyse the log files in this folder")
        } else {
            tr("Message to the agent…")
        };
        let input = text_input(placeholder, &state.input)
            .id(iced::widget::Id::from(INPUT_FIELD))
            .on_input(|value| panel_message(Msg::Input(value)))
            .on_submit(panel_message(Msg::Submit))
            .size(dim::font_ui())
            .padding(dim::scaled(8.0))
            .width(Length::Fill)
            .style(overlay::input_style(dim::radius_button()));
        let ready = !state.input.trim().is_empty() && self.agent_blocked().is_none();
        let action = match phase {
            Some(Phase::Waiting) => overlay::compact_action(
                tr("Stop"),
                ButtonKind::Secondary,
                Some(panel_message(Msg::Stop)),
            ),
            Some(Phase::Idle) => overlay::compact_action(
                tr("Send"),
                ButtonKind::Primary,
                ready.then(|| panel_message(Msg::Submit)),
            ),
            _ => overlay::compact_action(
                tr("Start"),
                ButtonKind::Primary,
                ready.then(|| panel_message(Msg::Submit)),
            ),
        };
        bottom.push(
            row![input, action]
                .spacing(dim::space_xs())
                .align_y(iced::Alignment::Center)
                .into(),
        );
        if phase == Some(Phase::Idle) {
            bottom.push(overlay::compact_action(
                tr("Stop"),
                ButtonKind::Ghost,
                Some(panel_message(Msg::Stop)),
            ));
        }
        column(top)
            .spacing(dim::space_s())
            .push(log)
            .push(column(bottom).spacing(dim::space_xs()))
            .into()
    }

    /// One step of the log.
    fn agent_step<'a>(
        &'a self,
        run: &'a Run,
        index: usize,
        step: &'a Step,
    ) -> Element<'a, Message> {
        let t = theme::tokens();
        let small = |line: String| -> Element<'a, Message> {
            text(line)
                .size(dim::font_small())
                .color(t.text_secondary)
                .into()
        };
        match step {
            Step::Listed { files, cut } => {
                let mut line = count_text(
                    *files,
                    "Listed the folder: 1 file.",
                    "Listed the folder: {count} files.",
                );
                if *cut {
                    line.push(' ');
                    line.push_str(tr("The listing is cut."));
                }
                small(line)
            }
            Step::Read { path, result } => {
                let path = shown_short(path);
                small(match result {
                    Ok((sent, size)) => fill(
                        tr("Read {path}: {sent} of {size} bytes sent."),
                        &[
                            ("sent", &sent.to_string()),
                            ("size", &size.to_string()),
                            ("path", &path),
                        ],
                    ),
                    Err(why) => fill(
                        tr("Not read {path}: {why}"),
                        &[("why", why), ("path", &path)],
                    ),
                })
            }
            Step::Sent { bytes } => small(fill(
                &count_text(
                    *bytes,
                    "Sent 1 byte to {provider}.",
                    "Sent {count} bytes to {provider}.",
                ),
                &[("provider", &run.provider_label)],
            )),
            Step::Message(message) => text(message.clone())
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .into(),
            Step::Note(note) => overlay::hint_colored(note.clone(), t.copper_text),
            Step::Reply {
                text: answer,
                state,
            } => {
                let mut parts: Vec<Element<'a, Message>> = Vec::new();
                if !answer.is_empty() {
                    // Masked whole before it is parsed (see the chat's answers).
                    parts.extend(crate::host_info_app::markdown(
                        &crate::present_view::shown(answer.as_str()),
                        false,
                        dim::font_small(),
                    ));
                }
                match state {
                    ReplyState::Streaming => {
                        parts.push(overlay::hint(tr("Waiting for the answer…")));
                    }
                    ReplyState::Cancelled => parts.push(overlay::hint(tr("Cancelled."))),
                    ReplyState::Failed(why) => {
                        parts.push(overlay::hint_colored(why.clone(), t.copper_text));
                    }
                    ReplyState::Done => {}
                }
                container(column(parts).spacing(dim::space_xs()))
                    .padding(dim::space_s())
                    .width(Length::Fill)
                    .style(overlay::inset_style(dim::radius_button()))
                    .into()
            }
            Step::Proposal(proposal) => self.agent_proposal(run, index, proposal),
        }
    }

    /// A proposed command: the command, its check, the decision and the result.
    fn agent_proposal<'a>(
        &'a self,
        run: &'a Run,
        index: usize,
        proposal: &'a Proposal,
    ) -> Element<'a, Message> {
        let t = theme::tokens();
        let code = overlay::inset(
            text(proposal.command.clone())
                .size(dim::font_small())
                .font(fonts::TERMINAL_FONT),
        )
        .padding(dim::space_s())
        .width(Length::Fill);
        let mut parts: Vec<Element<'a, Message>> = vec![code.into()];
        if let Err(refusal) = &proposal.verdict {
            parts.push(overlay::hint_colored(
                fill(tr("Not offered: {why}"), &[("why", &refusal.message())]),
                t.copper_text,
            ));
            return column(parts).spacing(dim::space_xxs()).into();
        }
        let action = |label: &'a str, kind: ButtonKind, message: Msg| {
            overlay::compact_action(label, kind, Some(panel_message(message)))
        };
        let status = |line: &'a str| -> Element<'a, Message> { overlay::hint(line) };
        match &proposal.state {
            ProposalState::Open if run.phase != Phase::Stopped => parts.push(
                row![
                    action(tr("Run…"), ButtonKind::Secondary, Msg::Review(index)),
                    action(tr("Skip"), ButtonKind::Ghost, Msg::Skip(index)),
                ]
                .spacing(dim::space_xs())
                .into(),
            ),
            ProposalState::Open | ProposalState::Cancelled => parts.push(status(tr("Cancelled."))),
            ProposalState::Asked => parts.push(status(tr("Waiting for your approval…"))),
            ProposalState::Declined => parts.push(status(tr("Declined."))),
            ProposalState::Skipped => parts.push(status(tr("Skipped."))),
            ProposalState::NotSent(why) => {
                parts.push(overlay::hint_colored(why.clone(), t.copper_text));
            }
            ProposalState::Ran { output } => {
                parts.push(overlay::hint(match output {
                    None => fill(
                        tr("Ran in {pane}."),
                        &[("pane", &shown_short(&run.pane_label))],
                    ),
                    Some(Output { text, exit, .. }) => {
                        let exit = exit.map_or_else(|| "?".to_owned(), |code| code.to_string());
                        fill(
                            tr("Ran in {pane} (exit code {exit}, {bytes} bytes of output)."),
                            &[
                                ("exit", &exit),
                                ("bytes", &text.len().to_string()),
                                ("pane", &shown_short(&run.pane_label)),
                            ],
                        )
                    }
                }));
                if run.phase != Phase::Stopped {
                    parts.push(action(
                        tr("Send output to the agent"),
                        ButtonKind::Secondary,
                        Msg::SendOutput(index),
                    ));
                }
            }
            ProposalState::OutputSent(bytes) => parts.push(overlay::hint(fill(
                tr("Output sent ({bytes} bytes)."),
                &[("bytes", &bytes.to_string())],
            ))),
        }
        column(parts).spacing(dim::space_xxs()).into()
    }
}

/// The run's pane (with "ssh host" when it is remote), folder and provider.
fn run_header<'a>(run: &'a Run) -> Element<'a, Message> {
    let mut chips: Vec<Element<'a, Message>> = vec![overlay::chip(
        fill(
            tr("Pane: {pane}"),
            &[("pane", &shown_short(&run.pane_label))],
        ),
        PillKind::Info,
    )];
    if run.remote {
        chips.push(overlay::chip(tr("ssh host: read-only"), PillKind::Copper));
    }
    let mut lines: Vec<Element<'a, Message>> = vec![row(chips).spacing(dim::space_xs()).into()];
    if let Some(folder) = &run.folder {
        lines.push(overlay::hint(fill(
            tr("Folder: {path}"),
            &[("path", &shown_short(&folder.path().to_string_lossy()))],
        )));
    }
    lines.push(overlay::hint(shown_short(&run.task)));
    lines.push(overlay::hint(run.provider_label.clone()));
    column(lines).spacing(dim::space_xxs()).into()
}

/// `value` masked (presentation mode) before it is cut to one line.
fn shown_short(value: &str) -> String {
    crate::cleantext::one_line_max(&crate::present_view::shown(value), SHOWN_CHARS)
}

#[cfg(test)]
mod tests;
