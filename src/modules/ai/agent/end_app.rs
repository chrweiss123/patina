// SPDX-License-Identifier: GPL-3.0-or-later
//! The end of a session in the application (see `session.rs` for what a session is and
//! `docs/ai-agent.md#session-end`).
//!
//! - [`App::agent_reach_check`] runs after every message: a session whose panes are all gone
//!   ends (closing panes one by one, a tab, a window all lead there).
//! - [`App::agent_end_session`] is the one way a session ends (panic, "New run", a window that
//!   closes, quit, an emptied reach): it stops what still runs, takes the conversation out of
//!   the run, handles it by `[agent] keep_history`, wipes it, and writes the counts-only line of
//!   the request log.
//! - The history goes only into an **open** case file, as one entry (the redacted transcript,
//!   at most 64 KiB, a line at its start that says where it came from). With `ask` the user
//!   answers a card in the agent panel; at Patina's quit a question of the quit flow asks, with
//!   "Discard" as the first button, and the quit goes on either way (a signal asks nothing:
//!   discard).

use iced::Task;
use zeroize::Zeroize;

use super::session::{Offer, Why};
use crate::modules::ai::client::{ChatMessage, Role};
use crate::modules::ai::log;
use crate::modules::ai::rights::KeepHistory;
use crate::modules::ai::session_doc;
use crate::modules::case::file::{Draft as CaseDraft, Kind as CaseKind};
use crate::titlebar::TabId;
use crate::{tabmenu, App, Message};

/// What became of a session's history, for the request log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kept {
    Dropped,
    NoCase,
    Saved,
    Offered,
}

impl Kept {
    fn id(self) -> &'static str {
        match self {
            Kept::Dropped => "dropped",
            Kept::NoCase => "no-case",
            Kept::Saved => "saved",
            Kept::Offered => "offered",
        }
    }
}

impl App {
    /// Ends the session of the acting window, if it has a live one.
    pub(crate) fn agent_end_session(&mut self, why: Why) -> Task<Message> {
        let live = self
            .w
            .agent
            .run
            .as_ref()
            .is_some_and(|run| run.ended.is_none());
        if !live {
            return Task::none();
        }
        // The panic button stopped everything already.
        let stop = if why == Why::Panic {
            Task::none()
        } else {
            self.agent_stop()
        };
        let Some(run) = self.w.agent.run.as_mut() else {
            return stop;
        };
        let (id, provider, rounds, commands) = (
            run.id,
            run.provider_label.clone(),
            run.rounds as u64,
            run.ran.len() as u64,
        );
        let task_line = run.task.clone();
        let mut messages = run.end(why, crate::clock::now_secs());
        let (task, kept) = self.agent_keep_history(id, &task_line, &messages, why);
        for message in &mut messages {
            message.content.zeroize();
        }
        // Counts only, never the conversation.
        self.ai_log_request(log::Entry {
            at: crate::clock::now_secs(),
            provider,
            model: "-".to_owned(),
            level: "-".to_owned(),
            purpose: "session".to_owned(),
            sent: rounds,
            received: commands,
            outcome: format!("end={} history={}", why.id(), kept.id()),
        });
        Task::batch([stop, task])
    }

    /// Whether a live session `run` has no pane left (its reach is empty).
    fn reach_gone(&self, run: &super::Run) -> bool {
        run.ended.is_none()
            && super::session::reach_is_empty(
                &run.targets.iter().map(|t| t.pane).collect::<Vec<_>>(),
                |pane| self.any_pane(pane).is_some(),
            )
    }

    /// Ends the sessions whose panes are all gone, in every window.
    pub(crate) fn agent_reach_check(&mut self) -> Task<Message> {
        let gone = |app: &App| {
            app.w
                .agent
                .run
                .as_ref()
                .is_some_and(|run| app.reach_gone(run))
        };
        if !self.windows().any(|win| {
            win.agent
                .run
                .as_ref()
                .is_some_and(|run| self.reach_gone(run))
        }) {
            return Task::none();
        }
        let mut tasks = Vec::new();
        self.for_each_window(|app| {
            if gone(app) {
                tasks.push(app.agent_end_session(Why::Reach));
            }
        });
        Task::batch(tasks)
    }

