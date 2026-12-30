// SPDX-License-Identifier: GPL-3.0-or-later
//! The `presentation` module: the command and shortcut that switch presentation mode, the status
//! button with its menu, and the settings section. The masking itself (`present.rs`,
//! `present_view.rs`, `present_app.rs`) is core security infrastructure and stays where it is:
//! it masks whether or not this module is on.
//!
//! * `module.rs`: the manifest; switching the module off ends presentation mode explicitly;
//! * `menu.rs`: the menu of the button (a right click);
//! * `settings.rs`: the rows of the settings page and the change of the mask;
//! * `app.rs`: the app side of the menu;
//! * `locales/{en,de}.ftl`: the module's own texts.

mod app;
pub(crate) mod menu;
mod module;
pub(crate) mod settings;

pub(super) use module::MODULE;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "presentation";

#[cfg(test)]
mod tests;
