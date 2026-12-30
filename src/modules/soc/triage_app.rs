// SPDX-License-Identifier: GPL-3.0-or-later
//! Triage sets in the application (see `triage.rs` for the sets and the check,
//! `triage_card.rs` for the card): the card opens with the sets (refused files are named on
//! it); a set runs only after the user's Run on its approval, in the pane chosen there and
//! only there (no broadcast).
//!
//! The run, one command after the other:
//! 1. Before anything is sent every command is checked again (the guard's rules may have
//!    changed since the card opened) and the pane must show a prompt Patina recognises (shell
//!    integration, or a `user@host` prompt): without one the end of a command cannot be seen.
//! 2. The pane's evidence log is started if it does not run (where the system policy allows
//!    it); the log and the open case file get a note that the set starts.
//! 3. Each command is sent with Enter the way a snippet goes (the live host guard sees it), in
//!    the prompt's block. Its end (the block finished) brings its exit code, duration and
//!    output (cut at the set's limit) onto the card and into the case file; then the next
//!    command waits for the next prompt.
//! 4. A command that takes longer than the set's timeout gets Ctrl+C and ends the set; so
//!    does Stop (Escape). A pane that is gone or shows no next prompt ends it too.

use std::time::Duration;

use iced::keyboard::{Key, Modifiers};
use iced::Task;

use crate::focus::{self, Scope};
use crate::modules::broadcast::ring::Origin;
use crate::modules::case::evidence_app;
use crate::modules::case::file::{self as case, Draft, Kind};
use crate::modules::soc::triage::{self, Set};
use crate::modules::soc::triage_card::{self, Msg, Run, Stage, Status, Target};
use crate::session::PaneId;
use crate::updater;
use crate::{App, Message};

/// How long the next command waits for its prompt between two looks, and how many looks.
const PROMPT_LOOK: Duration = Duration::from_millis(250);
const PROMPT_LOOKS: u32 = 40;

/// The card and its timers.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    Ui(Msg),
    /// Run `.0`: time to send command `.1` (if its prompt is there).
    Next(u64, usize),
    /// Run `.0`: command `.1` has taken too long.
    Timeout(u64, usize),
}

/// The note in the evidence log for command `number` of `total` (one line, at most 500
/// characters of the command).
fn command_note(set: &Set, number: usize, total: usize, command: &str) -> String {
    format!(
        "triage set \"{}\": command {number} of {total}: {}",
        crate::cleantext::one_line_max(&set.name, 80),
        crate::cleantext::one_line_max(command, 500)
    )
}

/// The case entry of a finished command.
pub(crate) fn step_draft(
    target: &Target,
    context: &crate::modules::case::evidence::Context,
    command: &str,
    started: Option<u64>,
    output: String,
    exit: Option<i32>,
) -> Draft {
    Draft {
        kind: Some(Kind::Block),
        when: started,
        pane: context.pane.clone().unwrap_or_else(|| target.label.clone()),
        host: context.host.clone().unwrap_or_default(),
        user: context.user.clone().unwrap_or_default(),
        title: command.to_owned(),
        text: output,
        exit,
    }
}

impl App {
    /// A timer of the run: `event` comes back to this window after `wait`.
    fn triage_later(&self, wait: Duration, event: Event) -> Task<Message> {
        let key = self.w.key;
        Task::perform(
            updater::blocking(move || std::thread::sleep(wait)),
            move |_| Message::For(key, Box::new(Message::Triage(event.clone()))),
        )
    }

    /// The folder of the user's sets (none without a config file: tests).
    fn triage_folder(&self) -> Option<std::path::PathBuf> {
        self.config_file.path.as_deref().map(triage::folder_beside)
    }

