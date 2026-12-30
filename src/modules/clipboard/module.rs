// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `clipboard` module: one command with its shortcut, an entry of the pane
//! menu, and the stop of its background work (the capture of copies). The setting "how long copies
//! are kept" is still the row `terminal.clipboard_history_minutes` of the settings table, in the
//! section `clipboard` that this module owns: the page shows it only while the module is on.

use patina_docks::{Contributions, MenuGroup, MenuItem};
use patina_ids::MsgRef;
use patina_when::When;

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
    on_disable,
    run,
};

fn contributes() -> Contributions {
    Contributions {
        commands: vec![command(
            ID,
            "clipboard.history",
            "clipboard.history",
            "",
            false,
        )],
        bindings: binding("clipboard.history", "ctrl+shift+alt+v")
            .into_iter()
            .collect(),
        menu: vec![MenuItem {
            id: "history".to_owned(),
            title: MsgRef::new("menu-history"),
            command: patina_ids::CommandId("clipboard.history".to_owned()),
            applies: When::always(),
            group: MenuGroup::Tools,
        }],
        ..Contributions::default()
    }
}

/// The command of the module: the list of the copies, in the palette.
fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    (id == "clipboard.history").then(|| app.open_clip_history())
}

/// Switched off: the copies kept so far are dropped at once (the capture stops by itself, it asks
/// whether the module is on). The setting stays.
fn on_disable(app: &mut App) {
    app.clips.borrow_mut().clear();
}
