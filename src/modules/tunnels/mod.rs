// SPDX-License-Identifier: GPL-3.0-or-later
//! The `tunnels` module: ssh tunnels and the VPN of a single pane, both started only by the user.
//! See `docs/modules.md` for how a module is built.
//!
//! * `module.rs`: the manifest, what the module adds and how it stops;
//! * `ssh/`: the tunnel list file, the ssh command line and the probes (pure);
//! * `app.rs`, `list.rs`, `page.rs`: the running tunnels, their list and the "Tunnels" page;
//! * `vpn/`, `vpn_app.rs`, `vpn_page.rs`: the VPN profiles, the namespace helper, the panes in a
//!   VPN and the "VPN" page;
//! * `locales/{en,de}.ftl`: the module's own texts.

pub(crate) mod app;
pub(crate) mod list;
mod module;
pub(crate) mod page;
pub(crate) mod ssh;
pub(crate) mod vpn;
pub(crate) mod vpn_app;
pub(crate) mod vpn_page;

pub(super) use module::MODULE;

#[cfg(test)]
mod tests;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "tunnels";
