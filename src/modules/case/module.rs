// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `case` module: its commands and shortcuts, and what it stops when it goes
//! off. The settings section "Evidence logs" (`recording.*`) is owned by the module in the core
//! table, so the page is gone while it is off; the values stay. The logs and case files on disk
//! are never touched.

use patina_docks::Contributions;

use super::card::Cmd;
use super::ID;
use crate::modules::{binding, command, Builtin};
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
    on_disable: |app| app.case_stop_all(),
    run,
};

/// The context menu entries of the core that belong to this module (hidden while it is off).
pub(crate) const MENU_ENTRIES: &[&str] = &[
    "case.evidence.toggle",
    "blocks.copy-evidence",
    "blocks.add-to-case",
];

fn contributes() -> Contributions {
    let invoke = "commands.invoke";
    let mut commands = vec![command(
        ID,
        "case.evidence.toggle",
        "evidence.record",
        "pane.recordable",
        false,
    )];
    for id in [
        "case.open",
        "case.evidence.logs",
        "case.new",
        "case.list",
        "case.add.pane",
        "case.add.note",
        "case.add.bookmarks",
        "case.check",
        "case.export",
    ] {
        commands.push(command(ID, id, invoke, "", false));
    }
    Contributions {
        commands,
        bindings: [
            binding("case.evidence.toggle", "ctrl+shift+alt+l"),
            binding("case.open", "ctrl+shift+alt+c"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ..Contributions::default()
    }
}

/// The commands of the module (the rights and the `when` were checked by the caller).
fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    Some(match id {
        "case.evidence.toggle" => app.toggle_evidence_log_key(),
        "case.evidence.logs" => app.open_evidence_logs(),
        "case.open" => app.open_case_card(None),
        "case.new" => app.case_command(Cmd::New),
        "case.list" => app.case_command(Cmd::Open),
        "case.add.pane" => app.case_command(Cmd::AddPane),
        "case.add.note" => app.case_command(Cmd::AddNote),
        "case.add.bookmarks" => app.case_command(Cmd::AddBookmarks),
        "case.check" => app.case_command(Cmd::Check),
        "case.export" => app.case_command(Cmd::Export),
        _ => return None,
    })
}
