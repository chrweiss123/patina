// SPDX-License-Identifier: GPL-3.0-or-later
//! The application's side of the agent's tools, of where commands run, and of the panic button
//! (see `docs/ai-agent.md`). The messages and the panel are in `app.rs`.
//!
//! - **Tools** (`ai::toolcall`): `read_pane`, `plugin_data` and `case_note` answer at once;
//!   `read_file` and `run` become proposals like every command of the model, one for each pane.
//! - **Routing** ([`App::agent_way`]): one place decides how a proposal runs, from what
//!   `ai::classify` says it is, the rights in force (the engine has the last word), the pane
//!   (a live host, a broadcast) and the setting `[agent] place`. The same function is asked
//!   again right before a command is written.
//! - **The invisible channel**: a read command runs on a thread (`ai::exec`), its result comes
//!   back as [`Msg::Exec`]; Stop and panic end it with the run's cancel token.
//! - **Panic**: [`App::agent_panic`].

use iced::Task;

use super::app::Msg;
use super::panic::{Report, MAX_LISTED};
use super::{Output, Phase, Proposal, ProposalState, Run, Step};
use crate::i18n::tr;
use crate::modules::ai::classify::{self, Class, Guard, Plan, Why};
use crate::modules::ai::exec::{self, Cancel, Place};
use crate::modules::ai::hints::{Hint, Kind};
use crate::modules::ai::injection;
use crate::modules::ai::log;
use crate::modules::ai::rights::{self, ExecPlace, Rights};
use crate::modules::ai::toolcall::{self, Call, NoteKind, Outcome, Range};
use crate::rights_app::{AgentCmd, AgentRun};
use crate::session::PaneId;
use crate::{App, Message, Pane};

/// The most entries the agent writes to the case file in one run.
pub const MAX_CASE_ENTRIES: usize = 20;
/// The most lines `read_pane` with `search` looks through.
const SEARCH_LINES: usize = 2000;

/// What the calls of one answer gathered.
#[derive(Default)]
struct Gathered {
    proposals: Vec<Proposal>,
    drafts: Vec<crate::modules::case::file::Draft>,
    /// The levels of the panes that were read.
    levels: Vec<Option<String>>,
    /// The panes (indexes into the run's targets) that were read.
    watched: Vec<usize>,
    /// Text without a level (plugin data) goes to the model.
    unclassified: bool,
    /// Drafts of runbooks and host notes (they wait for the user, see `draft_app.rs`).
    new_drafts: Vec<super::session::Draft>,
}

/// How one proposal runs now.
#[derive(Clone, Debug)]
pub(super) enum Way {
    /// Beside the pane over the invisible channel, at once.
    Channel(Plan, Place),
    /// Typed into the pane at once (without the dialog): this line.
    Typed(String),
    /// Typed into the pane after the user approved it in the dialog: this line.
    Dialog(String),
    /// The rights of the run do not run commands: the proposal stays open.
    Hold,
    /// Never (why).
    Never(String),
}

impl App {
    // ---------------------------------------------------------------------------------------
    // What a command is, and how it runs
    // ---------------------------------------------------------------------------------------

    /// Folders that are credentials beyond the built-in names: Patina's own (settings, vault,
    /// logs, sockets) and the folder of recordings and case files.
    pub(super) fn agent_guard(&self) -> Guard {
        let var = |name: &str| std::env::var_os(name);
        let mut deny: Vec<std::path::PathBuf> = Vec::new();
        if let Some(config) = crate::config::config_path() {
            deny.extend(config.parent().map(std::path::Path::to_path_buf));
        }
        let (xdg, home) = (var("XDG_DATA_HOME"), var("HOME"));
        deny.extend(crate::envpath::data_home_from(xdg, home.clone()).map(|d| d.join("patina")));
        deny.extend(
            crate::envpath::state_home_from(var("XDG_STATE_HOME"), home.clone())
                .map(|d| d.join("patina")),
        );
        deny.extend(
            crate::envpath::cache_home_from(var("XDG_CACHE_HOME"), home).map(|d| d.join("patina")),
        );
        deny.extend(crate::envpath::absolute(var("XDG_RUNTIME_DIR")).map(|d| d.join("patina")));
        deny.extend(
            crate::recorder::resolve_folder(&self.settings.recording.folder, &self.recording_env).0,
        );
        Guard {
            deny: deny
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        }
    }

