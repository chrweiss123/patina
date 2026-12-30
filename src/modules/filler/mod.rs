// SPDX-License-Identifier: GPL-3.0-or-later
//! The `filler` module: the password filler. It offers the saved password at a prompt that hides
//! its input and types it only on a click or the shortcut. See `docs/modules.md`.
//!
//! * `module.rs`: the manifest, the command and shortcut, and what the module stops;
//! * `password.rs`: the parts without the app (what a prompt looks like, the choices, the checks);
//! * `app.rs`: the offer, its bar and the hand-over of the secret;
//! * `keyring.rs`: the system keyring as a store for the offer;
//! * `de_password.rs`: the German texts of the module's own, keyed by the English text;
//! * `locales/{en,de}.ftl`: the texts of the manifest and the command.

pub(crate) mod app;
pub mod de_password;
pub(crate) mod keyring;
mod module;
pub(crate) mod password;

pub(super) use module::MODULE;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "filler";
