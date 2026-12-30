// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `secrets` module: the command "Secret details…" and what the module
//! stops when it goes off. The page "Secrets" (`secrets.*` settings) is a section the module
//! owns in the core table: it is gone while the module is off, the values stay.
//!
//! Off means: the vault is locked and stays locked (the file is not touched), the password
//! managers lock with it, scripts are not served (the socket is closed and a request that still
//! arrives is refused), and no background answer can bring a key or a value back. The password
//! filler needs this module, so it goes off first.

use patina_docks::Contributions;

use super::app::Cmd;
use super::ID;
use crate::modules::{command, Builtin};
use crate::{App, Message};
use iced::Task;

pub(crate) const MODULE: Builtin = Builtin {
    id: ID,
    needs: &[],
    default_on: true,
    en: include_str!("locales/en.ftl"),
    de: include_str!("locales/de.ftl"),
    contributes,
    on_enable: |_| super::access::serve(),
    on_disable: |app| app.secrets_stop_all(),
    run,
};

fn contributes() -> Contributions {
    Contributions {
        commands: vec![command(ID, "secrets.details", "secrets.list", "", false)],
        ..Contributions::default()
    }
}

fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    (id == "secrets.details").then(|| app.secrets_command(Cmd::List))
}