    /// Opens the card (palette): the sets are read (the built-in ones and the folder's);
    /// refused files are named on the card and in a notice.
    pub(crate) fn open_triage(&mut self) -> Task<Message> {
        if !self.modules.is_enabled(super::ID) {
            return Task::none();
        }
        if self
            .w
            .triage
            .as_ref()
            .is_some_and(triage_card::State::running)
        {
            return Task::none();
        }
        self.close_for_card();
        self.w.input_line_focused = false;
        focus::clear(Scope::Triage);
        let loaded = triage::load(
            self.triage_folder().as_deref(),
            &self.settings.broadcast.confirm_commands,
        );
        for refused in &loaded.refused {
            self.add_notice(refused.message());
        }
        let focused = self.focused().id;
        let targets: Vec<Target> = self
            .tab()
            .panes
            .iter()
            .map(|(_, pane)| pane)
            .filter(|pane| pane.status.is_running() && !pane.is_tunnel())
            .map(|pane| Target {
                pane: pane.id,
                label: Self::pane_label(pane),
                host: evidence_app::pane_context(pane).host.unwrap_or_default(),
                live: pane.live,
                recording: pane.session.is_recording(),
            })
            .collect();
        let chosen = targets
            .iter()
            .position(|target| target.pane == focused)
            .unwrap_or(0);
        let mut card = triage_card::State::new(loaded, targets, chosen);
        card.case = self
            .case
            .as_ref()
            .map(|open| crate::modules::case::card::case_title(&open.case));
        card.can_record = crate::rights_app::would_allow("evidence.record", None);
        self.w.triage = Some(card);
        Task::none()
    }

