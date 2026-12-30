// SPDX-License-Identifier: GPL-3.0-or-later
//! The `files` module: the file browser, a side panel with the files of the pane's folder, on this
//! computer or on an ssh host.
//!
//! * `module.rs`: the manifest, what the module adds and what it stops;
//! * `browser.rs`: the pure part (listing, SFTP session, copy, quoting of paths);
//! * `app.rs`: the panel of the sidebar and its jobs;
//! * `follow.rs`: the panel follows the folder of the focused pane;
//! * `locales/{en,de}.ftl`: the module's own texts.

pub(crate) mod app;
pub(crate) mod browser;
pub(crate) mod follow;
mod module;

pub(super) use module::MODULE;

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "files";

#[cfg(test)]
mod tests;