    /// The history of the session that just ended: by the setting, into the case file, an
    /// offer for the user, or nothing. The case file must be open; a session in which the model
    /// never answered has nothing to keep.
    fn agent_keep_history(
        &mut self,
        session: u64,
        task: &str,
        messages: &[ChatMessage],
        why: Why,
    ) -> (Task<Message>, Kept) {
        let keep = self.settings.agent.keep_history;
        let answered = messages.iter().any(|m| m.role == Role::Assistant);
        if keep == KeepHistory::Off || !answered {
            return (Task::none(), Kept::Dropped);
        }
        if !(self.case_on() && self.case.is_some()) {
            return (Task::none(), Kept::NoCase);
        }
        let (title, text) = self.session_entry(session, task, messages);
        let quitting = matches!(why, Why::Quit);
        match (keep, quitting) {
            (KeepHistory::Off, _) => (Task::none(), Kept::Dropped),
            (KeepHistory::Case, true) => {
                self.case_append_now(&title, &text);
                (Task::none(), Kept::Saved)
            }
            (KeepHistory::Case, false) => {
                let draft = case_draft(title, text);
                (self.case_append(vec![draft]), Kept::Saved)
            }
            // Patina ends: what the user answered in the quit dialog counts (a signal: no).
            (KeepHistory::Ask, true) => {
                if self.ai.session_docs.quit_save == Some(true) {
                    self.case_append_now(&title, &text);
                    (Task::none(), Kept::Saved)
                } else {
                    (Task::none(), Kept::Dropped)
                }
            }
            (KeepHistory::Ask, false) => {
                self.ai.session_docs.set_offer(Offer {
                    title,
                    text,
                    messages: messages.len().saturating_sub(1),
                });
                (Task::none(), Kept::Offered)
            }
        }
    }

    /// The entry for a session: its title and text, secrets replaced, within the cap.
    fn session_entry(
        &self,
        session: u64,
        task: &str,
        messages: &[ChatMessage],
    ) -> (String, String) {
        let provenance = self.agent_provenance(session);
        let body = session_doc::transcript(messages, session_doc::MAX_TRANSCRIPT - 2048);
        let (text, _) = session_doc::redact(&format!("{provenance}\n\n{body}"));
        let (text, _) =
            crate::modules::ai::toolcall::head_bytes(&text, session_doc::MAX_TRANSCRIPT);
        let (task, _) = session_doc::redact(task);
        let title = crate::modules::ai::ta(
            "session-entry-title",
            &[
                ("session", &session.to_string()),
                ("task", &crate::cleantext::one_line_max(&task, 60)),
            ],
        );
        (title, text)
    }

    /// Appends now, on this thread (Patina is ending: a task would not run any more).
    fn case_append_now(&mut self, title: &str, text: &str) {
        let Some(open) = self.case.as_ref() else {
            return;
        };
        let draft = case_draft(title.to_owned(), text.to_owned());
        if let Err(error) = crate::modules::case::file::store::append(
            &open.path,
            &draft,
            crate::clock::now_millis(),
        ) {
            ::log::warn!("the AI session could not be added to the case file: {error}");
        }
    }

    /// The answer of the card in the agent panel.
    pub(super) fn agent_offer_answer(&mut self, save: bool) -> Task<Message> {
        let Some(mut offer) = self.ai.session_docs.offer.take() else {
            return Task::none();
        };
        let task = if save && self.case_on() && self.case.is_some() {
            self.case_append(vec![case_draft(offer.title.clone(), offer.text.clone())])
        } else {
            if save {
                self.w.agent.notice = Some(crate::modules::ai::t("case-note-no-case").to_owned());
            }
            Task::none()
        };
        offer.wipe();
        task
    }

    /// Patina ends (every window): the sessions end, and the history that waits is saved only
    /// when the quit dialog was answered "Save". Nothing is left in memory.
    pub(crate) fn agent_quit_sessions(&mut self) {
        let mut tasks = Vec::new();
        self.for_each_window(|app| tasks.push(app.agent_end_session(Why::Quit)));
        drop(tasks);
        let save = self.ai.session_docs.quit_save == Some(true);
        if let Some(offer) = self.ai.session_docs.offer.take() {
            if save && self.case_on() && self.case.is_some() {
                self.case_append_now(&offer.title, &offer.text);
            }
            let mut offer = offer;
            offer.wipe();
        }
        self.ai.session_docs.clear();
    }

    /// Before Patina ends: with `keep_history = ask`, an open case file and a conversation that
    /// would be lost, the quit flow asks once. `tabs`: what the question closes when answered
    /// (none: the window).
    pub(crate) fn agent_quit_guard(&mut self, tabs: Vec<TabId>) -> Option<Task<Message>> {
        if self.settings.agent.keep_history != KeepHistory::Ask
            || self.ai.session_docs.quit_save.is_some()
            || !(self.case_on() && self.case.is_some())
        {
            return None;
        }
        let waiting = self
            .windows()
            .filter(|win| {
                win.agent.run.as_ref().is_some_and(|run| {
                    run.ended.is_none() && run.messages.iter().any(|m| m.role == Role::Assistant)
                })
            })
            .count()
            + usize::from(self.ai.session_docs.offer.is_some());
        if waiting == 0 {
            return None;
        }
        Some(self.ask_close(tabmenu::PendingClose::new(
            tabs,
            tabmenu::CloseWhy::AiHistory(waiting),
        )))
    }
}

fn case_draft(title: String, text: String) -> CaseDraft {
    CaseDraft {
        kind: Some(CaseKind::Note),
        title,
        text,
        ..CaseDraft::default()
    }
}
