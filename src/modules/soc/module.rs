// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `soc` module: its commands, and what happens when it goes off.
//!
//! Switched off, the module has no command, palette entry or settings section, the context menu
//! has no "Decode selection", "Find IOCs" or "Copy IOC", the terminal marks no indicator, and the
//! cards of the module (decoder, IOC search, timeline, triage) close. The settings, the triage
//! sets of the user and the allow list stay, and so does the evidence the case file already holds.
//!
//! "Copy IOC" and "Copy IOC defanged" are entries of the menu on a marked indicator only; their
//! `when` is `false` so that the palette does not offer them.

use iced::Task;
use patina_docks::Contributions;

use super::ID;
use crate::menu::BlockOp;
use crate::modules::{command, Builtin};
use crate::{App, Message};

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |app| {
        app.apply_ioc_marks();
        app.apply_log_highlight();
    },
    on_disable,
    run,
};

/// The commands: id and where it runs (`""`: everywhere).
const COMMANDS: &[(&str, &str)] = &[
    ("soc.timeline", ""),
    ("soc.triage", ""),
    ("soc.decode", "selection"),
    ("soc.iocs.find", ""),
    ("soc.iocs.block", "pane.block"),
    ("soc.iocs.copy", "false"),
    ("soc.iocs.copy-defanged", "false"),
];

fn contributes() -> Contributions {
    Contributions {
        commands: COMMANDS
            .iter()
            .map(|(id, when)| command(ID, id, "commands.invoke", when, false))
            .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    let pane = app.focused().id;
    Some(match id {
        "soc.timeline" => app.open_timeline(),
        "soc.triage" => app.open_triage(),
        "soc.decode" => app.open_decoder(pane),
        "soc.iocs.find" => app.open_iocs(pane),
        "soc.iocs.block" => app.palette_block_action(BlockOp::FindIocs),
        _ => return None,
    })
}

/// Switched off: the cards of the module close.
fn on_disable(app: &mut App) {
    app.soc_close_cards();
}