    /// What `command` is for `pane` and the line that would be typed into the pane for it:
    /// a read command in its canonical form (`command` in front, so no alias applies), any
    /// other as the model wrote it. `Err`: never (a credential, or not typable).
    pub(super) fn agent_typed(
        &self,
        pane: &Pane,
        command: &str,
    ) -> Result<(AgentCmd, String, Option<Plan>), String> {
        let guard = self.agent_guard();
        let local_cwd = (pane.host.is_none() && pane.foreground_connection().is_none())
            .then(|| pane.session.working_directory())
            .flatten();
        match classify::classify_with(command, &guard) {
            Class::Denied(why) => Err(why.message()),
            Class::Read(plan) => {
                // A relative word may name a credential of Patina's own folders when the pane
                // stands in one, and in `/dev` any operand may name a device.
                if local_cwd
                    .as_deref()
                    .is_some_and(|cwd| exec::names_credential(&plan, Some(cwd), &guard))
                {
                    return Err(Why::Credential.message());
                }
                if local_cwd.is_some() && exec::repo_runs_programs(&plan, local_cwd.as_deref()) {
                    return Err(exec::Failed::RepoProgram.message());
                }
                let in_dev = local_cwd
                    .as_deref()
                    .is_some_and(|cwd| cwd.starts_with("/dev"));
                if in_dev
                    && plan
                        .parts
                        .iter()
                        .flat_map(|(_, s)| s.iter())
                        .any(|a| a.len() > 1)
                {
                    return typable(command).map(|line| (self.agent_other(command), line, None));
                }
                let line = plan.line_for_pane();
                Ok((AgentCmd::Reads, line, Some(plan)))
            }
            Class::Write(_) => typable(command).map(|line| (self.agent_other(command), line, None)),
        }
    }

    fn agent_other(&self, command: &str) -> AgentCmd {
        AgentCmd::Other {
            on_allow_list: rights::on_allow_list(command, &self.settings.rules.automatic.allow),
        }
    }

    /// Where a read command of `pane` can run beside it: this computer in the pane's folder, or
    /// the pane's shared ssh connection; `None` for a pane that has neither (an ssh typed in a
    /// shell, a connection that is not Patina's shared one).
    fn agent_place(&self, pane: &Pane) -> Option<Place> {
        if let Some(launch) = pane
            .launch
            .as_ref()
            .filter(|launch| launch.connect.is_ssh())
        {
            if !pane.shared {
                return None;
            }
            let dir = self.mux.dir().ok()?;
            let target = crate::modules::checks::engine::target(launch).ok()?;
            #[cfg(test)]
            let target = crate::modules::checks::engine::Target {
                program: self.checks.fake_ssh.as_ref()?.display().to_string(),
                ..target
            };
            return Some(Place::Ssh { target, dir });
        }
        if pane.host.is_some() || pane.foreground_connection().is_some() {
            return None;
        }
        Some(Place::Local {
            cwd: pane.session.working_directory(),
        })
    }

    /// How the proposal `proposal` of `run` runs now (see [`Way`]).
    pub(super) fn agent_way(&self, run: &Run, proposal: &Proposal) -> Way {
        let Some(pane) = run
            .target_of(proposal)
            .and_then(|target| self.any_pane(target.pane))
        else {
            return Way::Never(tr("The pane is gone.").to_owned());
        };
        let (cmd, line, plan) = match self.agent_typed(pane, &proposal.command) {
            Ok(typed) => typed,
            Err(why) => return Way::Never(why),
        };
        let level = self.agent_rights();
        if level < Rights::Confirm {
            return Way::Hold;
        }
        // A live host, a broadcast and a run that saw a possible prompt injection always ask.
        let alone =
            pane.ring.is_none() && !self.guard_live(pane) && !run.suspect && !run.unclassified;
        match crate::rights_app::agent_run(level, cmd) {
            AgentRun::Refused => {
                Way::Never(crate::modules::ai::t("not-allowed-nothing-was-sent").to_owned())
            }
            AgentRun::Dialog => Way::Dialog(line),
            AgentRun::Alone if !alone => Way::Dialog(line),
            AgentRun::Alone => match (plan, self.settings.agent.place) {
                (Some(plan), ExecPlace::Channel) => match self.agent_place(pane) {
                    Some(place) => Way::Channel(plan, place),
                    None => Way::Dialog(line),
                },
                _ => Way::Typed(line),
            },
        }
    }

    // ---------------------------------------------------------------------------------------
    // The invisible channel
    // ---------------------------------------------------------------------------------------

