// SPDX-License-Identifier: GPL-3.0-or-later
//! What the AI bar shows, as plain data (the bar itself is drawn elsewhere).
//!
//! [`snapshot`] reads a window's agent state once and returns the running commands, the
//! proposals that wait for the user, the autonomous flag and the result of the last panic. The
//! bar never reaches into [`Run`] itself and so cannot show anything the state does not say.
//! Texts that come from the model (commands, pane labels) are the raw ones: the view masks
//! them in presentation mode, as the step log does.
//!
//! Plain Rust: no state of the application.

use super::{panic, Phase, ProposalState, Run, State, Step};
use crate::modules::ai::rights::Rights;

/// One command of the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The step of the run (what `Msg::Review`, `Msg::Skip` take).
    pub step: usize,
    pub command: String,
    /// The pane's label.
    pub pane: String,
    /// `true`: it runs beside the pane over the invisible channel.
    pub invisible: bool,
    /// How long it has been running (`None`: waiting, or not known).
    pub elapsed: Option<std::time::Duration>,
}

/// The state of the agent for the bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// A run exists and is not stopped.
    pub active: bool,
    /// What the run does, as the panel's progress line says it.
    pub activity: Option<&'static str>,
    /// Commands that run now.
    pub running: Vec<Line>,
    /// Commands that wait for the user's approval.
    pub pending: Vec<Line>,
    pub rights: Rights,
    /// Autonomous mode is in force (the bar shows it in red).
    pub autonomous: bool,
    /// What the last panic did (`None` once a new run started).
    pub panic: Option<panic::Report>,
}

/// The bar's view of `state`; `forbidden`: the levels the policy closes (see
/// `State::rights_now`).
pub fn snapshot(state: &State, forbidden: &[Rights]) -> Snapshot {
    let mut out = Snapshot {
        rights: state.rights_now(forbidden),
        autonomous: state.autonomous_active(forbidden),
        panic: state.panic.clone(),
        ..Snapshot::default()
    };
    let Some(run) = state.run.as_ref().filter(|run| run.phase != Phase::Stopped) else {
        return out;
    };
    out.active = true;
    out.activity = Some(run.activity());
    for (step, item) in run.steps.iter().enumerate() {
        let Step::Proposal(proposal) = item else {
            continue;
        };
        let line = |invisible| Line {
            step,
            command: proposal.command.clone(),
            pane: label(run, proposal.target),
            invisible,
            elapsed: run.started.get(&step).map(|since| since.elapsed()),
        };
        match proposal.state {
            ProposalState::Executing => out.running.push(line(true)),
            ProposalState::Ran { output: None } => out.running.push(line(false)),
            ProposalState::Open | ProposalState::Asked if proposal.verdict.is_ok() => {
                out.pending.push(line(false));
            }
            _ => {}
        }
    }
    out
}

fn label(run: &Run, target: usize) -> String {
    run.targets
        .get(target)
        .map(|target| target.label.clone())
        .unwrap_or_default()
}
