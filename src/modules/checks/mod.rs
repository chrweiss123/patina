// SPDX-License-Identifier: GPL-3.0-or-later
//! The `checks` module: connection checks of host panes over ssh. See `docs/modules.md`.
//!
//! * `module.rs`: the manifest, what the module adds and what it stops;
//! * `engine.rs` (+ `engine/`): the pure part, the checks, their rules and the results;
//! * `profiles.rs` (+ `profiles/`): the device profiles that say what is checked;
//! * `settings.rs`: the page "Connection checks" of the settings window;
//! * `app.rs`: the app side (which panes, the runs on background threads, badge and card);
//! * `locales/{en,de}.ftl`: the module's own texts.

pub(crate) mod app;
pub mod de_check_profiles;
pub mod de_checks;
pub mod engine;
mod module;
pub mod profiles;
pub mod settings;
pub mod state;
pub(crate) mod state_app;

pub(super) use module::MODULE;

/// The module's id.
pub(crate) const ID: &str = "checks";