    /// Starts the read command of the proposal at step `index` beside its pane.
    pub(super) fn agent_exec(&mut self, index: usize, plan: Plan, place: Place) {
        let guard = self.agent_guard();
        let cancel = self.w.agent.exec_cancel.clone();
        let Some(run) = self.w.agent.run.as_mut() else {
            return;
        };
        let run_id = run.id;
        let Some(proposal) = run.proposal_mut(index) else {
            return;
        };
        proposal.state = ProposalState::Executing;
        proposal.auto = true;
        let command = proposal.command.clone();
        run.ran.push(command);
        run.started.insert(index, std::time::Instant::now());
        let _ = self.agent_io(move || Msg::Exec {
            run: run_id,
            index,
            result: exec::run(&plan, &place, &guard, &cancel),
        });
    }

    /// A command of the invisible channel ended (or could not run): its result is the proposal's
    /// output, a failure too (the model is told it, so one host that fails never stops the
    /// others). An answer of a stopped run, or of one that panic ended, is dropped.
    pub(super) fn agent_exec_done(
        &mut self,
        run_id: u64,
        index: usize,
        result: Result<exec::Output, exec::Failed>,
    ) -> Task<Message> {
        let Some(run) = self
            .w
            .agent
            .run
            .as_ref()
            .filter(|run| run.id == run_id && run.phase != Phase::Stopped)
        else {
            return Task::none();
        };
        let Some(proposal) = run
            .proposal(index)
            .filter(|proposal| proposal.state == ProposalState::Executing)
        else {
            return Task::none();
        };
        let pane = run.target_of(proposal).map(|target| target.pane);
        let level = pane.and_then(|pane| {
            self.ai_level_of_panes(&self.ai_level_rules(), &[pane], std::iter::empty())
        });
        let (text, exit, outcome) = match result {
            Ok(done) => (done.text, done.exit, "ok".to_owned()),
            Err(failed) => (failed.message(), None, "failed".to_owned()),
        };
        let received = text.len() as u64;
        let sent = proposal.command.len() as u64;
        let provider = run.provider_label.clone();
        if let Some(proposal) = self
            .w
            .agent
            .run
            .as_mut()
            .and_then(|run| run.proposal_mut(index))
        {
            proposal.state = ProposalState::Ran {
                output: Some(Output { text, exit, level }),
            };
        }
        // Counts only, never the command or what it printed.
        self.ai_log_request(log::Entry {
            at: crate::clock::now_secs(),
            provider,
            model: "-".to_owned(),
            level: "-".to_owned(),
            purpose: "exec".to_owned(),
            sent,
            received,
            outcome,
        });
        self.agent_advance()
    }

    // ---------------------------------------------------------------------------------------
    // The tools
    // ---------------------------------------------------------------------------------------

    /// Does what the calls of an answer ask. Reading answers at once; `read_file` and `run`
    /// become proposals. The results go to the model with its next request.
    pub(super) fn agent_tools(&mut self, calls: Vec<Result<Call, String>>) -> Task<Message> {
        let mut outcomes: Vec<Outcome> = Vec::new();
        let mut got = Gathered::default();
        let mut suspicious: Vec<String> = Vec::new();
        for call in calls {
            let call = match call {
                Ok(call) => call,
                Err(why) => {
                    outcomes.push(Outcome {
                        what: "tool call".to_owned(),
                        body: Err(why),
                    });
                    continue;
                }
            };
            let what = call_label(&call);
            let body = self.agent_tool(&call, &mut got);
            if let Ok(text) = &body {
                if injection::suspicious(text) {
                    suspicious.push(what.clone());
                }
            }
            // A command is answered with its output later: only a refusal is told now.
            if let (Ok(_), Call::Run { .. } | Call::ReadFile { .. }) = (&body, &call) {
                continue;
            }
            outcomes.push(Outcome { what, body });
        }
        let Some(run) = self.w.agent.run.as_mut() else {
            return Task::none();
        };
        run.case_entries += got.drafts.len();
        run.drafts_made += got.new_drafts.len();
        run.levels.extend(got.levels);
        run.watched.extend(got.watched);
        run.unclassified |= got.unclassified;
        for what in suspicious {
            run.suspect = true;
            run.steps.push(Step::Note(crate::modules::ai::ta(
                "what-this-text-may-contain-instructions-to",
                &[("what", &what)],
            )));
        }
        if !outcomes.is_empty() {
            run.push_user(toolcall::result_message(&outcomes));
            run.results_waiting = true;
        }
        run.steps
            .extend(got.proposals.into_iter().map(Step::Proposal));
        run.phase = Phase::Idle;
        self.agent_drafts_add(got.new_drafts);
        let case = if got.drafts.is_empty() {
            Task::none()
        } else {
            self.case_append(got.drafts)
        };
        Task::batch([case, self.agent_advance()])
    }

