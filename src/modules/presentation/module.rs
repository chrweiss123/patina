// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `presentation` module: the command that switches the mode (with its
//! shortcut), and what happens when the module goes off.
//!
//! Switched off, the module has no command, shortcut, button, menu or settings section. Presentation
//! mode that is on at that moment is ended at once, with a notice: the masking is never left
//! running without its switch, and it is never silently dropped either. Presentation mode is not
//! saved, so it cannot come back "on" from a file.

use patina_docks::Contributions;

use super::ID;
use crate::modules::{binding, command, mt, Builtin};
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
            "presentation.toggle",
            "commands.invoke",
            "",
            false,
        )],
        bindings: binding("presentation.toggle", "ctrl+shift+alt+p")
            .into_iter()
            .collect(),
        ..Contributions::default()
    }
}

/// The command of the module: presentation mode on or off.
fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    (id == "presentation.toggle").then(|| app.present_toggle())
}

/// Switched off: the mode ends now if it was on (its masking stops with a notice, not silently),
/// and the menu of the button closes. The setting (what is masked) stays.
fn on_disable(app: &mut App) {
    app.present.menu = None;
    if app.present.on {
        let _ = app.present_toggle();
        // A notice, not a toast: the notice of the switch ("… is off") would replace a toast.
        app.add_notice(mt(ID, "notice-ended").to_owned());
    }
}
