// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `files` module: the command that shows or hides the file panel with its
//! shortcut, and the stop of its work. The settings (`files.*`, `terminal.files_follow`) are the
//! rows of the settings table in the section `files` that this module owns: the page shows them
//! only while the module is on.
//!
//! Switched off, the panel is closed in every window and its state is dropped: that ends the
//! connection to an ssh host, forgets the listing and the open question. The follow timer runs
//! only while the panel is open, so nothing keeps running.

use patina_docks::Contributions;

use super::ID;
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
        commands: vec![command(ID, "files.toggle", "commands.invoke", "", false)],
        bindings: binding("files.toggle", "ctrl+shift+alt+f")
            .into_iter()
            .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    (id == "files.toggle").then(|| app.toggle_sidebar(Panel::Files))
}

/// Switched off: no window shows the panel, and what the panel held is dropped (the SFTP
/// connection ends with it). The setting values stay.
fn on_disable(app: &mut App) {
    for win in app.windows_mut() {
        if win.sidebar.shows(Panel::Files) {
            win.sidebar = Default::default();
        }
        win.files = Default::default();
    }
}