    /// One call: its text (`Ok`, or for a command the empty text: its output comes later) or
    /// why it was refused.
    fn agent_tool(&self, call: &Call, got: &mut Gathered) -> Result<String, String> {
        let Some(run) = self.w.agent.run.as_ref() else {
            return Err("no run".to_owned());
        };
        let reading_allowed = || {
            if crate::rights_app::agent_run(Rights::Confirm, AgentCmd::Reads) == AgentRun::Alone {
                Ok(())
            } else {
                Err(crate::modules::ai::t("not-allowed-nothing-was-sent").to_owned())
            }
        };
        match call {
            Call::ReadPane { pane, range } => {
                reading_allowed()?;
                let index = pane - 1;
                let target = run.targets.get(index).ok_or("there is no such pane")?;
                let found = self
                    .any_pane(target.pane)
                    .ok_or(tr("The pane is gone.").to_owned())?;
                if found.is_content_only() {
                    return Err("this pane has no terminal".to_owned());
                }
                let text = read_pane(found, range)?;
                got.levels.push(self.ai_level_of_panes(
                    &self.ai_level_rules(),
                    &[target.pane],
                    std::iter::empty(),
                ));
                got.watched.push(index);
                Ok(text)
            }
            Call::PluginData { plugin, topic } => {
                reading_allowed()?;
                if !self.settings.agent.plugins.contains(plugin) {
                    return Err(crate::modules::ai::t("plugin-data-not-listed").to_owned());
                }
                let data = &self.ai.plugin_data;
                got.unclassified = true;
                match topic {
                    None => {
                        let topics = data.topics(plugin);
                        Ok(if topics.is_empty() {
                            "(nothing published)".to_owned()
                        } else {
                            topics.join("\n")
                        })
                    }
                    Some(topic) => data
                        .get(plugin, topic)
                        .map(str::to_owned)
                        .ok_or_else(|| "no such topic".to_owned()),
                }
            }
            Call::CaseNote { kind, title, text } => {
                if run.case_entries + got.drafts.len() >= MAX_CASE_ENTRIES {
                    return Err(crate::modules::ai::ta(
                        "case-note-limit",
                        &[("count", &MAX_CASE_ENTRIES.to_string())],
                    ));
                }
                if !self.case_on() || self.case.is_none() {
                    return Err(crate::modules::ai::t("case-note-no-case").to_owned());
                }
                if self.agent_rights() < Rights::Confirm {
                    return Err(crate::modules::ai::t("not-allowed-nothing-was-sent").to_owned());
                }
                got.drafts.push(note_draft(*kind, title, text));
                Ok(crate::modules::ai::t("case-note-added").to_owned())
            }
            Call::WriteRunbook { title, steps, tags } => {
                let draft =
                    self.agent_runbook_draft(run, got.new_drafts.len(), title, steps, tags)?;
                got.new_drafts.push(draft);
                Ok(crate::modules::ai::t("doc-draft-made").to_owned())
            }
            Call::WriteHostNote { target, text } => {
                let draft = self.agent_host_note_draft(run, got.new_drafts.len(), target, text)?;
                got.new_drafts.push(draft);
                Ok(crate::modules::ai::t("doc-draft-made").to_owned())
            }
            Call::Run { command, panes } => {
                let indexes: Vec<usize> = if panes.is_empty() {
                    (0..run.targets.len()).collect()
                } else {
                    panes.iter().map(|n| n - 1).collect()
                };
                self.agent_command_proposals(run, command, &indexes, &mut got.proposals)
            }
            Call::ReadFile { pane, path } => {
                if path.chars().any(|c| c == '\'' || c.is_control()) || path.trim().is_empty() {
                    return Err(crate::modules::ai::t("read-file-bad-path").to_owned());
                }
                let command = format!("head -c {} -- '{path}'", toolcall::MAX_FILE_BYTES);
                self.agent_command_proposals(run, &command, &[pane - 1], &mut got.proposals)
            }
        }
    }

