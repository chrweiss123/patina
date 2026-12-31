// SPDX-License-Identifier: GPL-3.0-or-later
//! Sessions of the agent and what they leave behind (see `docs/ai-agent.md#session-end`).
//!
//! A **session** is the conversation of one run, from its start until it ends. Its **reach** is
//! the set of panes it works in (`Run::targets`, fixed at the start). The session ends when
//!
//! - the last pane of its reach is gone (closed one by one, with its tab or with its window:
//!   the set is empty then, [`reach_is_empty`]),
//! - the user starts a new run or presses "New run",
//! - the panic button ends it,
//! - its window closes, or Patina quits.
//!
//! "Stop" ends the request and the commands, not the session: the conversation stays for a
//! following message until one of the above.
//!
//! What stays after the end is the log only: notes and counts in the step log, and the line of
//! the request log. The conversation is taken out of the run ([`Run::end`]), written to the
//! case file when the user's setting `[agent] keep_history` says so (or the user answers yes),
//! and wiped from memory.
//!
//! This file holds the data (plain Rust, no state of the application); `end_app.rs` does the
//! work and `draft_app.rs` the documentation drafts.

use iced::widget::text_editor;
use zeroize::Zeroize;

use super::{Run, Step};
use crate::modules::ai::client::ChatMessage;
use crate::session::PaneId;

/// Why a session ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The last pane of its reach closed.
    Reach,
    /// The panic button.
    Panic,
    /// Patina quits.
    Quit,
    /// Its window closed.
    Window,
    /// A new run replaced it ("New run", or a task typed after Stop).
    NewRun,
}

impl Why {
    /// The id the request log and the step log note use.
    pub fn id(self) -> &'static str {
        match self {
            Why::Reach => "reach",
            Why::Panic => "panic",
            Why::Quit => "quit",
            Why::Window => "window",
            Why::NewRun => "new-run",
        }
    }
}

/// That a run's session ended, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ended {
    pub why: Why,
    /// Unix seconds.
    pub at: u64,
}

/// Whether none of the `panes` of a reach is open (`open` says it). An empty reach is empty.
pub fn reach_is_empty(panes: &[PaneId], open: impl Fn(PaneId) -> bool) -> bool {
    !panes.iter().any(|pane| open(*pane))
}

impl Run {
    /// Ends the session: takes the conversation out (the caller keeps or wipes it), leaves
    /// the notes of the step log (the panic report, limits) and one line with counts, and
    /// forgets the folder and everything else that could hold text.
    pub fn end(&mut self, why: Why, at: u64) -> Vec<ChatMessage> {
        let requests = self.rounds;
        let commands = self.ran.len();
        let replies = self
            .steps
            .iter()
            .filter(|step| matches!(step, Step::Reply { .. }))
            .count();
        self.steps.retain(|step| matches!(step, Step::Note(_)));
        self.steps.push(Step::Note(crate::modules::ai::ta(
            "session-ended",
            &[
                ("requests", &requests.to_string()),
                ("replies", &replies.to_string()),
                ("commands", &commands.to_string()),
            ],
        )));
        self.ran.clear();
        self.task.zeroize();
        self.folder = None;
        self.hints = Default::default();
        self.watched.clear();
        self.phase = super::Phase::Stopped;
        self.ended = Some(Ended { why, at });
        std::mem::take(&mut self.messages)
    }
}

/// The conversation of an ended session, kept in memory for the user's answer.
#[derive(Debug)]
pub struct Offer {
    /// The title of the case file entry.
    pub title: String,
    /// The redacted text of the entry.
    pub text: String,
    /// How many messages it holds (what the card says).
    pub messages: usize,
}

impl Offer {
    /// Wipes the text (a discarded offer must not linger in freed memory).
    pub fn wipe(&mut self) {
        self.text.zeroize();
        self.title.zeroize();
    }
}

/// What a draft is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftKind {
    Runbook,
    HostNote,
}

/// A runbook or host note the model drafted: shown to the user, written only on "Save".
#[derive(Debug)]
pub struct Draft {
    pub id: u64,
    pub kind: DraftKind,
    /// The host of a host note (the user may change it).
    pub host: String,
    /// The Markdown of a runbook, the text of a host note (without its provenance line).
    pub text: String,
    /// The provenance line of a host note, which the entry ends with.
    pub provenance: String,
    /// Set while the user edits the text.
    pub editor: Option<text_editor::Content>,
    /// The session saw a possible prompt injection before this draft came.
    pub suspect: bool,
    /// How many places secrets were replaced in it.
    pub redacted: usize,
    /// Why the last "Save" did not write it.
    pub error: Option<String>,
}

impl Draft {
    /// The text as it stands now: the editor's, while the user edits.
    pub fn current(&self) -> String {
        self.editor
            .as_ref()
            .map_or_else(|| self.text.clone(), |editor| editor.text())
    }

    /// The title shown above it: the runbook's, or "Host note for <host>" in the card.
    pub fn runbook_title(&self) -> String {
        crate::runbook::parse(&self.current()).title
    }

    pub fn wipe(&mut self) {
        self.text.zeroize();
        self.editor = None;
    }
}

/// The most drafts that wait for the user at once, and the most one run makes.
pub const MAX_OPEN_DRAFTS: usize = 6;
pub const MAX_DRAFTS_PER_RUN: usize = 10;

/// Drafts and the offer to keep a history: they belong to the application, not to a window
/// (a window can close while they wait).
#[derive(Debug, Default)]
pub struct Docs {
    pub drafts: Vec<Draft>,
    pub next_draft: u64,
    /// The history of an ended session, waiting for "Save" or "Discard".
    pub offer: Option<Offer>,
    /// The answer of the quit dialog (`None`: not asked), valid for the quit that follows it.
    pub quit_save: Option<bool>,
}

impl Docs {
    /// Drops everything, wiped.
    pub fn clear(&mut self) {
        for draft in &mut self.drafts {
            draft.wipe();
        }
        self.drafts.clear();
        if let Some(offer) = &mut self.offer {
            offer.wipe();
        }
        self.offer = None;
        self.quit_save = None;
    }

    pub fn draft_mut(&mut self, id: u64) -> Option<&mut Draft> {
        self.drafts.iter_mut().find(|draft| draft.id == id)
    }

    /// Removes the draft `id`, wiped.
    pub fn discard(&mut self, id: u64) {
        if let Some(at) = self.drafts.iter().position(|draft| draft.id == id) {
            self.drafts.remove(at).wipe();
        }
    }

    /// Replaces the offer (the older one is discarded, wiped).
    pub fn set_offer(&mut self, offer: Offer) {
        if let Some(old) = &mut self.offer {
            old.wipe();
        }
        self.offer = Some(offer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reach_is_empty_when_no_pane_is_open() {
        let open = |id: PaneId| id == 2;
        assert!(!reach_is_empty(&[1, 2], open));
        assert!(reach_is_empty(&[1, 3], open));
        assert!(reach_is_empty(&[], open));
    }
}