    pub(crate) fn triage_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        captured: bool,
    ) -> Task<Message> {
        if captured && !matches!(key, Key::Named(iced::keyboard::key::Named::Escape)) {
            return Task::none();
        }
        let Some(card) = self.w.triage.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(|msg| Message::Triage(Event::Ui(msg)));
        match message {
            Some(msg) => Task::batch([task, self.triage_ui(msg)]),
            None => task,
        }
    }

    pub(crate) fn triage_event(&mut self, event: Event) -> Task<Message> {
        match event {
            Event::Ui(msg) => self.triage_ui(msg),
            Event::Next(run, index) => self.triage_next(run, index),
            Event::Timeout(run, index) => self.triage_timeout(run, index),
        }
    }

    fn triage_ui(&mut self, msg: Msg) -> Task<Message> {
        let Some(card) = self.w.triage.as_mut() else {
            return Task::none();
        };
        if card.update(&msg) {
            return Task::none();
        }
        match msg {
            Msg::Close if !card.running() => {
                self.w.triage = None;
                Task::none()
            }
            Msg::Run if card.stage == Stage::Approve => self.triage_start(),
            Msg::Stop if card.running() => {
                self.triage_end(
                    Status::Stopped,
                    crate::modules::mt("soc", "stopped").to_owned(),
                    true,
                );
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// The user approved: the checks, the evidence log, the notes, the first command.
    fn triage_start(&mut self) -> Task<Message> {
        let confirm = self.settings.broadcast.confirm_commands.clone();
        let case_open = self.case.is_some();
        let Some(card) = self.w.triage.as_ref() else {
            return Task::none();
        };
        let (Some(set), Some(target)) = (card.set().cloned(), card.chosen_target().cloned()) else {
            return Task::none();
        };
        // The rules may have changed since the card opened: everything is checked again.
        let refused = set
            .commands
            .iter()
            .enumerate()
            .find_map(|(index, command)| {
                triage::check_command(command, set.sudo, &confirm)
                    .err()
                    .map(|refusal| (index + 1, refusal))
            });
        let pane = self
            .pane_by_id(target.pane)
            .filter(|pane| pane.status.is_running());
        let context = pane.map(evidence_app::pane_context).unwrap_or_default();
        let host = context.host.clone().unwrap_or_default();
        let problem = match (&refused, pane) {
            (Some((number, refusal)), _) => Some(crate::modules::mta(
                "soc",
                "not-started-command-number-reason",
                &[
                    ("number", &number.to_string()),
                    ("reason", &refusal.message()),
                ],
            )),
            (None, None) => {
                Some(crate::modules::mt("soc", "not-started-the-pane-is-gone").to_owned())
            }
            (None, Some(pane)) if pane.session.open_prompt_block().is_none() => Some(
                crate::modules::mt("soc", "not-started-patina-sees-no-prompt-in-this").to_owned(),
            ),
            // What is typed at the prompt would be the start of the first command (`rm -rf `
            // + `ls -la` is another command than either): the line must be empty, as far as
            // Patina can tell (it follows what it sends to the pane, see `guard::LineBuffer`).
            (None, Some(pane)) if !pane.line.line().is_empty() || pane.line.uncertain() => Some(
                crate::modules::mt("soc", "not-started-the-prompt-is-not-empty-clear").to_owned(),
            ),
            // The card showed another host: the user approved the set for that one.
            (None, Some(_)) if host != target.host => Some(crate::modules::mta(
                "soc",
                "not-started-the-pane-is-on-host-now-not-on",
                &[("host", &crate::cleantext::one_line_max(&host, 80))],
            )),
            (None, Some(_)) => None,
        };
        let Some(card) = self.w.triage.as_mut() else {
            return Task::none();
        };
        if let Some(problem) = problem {
            card.notice = Some(problem);
            return Task::none();
        }
        let total = set.commands.len();
        card.stage = Stage::Running;
        card.notice = None;
        card.focus = focus::Ring::default();
        let id = card.run.as_ref().map_or(1, |run| run.id + 1);
        card.run = Some(Run {
            id,
            set: set.clone(),
            target: target.clone(),
            steps: vec![Status::Waiting; total],
            current: None,
            block: None,
            waits: PROMPT_LOOKS,
            to_case: 0,
            ended: None,
        });
        let mut tasks = Vec::new();
        if !target.recording {
            tasks.push(self.start_recording(target.pane));
        }
        let note = format!(
            "triage set \"{}\" started: {total} commands",
            crate::cleantext::one_line_max(&set.name, 80)
        );
        if let Some(pane) = self.any_pane(target.pane) {
            pane.session.recording_note(note.clone());
        }
        if case_open {
            let draft = Draft {
                kind: Some(Kind::Note),
                pane: context.pane.clone().unwrap_or_default(),
                host: context.host.clone().unwrap_or_default(),
                user: context.user.clone().unwrap_or_default(),
                text: note,
                ..Draft::default()
            };
            if let Some(run) = self.w.triage.as_mut().and_then(|card| card.run.as_mut()) {
                run.to_case += 1;
            }
            tasks.push(self.case_append(vec![draft]));
        }
        tasks.push(self.triage_next(id, 0));
        Task::batch(tasks)
    }

    /// The run `run` as it is now, if it still runs.
    fn triage_run(&mut self, run: u64) -> Option<&mut Run> {
        self.w
            .triage
            .as_mut()
            .filter(|card| card.running())
            .and_then(|card| card.run.as_mut())
            .filter(|current| current.id == run)
    }

    /// Sends command `index` of run `run` once its pane shows a prompt (looks again a moment
    /// later, a limited number of times).
    fn triage_next(&mut self, run: u64, index: usize) -> Task<Message> {
        let confirm = self.settings.broadcast.confirm_commands.clone();
        let Some(current) = self.triage_run(run) else {
            return Task::none();
        };
        if current.current.is_some() {
            return Task::none();
        }
        let Some(command) = current.set.commands.get(index).cloned() else {
            // Every command ran.
            self.triage_finish();
            return Task::none();
        };
        let (pane_id, sudo, timeout) = (current.target.pane, current.set.sudo, current.set.timeout);
        let approved_host = current.target.host.clone();
        let set = current.set.clone();
        let total = set.commands.len();
        let prompt = self
            .any_pane(pane_id)
            .filter(|pane| pane.status.is_running())
            .map(|pane| pane.session.open_prompt_block());
        // A dropped connection leaves the pane at the prompt of another host: the set was
        // approved for the first one only.
        let host = self
            .any_pane(pane_id)
            .and_then(|pane| evidence_app::pane_context(pane).host)
            .unwrap_or_default();
        if matches!(prompt, Some(Some(_))) && host != approved_host {
            self.triage_end(
                Status::Skipped,
                crate::modules::mta(
                    "soc",
                    "the-pane-is-on-host-now-the-set-stopped",
                    &[("host", &crate::cleantext::one_line_max(&host, 80))],
                ),
                false,
            );
            return Task::none();
        }
        let block = match prompt {
            None => {
                self.triage_end(
                    Status::Stopped,
                    crate::modules::mt("soc", "the-pane-is-gone").to_owned(),
                    false,
                );
                return Task::none();
            }
            Some(None) => {
                let Some(current) = self.triage_run(run) else {
                    return Task::none();
                };
                if current.waits == 0 {
                    self.triage_end(
                        Status::Skipped,
                        crate::modules::mt("soc", "no-prompt-came-back-after-the-last-command")
                            .to_owned(),
                        false,
                    );
                    return Task::none();
                }
                current.waits -= 1;
                return self.triage_later(PROMPT_LOOK, Event::Next(run, index));
            }
            Some(Some(block)) => block,
        };
        // Checked once more right before it goes.
        if let Err(refusal) = triage::check_command(&command, sudo, &confirm) {
            self.triage_end(
                Status::Skipped,
                crate::modules::mta(
                    "soc",
                    "command-number-was-refused-reason",
                    &[
                        ("number", &(index + 1).to_string()),
                        ("reason", &refusal.message()),
                    ],
                ),
                false,
            );
            return Task::none();
        }
        if let Some(pane) = self.any_pane(pane_id) {
            pane.session
                .recording_note(command_note(&set, index + 1, total, &command));
        }
        // As a snippet with "send Enter": Enter follows outside of a bracketed paste.
        if !self.send_input_to(
            &[pane_id],
            command.as_bytes(),
            Origin::Snippet(pane_id, true),
        ) {
            self.triage_end(
                Status::Skipped,
                crate::modules::mt("soc", "the-command-could-not-be-sent-a-question-is").to_owned(),
                false,
            );
            return Task::none();
        }
        let Some(current) = self.triage_run(run) else {
            return Task::none();
        };
        current.current = Some(index);
        current.block = Some(block);
        current.waits = PROMPT_LOOKS;
        if let Some(status) = current.steps.get_mut(index) {
            *status = Status::Running;
        }
        self.triage_later(timeout, Event::Timeout(run, index))
    }

    /// A command finished in `pane`: if it is the running triage command (its block), its
    /// facts and output are taken and the next command follows.
    pub(crate) fn triage_command_finished(
        &mut self,
        pane: PaneId,
        info: &crate::blocks::FinishedBlock,
    ) -> Task<Message> {
        let back = self.w.key;
        let owner = self.window_keys().into_iter().find(|key| {
            self.win(*key)
                .and_then(|win| win.triage.as_ref())
                .filter(|card| card.running())
                .and_then(|card| card.run.as_ref())
                .is_some_and(|run| run.target.pane == pane && run.block == Some(info.block.id))
        });
        let Some(owner) = owner else {
            return Task::none();
        };
        self.make_acting(owner);
        let task = self.triage_took(pane, info);
        self.make_acting(back);
        task
    }

    fn triage_took(&mut self, pane: PaneId, info: &crate::blocks::FinishedBlock) -> Task<Message> {
        let case_open = self.case.is_some();
        let Some(card) = self.w.triage.as_mut() else {
            return Task::none();
        };
        let Some(run) = card.run.as_mut() else {
            return Task::none();
        };
        let (Some(index), id) = (run.current, run.id) else {
            return Task::none();
        };
        let max = run.set.max_output.min(case::MAX_TEXT - 16);
        let command = run.set.commands.get(index).cloned().unwrap_or_default();
        let target = run.target.clone();
        let (output, cut, context) = match self.any_pane(pane) {
            Some(found) => {
                let (output, cut) = found
                    .session
                    .block_output(info.block.id, max)
                    .unwrap_or_default();
                let prompt = found.session.block_prompt(info.block.id);
                (
                    output,
                    cut,
                    evidence_app::block_context(found, prompt.as_deref()),
                )
            }
            None => (
                String::new(),
                false,
                crate::modules::case::evidence::Context::default(),
            ),
        };
        let started = info
            .block
            .started_wall
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|since| since.as_millis() as u64);
        let Some(run) = self.triage_run(id) else {
            return Task::none();
        };
        if let Some(status) = run.steps.get_mut(index) {
            *status = Status::Done {
                exit: info.exit,
                millis: info.duration.map(|ran| ran.as_millis() as u64),
                bytes: output.len(),
                cut,
            };
        }
        run.current = None;
        run.block = None;
        let mut tasks = Vec::new();
        if case_open {
            run.to_case += 1;
            let mut text = output;
            if cut {
                text += "\n[…]";
            }
            let draft = step_draft(&target, &context, &command, started, text, info.exit);
            tasks.push(self.case_append(vec![draft]));
        }
        // The next prompt is drawn right after the end; the next command looks for it.
        tasks.push(self.triage_later(PROMPT_LOOK, Event::Next(id, index + 1)));
        Task::batch(tasks)
    }

    /// Command `index` of run `run` has taken too long: Ctrl+C, and the set ends.
    fn triage_timeout(&mut self, run: u64, index: usize) -> Task<Message> {
        let Some(current) = self.triage_run(run) else {
            return Task::none();
        };
        if current.current != Some(index) {
            return Task::none();
        }
        let seconds = current.set.timeout.as_secs().to_string();
        self.triage_end(
            Status::TimedOut,
            crate::modules::mta(
                "soc",
                "command-number-took-longer-than-seconds-s",
                &[("number", &(index + 1).to_string()), ("seconds", &seconds)],
            ),
            true,
        );
        Task::none()
    }

    /// Every command ran.
    fn triage_finish(&mut self) {
        let Some(card) = self.w.triage.as_mut() else {
            return;
        };
        card.stage = Stage::Done;
        let Some(run) = card.run.as_ref() else {
            return;
        };
        let note = format!(
            "triage set \"{}\" ended: {} of {} commands ran",
            crate::cleantext::one_line_max(&run.set.name, 80),
            run.finished(),
            run.steps.len()
        );
        let pane = run.target.pane;
        if let Some(pane) = self.any_pane(pane) {
            pane.session.recording_note(note);
        }
    }

    /// Ends the run early: the running command gets `status` (and Ctrl+C when `interrupt`),
    /// the rest are not run; `why` is shown and noted in the log.
    pub(super) fn triage_end(&mut self, status: Status, why: String, interrupt: bool) {
        let Some(run) = self.w.triage.as_mut().and_then(|card| card.run.as_mut()) else {
            return;
        };
        let pane = run.target.pane;
        let running = run.current.take();
        run.block = None;
        for (index, step) in run.steps.iter_mut().enumerate() {
            if Some(index) == running {
                *step = status.clone();
            } else if matches!(step, Status::Waiting | Status::Running) {
                *step = Status::Skipped;
            }
        }
        run.ended = Some(why);
        if interrupt && running.is_some() {
            // Ctrl+C to this pane only, not through the broadcast.
            self.deliver(&[pane], b"\x03", Origin::Typed(pane));
        }
        self.triage_finish();
    }
}

#[cfg(test)]
mod tests;
