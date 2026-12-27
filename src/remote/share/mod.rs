// SPDX-License-Identifier: GPL-3.0-or-later
//! Live sharing of a pane with paired devices and guests, the security status of every
//! remote connection and the emergency stop (see `docs/sharing.md`).
//!
//! * [`proto`]: the sharing messages inside an end-to-end session.
//! * [`screen`]: the shared screen, masked, as rows; the viewer's drawing of them.
//! * [`hub`]: the rules and the state, against the [`hub::Links`] and [`hub::Devices`] traits.
//! * [`status`]: the security status of a connection.
//! * [`lock`]: the screen lock (D-Bus), which ends guests.
//! * [`registry`]: the device store and the control on the registry of `remote/devices`.
//! * [`policy`], [`settings`]: the `[remote]` sharing keys and the `[sharing]` settings.
//! * [`command`]: the messages and palette entries.
//! * [`app`]: the application glue (menu, palette, panel, bar, read-only tab).

// shortcut: the transport (paths: `Links`, `Hub::receive`, `Hub::closed`) is wired at
// integration; remove this then.
#![cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the binary reaches only the `Unwired` stand-in for the transport until the connection layer is wired"
    )
)]

pub mod app;
pub mod command;
pub mod hub;
pub mod lock;
pub mod policy;
pub mod proto;
pub mod registry;
pub mod screen;
pub mod settings;
pub mod status;
