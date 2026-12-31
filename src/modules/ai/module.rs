// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `ai` module: the commands that show the assistant, its request log, the
//! documentation from blocks and the agent, with the shortcut of the assistant, and what stops
//! when the module goes off.
//!
//! * `ai.ask` and `ai.level` are entries of the pane context menu only (the palette never lists
//!   them), so they stay rows of the command table with this module as owner: the menu hides
//!   them with the module, the palette has no say.
//! * The settings are the rows of the section `ai` of the settings table (this module owns it);
//!   the page "AI assistant" belongs to the module (`Category::owner`), and so does the list of
//!   classification levels on the "Privacy" page.
//!
//! Switched off, nothing of it is left: every request under way is cancelled and no new one is
//! sent (the gate refuses), the chats, the agent's run and the documentation card are dropped
//! from memory, and the two sidebar panels close. What is stored stays: `ai.toml` (providers,
//! approvals), `ai-levels.toml`, the request log and the keys in the keyring.

use patina_docks::Contributions;

use super::agent::draft_app::Source;
use super::agent::session::DraftKind;
use super::{agent, docs_card, ID};
use crate::modules::{binding, command, Builtin};
use crate::sidebar::Panel;
use crate::{App, Message};
use iced::Task;

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |_| {},
    on_disable,
    run,
};

fn contributes() -> Contributions {
    Contributions {
        commands: vec![
            command(ID, "ai.toggle", "ai.chat", "", false),
            command(ID, "ai.log", "ai.chat", "", false),
            command(ID, "ai.docs", "ai.chat", "", false),
            command(ID, "ai.agent", "ai.agent.suggest", "", false),
            // Open to the user whatever the policy says (`commands_app::OPEN_TO_THE_USER`).
            command(ID, "ai.panic", "ai.agent.read", "", false),
            command(ID, "ai.agent.runbook", "ai.agent.read", "", false),
            command(ID, "ai.agent.hostnote", "ai.agent.read", "", false),
            command(ID, "ai.agent.runbook.case", "ai.agent.read", "", false),
            command(ID, "ai.agent.hostnote.case", "ai.agent.read", "", false),
        ],
        bindings: binding("ai.toggle", "ctrl+shift+alt+a")
            .into_iter()
            .chain(binding("ai.panic", "ctrl+shift+alt+s"))
            .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    Some(match id {
        "ai.toggle" => app.toggle_sidebar(Panel::Ai),
        "ai.log" => app.ai_show_log(),
        "ai.docs" => app.docs_message(docs_card::Msg::Open(None)),
        "ai.agent" => app.agent_message(agent::app::Msg::Open),
        "ai.panic" => app.agent_panic(),
        "ai.agent.runbook" => document(app, Source::Session, DraftKind::Runbook),
        "ai.agent.hostnote" => document(app, Source::Session, DraftKind::HostNote),
        "ai.agent.runbook.case" => document(app, Source::Case, DraftKind::Runbook),
        "ai.agent.hostnote.case" => document(app, Source::Case, DraftKind::HostNote),
        _ => return None,
    })
}

fn document(app: &mut App, source: Source, kind: DraftKind) -> Task<Message> {
    app.agent_message(agent::app::Msg::Document(source, kind))
}

/// Switched off: stop every run and request, drop what only lives in memory, close the panels.
/// The agent's command that still runs in a pane is ended the way the Stop button ends it.
fn on_disable(app: &mut App) {
    let mut tasks = Vec::new();
    // Nothing is kept: drafts and an offer for a history are dropped, wiped.
    app.ai.session_docs.clear();
    app.for_each_window(|app| {
        tasks.push(app.agent_stop());
        app.ai_forget_chat();
        if let Some(card) = app.w.docs.take() {
            if let Some(cancel) = &card.cancel {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
        app.w.agent = agent::State::default();
        // The semantic search sends its embeddings through the gate: its update ends here (what
        // is indexed so far is saved) and its answers on the way are dropped.
        tasks.push(app.search_stop(None));
        if matches!(
            app.w.sidebar.open,
            Some(Panel::Ai | Panel::Agent | Panel::Search)
        ) {
            app.close_sidebar();
        }
    });
    app.command_tasks.extend(tasks);
}