    /// The proposals of `command` for the panes `indexes` of `run`. A command that names a
    /// credential is refused for all (and shown in the log).
    fn agent_command_proposals(
        &self,
        run: &Run,
        command: &str,
        indexes: &[usize],
        proposals: &mut Vec<Proposal>,
    ) -> Result<String, String> {
        let verdict = match classify::classify_with(command, &self.agent_guard()) {
            Class::Denied(why) => Err(why),
            _ => Ok(()),
        };
        for &target in indexes {
            if target >= run.targets.len() {
                return Err("there is no such pane".to_owned());
            }
            proposals.push(Proposal {
                command: command.to_owned(),
                verdict: verdict.clone(),
                state: ProposalState::Open,
                target,
                auto: false,
                block: None,
            });
        }
        match verdict {
            Ok(()) => Ok(String::new()),
            Err(why) => Err(why.message()),
        }
    }

    // ---------------------------------------------------------------------------------------
    // Hints
    // ---------------------------------------------------------------------------------------

    /// Output arrived in `pane`: a hint for the model when it reads that pane (it says only
    /// that something was printed).
    pub(crate) fn agent_output_hint(&mut self, pane: PaneId) {
        let Some(run) = self
            .w
            .agent
            .run
            .as_mut()
            .filter(|run| run.phase != Phase::Stopped && !run.watched.is_empty())
        else {
            return;
        };
        if let Some(index) = run.targets.iter().position(|t| t.pane == pane) {
            if run.watched.contains(&index) {
                run.hints.push(Hint {
                    pane: index + 1,
                    kind: Kind::Output,
                });
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Panic
    // ---------------------------------------------------------------------------------------

    /// The panic button (`ai.panic`): in every window, the request under way is cancelled, the
    /// channel's processes are killed, the agent's command in a pane is interrupted, the run
    /// ends and every right is taken back; the report says what happened (step log, bar state,
    /// request log: counts only).
    pub(crate) fn agent_panic(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let mut any = false;
        self.for_each_window(|app| {
            if let Some(task) = app.agent_panic_here() {
                any = true;
                tasks.push(task);
            }
        });
        // Whatever the engine was told for the agent (an approval of one use that was not
        // used, a grant for this session) goes.
        crate::rights_app::agent_forget();
        self.show_toast(if any {
            crate::i18n::tr(
                "The AI was stopped and every right taken back. The report is in the AI panel.",
            )
            .to_owned()
        } else {
            crate::modules::ai::t("panic-nothing-running").to_owned()
        });
        Task::batch(tasks)
    }

    fn agent_panic_here(&mut self) -> Option<Task<Message>> {
        let state = &self.w.agent;
        let live = state
            .run
            .as_ref()
            .is_some_and(|run| run.phase != Phase::Stopped);
        let autonomous = state.autonomous_since.is_some() && state.rights == Rights::Autonomous
            || state.confirm_autonomous;
        if !live && !autonomous {
            // No run to stop, but a standing level is a right too: the next run starts asking.
            self.w.agent.rights = self.w.agent.rights.min(Rights::Confirm);
            return None;
        }
        let mut report = Report {
            at: crate::clock::now_secs(),
            was_autonomous: state.rights == Rights::Autonomous,
            request_cancelled: state.cancel.is_some(),
            ..Report::default()
        };
        if state.rights == Rights::AllowList {
            report.revoked.push("allowlist");
        }
        if report.was_autonomous {
            report.revoked.push("autonomous");
        }
        report.revoked.push("grants");
        let provider = state
            .run
            .as_ref()
            .map_or_else(String::new, |run| run.provider_label.clone());
        if let Some(run) = state.run.as_ref() {
            report.ran = run.ran.iter().take(MAX_LISTED).cloned().collect();
            report.case_entries = run.case_entries;
            report.dropped = run
                .steps
                .iter()
                .filter(|step| {
                    matches!(step, Step::Proposal(p)
                        if matches!(p.state, ProposalState::Open | ProposalState::Asked))
                })
                .count();
        }
        let (task, aborted) = self.agent_stop_inner();
        report.aborted = aborted;
        let state = &mut self.w.agent;
        state.rights = Rights::Confirm;
        state.end_autonomous();
        if let Some(run) = state.run.as_mut() {
            run.ran.clear();
            run.steps.extend(report.lines().into_iter().map(Step::Note));
        }
        let outcome = report.log_outcome();
        let (ran, aborted) = (report.ran.len() as u64, report.aborted.len() as u64);
        state.panic = Some(report);
        self.ai_log_request(log::Entry {
            at: crate::clock::now_secs(),
            provider,
            model: "-".to_owned(),
            level: "-".to_owned(),
            purpose: "panic".to_owned(),
            sent: ran,
            received: aborted,
            outcome,
        });
        // The panic ends the session by the same way every end goes: the history follows the
        // setting, the log stays.
        let ended = self.agent_end_session(super::session::Why::Panic);
        Some(Task::batch([task, ended]))
    }

    /// Ends the processes of the invisible channel (a new token for the next ones).
    pub(super) fn agent_cancel_exec(&mut self) {
        let state = &mut self.w.agent;
        state.exec_cancel.cancel();
        state.exec_cancel = Cancel::default();
    }
}

/// The case file entry for a note of the agent. The chain format has no author field, so the
/// title says who wrote it; control and invisible characters are dropped and secrets replaced.
pub(super) fn note_draft(
    kind: NoteKind,
    title: &str,
    text: &str,
) -> crate::modules::case::file::Draft {
    let clean = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .filter(|c| !crate::cleantext::is_invisible_format(*c))
            .collect()
    };
    let prefix = match kind {
        NoteKind::Note => "AI agent: ",
        NoteKind::Evidence => "AI agent, evidence: ",
    };
    // Stored at once, without a review: a secret the model saw is replaced like in a draft.
    let (title, _) = crate::modules::ai::session_doc::redact(&clean(title));
    let (text, _) = crate::modules::ai::session_doc::redact(&clean(text));
    crate::modules::case::file::Draft {
        kind: Some(crate::modules::case::file::Kind::Note),
        title: format!("{prefix}{}", title.replace(['\n', '\t'], " ")),
        text,
        ..Default::default()
    }
}

/// `line` as typed into a pane: one line without control or invisible characters, not too
/// long. A tab would complete a word in a shell without bracketed paste; a line break would
/// run a second command.
fn typable(line: &str) -> Result<String, String> {
    if line.is_empty() || line.trim().is_empty() {
        return Err(Why::Empty.message());
    }
    if line.len() > classify::MAX_LINE {
        return Err(Why::TooLong.message());
    }
    if line
        .chars()
        .any(|c| c.is_control() || crate::cleantext::is_invisible_format(c))
    {
        return Err(Why::Hidden.message());
    }
    Ok(line.to_owned())
}

/// How a call is named in the results.
fn call_label(call: &Call) -> String {
    match call {
        Call::ReadPane { pane, range } => {
            format!("read_pane pane {pane} ({})", toolcall::range_label(range))
        }
        Call::ReadFile { pane, path } => format!(
            "read_file pane {pane} {}",
            crate::cleantext::one_line_max(path, 80)
        ),
        Call::Run { command, .. } => format!("run {}", crate::cleantext::one_line_max(command, 80)),
        Call::PluginData { plugin, topic } => format!(
            "plugin_data {}{}",
            crate::cleantext::one_line_max(plugin, 40),
            topic.as_deref().map_or_else(String::new, |t| format!(
                " {}",
                crate::cleantext::one_line_max(t, 40)
            ))
        ),
        Call::WriteRunbook { .. } => "write_runbook".to_owned(),
        Call::WriteHostNote { .. } => "write_host_note".to_owned(),
        Call::CaseNote { kind, .. } => format!(
            "case_note ({})",
            match kind {
                NoteKind::Note => "note",
                NoteKind::Evidence => "evidence",
            }
        ),
    }
}

/// The part of a pane `read_pane` asked for, cut to what one result may hold.
fn read_pane(pane: &Pane, range: &Range) -> Result<String, String> {
    let (text, cut) = match range {
        Range::Last(n) => toolcall::tail_bytes(
            &pane.session.tail_lines(*n).join("\n"),
            toolcall::MAX_RESULT_BYTES,
        ),
        Range::Command(n) => {
            let (command, exit, output, cut) = pane
                .session
                .finished_command(n - 1, 4 * toolcall::MAX_RESULT_BYTES)
                .ok_or_else(|| "no finished command (the shell reports none)".to_owned())?;
            let exit = exit.map_or_else(|| "?".to_owned(), |code| code.to_string());
            let (body, tail) = toolcall::tail_bytes(
                &format!("$ {command}\n[exit code {exit}]\n{output}"),
                toolcall::MAX_RESULT_BYTES,
            );
            (body, cut || tail)
        }
        Range::Search { pattern, context } => toolcall::tail_bytes(
            &toolcall::search(&pane.session.tail_lines(SEARCH_LINES), pattern, *context),
            toolcall::MAX_RESULT_BYTES,
        ),
    };
    Ok(if cut {
        format!("(cut, its end is shown)\n{text}")
    } else {
        text
    })
}
