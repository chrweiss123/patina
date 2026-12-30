// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `filler` module: the command "Insert the saved password" with its
//! shortcut (only at a prompt that hides its input), and the stop of the offer. It needs
//! `secrets`: the vault and the password managers are where its entries come from, so it goes off
//! before the vault is locked and wiped.

use patina_docks::Contributions;

use super::ID;
use crate::modules::{binding, command, Builtin};
use crate::{App, Message};
use iced::Task;

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &["secrets"],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |_| {},
    on_disable: |app| app.password_stop(),
    run,
};

fn contributes() -> Contributions {
    Contributions {
        commands: vec![command(
            ID,
            "filler.insert",
            "secrets.read",
            "pane.password_prompt",
            false,
        )],
        bindings: binding("filler.insert", "ctrl+shift+alt+k")
            .into_iter()
            .collect(),
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    (id == "filler.insert").then(|| app.password_shortcut())
}
