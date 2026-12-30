// SPDX-License-Identifier: GPL-3.0-or-later
//! The `relay` module: remote access and live sharing on Patina's side (sharing a pane, pairing
//! devices, relays, the shells of paired devices, relay administration); the protocol is the
//! crate `patina-link` (`link/`, specified in `docs/protocol.md`). See `docs/modules.md` for how a
//! module is built.
//!
//! * `module.rs`: the manifest, what the module adds and how it stops;
//! * `share/`: live sharing; `devices/`: paired devices; `paths/`: relays, the remote end and
//!   the direct path; `team/`: relay administration; `shells_app.rs`: the kept shells of a device;
//! * `locales/{en,de}.ftl`: the module's own texts.
pub mod devices;
mod module;
pub mod paths;
pub mod share;
pub mod shells_app;
pub mod team;

pub(super) use module::MODULE;

#[cfg(test)]
mod tests;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "relay";
