// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `tunnels` module: the commands for the list of the ssh tunnels and for the
//! VPN of a pane, and the stop of everything the module started.
//!
//! The entries "SSH tunnels…" and "VPN for this pane…" of the pane menu have state-dependent
//! labels, so they stay menu entries of the core whose commands the module owns: the app hides
//! them with the module. The settings pages "Tunnels" and "VPN" belong to the module and are gone
//! while it is off; `tunnels.toml`, `vpn.toml`, the keys in the keyring and the settings stay.
//!
//! Switched off, every tunnel is asked to stop as with its "Stop" button (the ssh process gets
//! SIGTERM, SIGKILL after the grace time; the timer runs until they are gone), the list closes,
//! and every pane in a VPN gets a plain shell again (the VPN ends with the old shell; a program
//! that ran in it ends too). Nothing starts while the module is off.

use patina_docks::Contributions;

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
    on_enable: |_| {},
    on_disable,
    run,
};

fn contributes() -> Contributions {
    Contributions {
        commands: vec![
            command(ID, "tunnels.list", "tunnel.start", "tunnels.any", false),
            command(ID, "tunnels.vpn", "vpn.start", "", false),
        ],
        ..Contributions::default()
    }
}

/// The commands of the module (the registry has checked the rights and `when` already).
fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    Some(match id {
        "tunnels.list" => app.open_tunnel_list(None),
        "tunnels.vpn" => {
            let pane = app.focused().id;
            app.menu_message(crate::menu::Message::Vpn(pane))
        }
        _ => return None,
    })
}

/// Switched off: what runs ends, the data stays.
fn on_disable(app: &mut App) {
    app.stop_tunnels_gently();
    app.for_each_window(|app| app.w.tunnel_list = None);
    crate::focus::clear(crate::focus::Scope::Tunnels);
    let ended = app.vpn_stop_all();
    app.command_tasks.extend(ended);
    app.sync_header_pills();
}

impl App {
    /// Whether the module `tunnels` is on: tunnels and VPN start nothing otherwise.
    pub(crate) fn tunnels_on(&self) -> bool {
        self.modules.is_enabled(ID)
    }
}
