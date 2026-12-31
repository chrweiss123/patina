// SPDX-License-Identifier: GPL-3.0-or-later
//! The manifest of the `relay` module: the commands to share a pane, to show the remote access
//! panel and the emergency stop, and the stop of everything that talks to the network.
//!
//! The entry "Share pane…" of the pane menu has a state-dependent label ("Shared pane…" while a
//! pane is shared), so it stays a menu entry of the core whose command (`relay.share.pane`) the
//! module owns: the app hides it with the module. The settings page "Remote access" (devices,
//! relays, sharing, relay administration) belongs to the module too: its settings section
//! `relay` and its page are gone while the module is off, its values stay.
//!
//! Switched off, the module closes what runs: shares, watched panes, pairing offers, guest
//! codes and device sessions end (the emergency stop), the remote end of this window stops and
//! with it every relay connection and every direct listener, a pairing that waits is dropped,
//! and the device key leaves the memory. The remote end of the session service (it serves the
//! kept shells while no window is open) reads `modules.toml` and stays down as well.

use patina_docks::Contributions;

use super::share::command::Msg;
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
            command(ID, "relay.share.pane", "share.start", "", false),
            // Both only show or end things: a policy against relays must not take them from the
            // user (the emergency stop works whatever the policy says), so no feature right.
            command(ID, "relay.panel", "commands.invoke", "", false),
            command(ID, "relay.stop", "commands.invoke", "", false),
        ],
        ..Contributions::default()
    }
}

/// The commands of the module (the registry has checked the rights and `when` already).
fn run(app: &mut App, id: &str) -> Option<Task<Message>> {
    Some(match id {
        "relay.share.pane" => app.share_message(Msg::Open(None)),
        "relay.panel" => app.share_message(Msg::ShowPanel),
        "relay.stop" => app.share_message(Msg::EmergencyStop),
        _ => return None,
    })
}

/// Switched off: everything ends cleanly, nothing listens any more. The data stays: the paired
/// devices, `relays.toml`, the keys in the keyring and the settings.
fn on_disable(app: &mut App) {
    // Shares, watched panes, offers, codes and device sessions end; the transport closes.
    let ended = app.share_message(Msg::EmergencyStop);
    app.command_tasks.push(ended);
    app.remote_devices_halt();
    app.remote_paths_halt();
    app.remote_shells_halt();
    // The panel of the module closes in every window.
    app.for_each_window(|app| {
        if app.w.sidebar.shows(crate::sidebar::Panel::Remote) {
            app.w.sidebar.open = None;
        }
    });
}

impl App {
    /// Whether the module `relay` is on: remote access and sharing do nothing otherwise.
    pub(crate) fn relay_on(&self) -> bool {
        self.modules.is_enabled(ID)
    }
}
