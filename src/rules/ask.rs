// SPDX-License-Identifier: GPL-3.0-or-later
//! What the question before a rule's command runs shows (see `guard::confirm_dialog`).

use crate::session::PaneId;

use super::gate::Why;
use super::template::Part;

/// A rule (or the AI agent) wants to run a command in a pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub rule: String,
    pub pane: PaneId,
    /// How the question names the pane (its host, else its name, else `#id`).
    pub pane_label: String,
    pub host: Option<String>,
    /// The pane is a live host.
    pub live: bool,
    /// The pane takes part in a broadcast (the command still goes to it alone).
    pub broadcast: bool,
    /// The command; the values from the event are highlighted.
    pub parts: Vec<Part>,
    /// A value was cleaned or cut.
    pub changed: bool,
    /// A value holds `!` (csh reads it inside single quotes).
    pub unusual: bool,
    /// How many rule commands led to the event (loop protection).
    pub depth: u8,
    /// Why a rule that may run without asking asks after all (`None` for other rules).
    pub why: Option<Why>,
    /// Not a rule's command but one the AI agent proposed (`ai/agent/`): the step it answers.
    /// `rule` is then empty; the answer goes to the agent, not to the rule log.
    pub agent: Option<AgentStep>,
}

/// The step of the AI agent a question answers: the run's id and the step's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentStep {
    pub run: u64,
    pub step: usize,
}
