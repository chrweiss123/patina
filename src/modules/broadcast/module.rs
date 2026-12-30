// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `broadcast` module: its commands with their shortcuts, and what happens
//! when it goes off.
//!
//! Switched off, the module has no command, shortcut, header button, menu, palette entry or settings
//! section, and nothing starts a broadcast: `App::set_ring` is the one place where a pane joins a
//! ring, and it refuses while the module is off. A broadcast that runs when the module goes off
//! ends at once in every window (typing reaches the focused pane alone from then on), its input
//! lines, menu, selection card and click mode close. The saved selections, the history file and the
//! settings stay, and so does the "left out" mark of each pane.
//!
//! A command's `when` is where it runs; where the palette used to offer a command in a narrower
//! place than it runs, the command now runs only there too.

use iced::Task;
use patina_docks::Contributions;

use super::menu::Choice;
use super::ID;
use crate::modules::{binding, command, Builtin};
use crate::{App, Message};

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

/// The commands: id and where it runs (`""`: everywhere).
const COMMANDS: &[(&str, &str)] = &[
    ("broadcast.menu", ""),
    ("broadcast.input.toggle", ""),
    ("broadcast.start.tab", "!broadcast.on"),
    (
        "broadcast.start.group",
        "!broadcast.on && broadcast.grouped",
    ),
    ("broadcast.stop", "broadcast.on"),
    ("broadcast.pick", ""),
    ("broadcast.click", ""),
    ("broadcast.result", "broadcast.on && broadcast.result"),
    ("broadcast.copy-hosts", "broadcast.on"),
    ("broadcast.pane.toggle", "pane.broadcast_member"),
];

fn contributes() -> Contributions {
    Contributions {
        commands: COMMANDS
            .iter()
            .map(|(id, when)| command(ID, id, "commands.invoke", when, false))
            .collect(),
        bindings: [
            binding("broadcast.menu", "ctrl+shift+b"),
            binding("broadcast.input.toggle", "ctrl+shift+i"),
        ]
        .into_iter()
        .flatten()
        .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    Some(match id {
        "broadcast.menu" => app.open_broadcast_menu(),
        "broadcast.input.toggle" => app.toggle_input_line(),
        "broadcast.start.tab" => app.broadcast_choice(Choice::AllInTab),
        "broadcast.start.group" => app.broadcast_choice(Choice::AllInGroup),
        "broadcast.stop" => app.broadcast_choice(Choice::Stop),
        "broadcast.pick" => app.broadcast_choice(Choice::Pick),
        "broadcast.click" => app.broadcast_choice(Choice::Click),
        "broadcast.result" => app.broadcast_choice(Choice::ShowResult),
        "broadcast.copy-hosts" => app.broadcast_choice(Choice::CopyHosts),
        "broadcast.pane.toggle" => {
            let pane = app.focused().id;
            app.toggle_excluded(pane);
            Task::none()
        }
        _ => return None,
    })
}

/// Switched off: every broadcast ends, in every tab and window.
fn on_disable(app: &mut App) {
    app.broadcast_end_all();
}
