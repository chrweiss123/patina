// SPDX-License-Identifier: GPL-3.0-or-later
//! The `clipboard` module: Patina's own recent copies, kept in memory for a while and chosen again
//! from the command palette. This is the model of a module that has moved into its folder:
//!
//! * `module.rs`: the manifest, what the module adds and what it starts and stops;
//! * `history.rs`: the pure part (the list of copies, the secret check);
//! * `app.rs`: the app side (offering copies, expiring them, the list);
//! * `locales/{en,de}.ftl`: the module's own texts.

mod app;
pub mod history;
mod module;

pub(super) use module::MODULE;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "clipboard";
