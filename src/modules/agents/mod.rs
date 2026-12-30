// SPDX-License-Identifier: GPL-3.0-or-later
//! The `agents` module: coding agents such as claude or codex in a pane, and the notice when one
//! waits for you.
//!
//! * `module.rs`: the manifest, what the module stops;
//! * `detect.rs`: the pure part (the table of known agents, the tracker, the resume offer);
//! * `app.rs`: the app side (the timer, the mark and notice, the palette list, the resume bar);
//! * `locales/{en,de}.ftl`: the module's own texts.

pub(crate) mod app;
pub(crate) mod detect;
mod module;

pub(super) use module::MODULE;

/// The module's id.
pub(crate) const ID: &str = "agents";

/// A text of the module (`locales/<language>.ftl`) in the shown language.
pub(crate) fn t(id: &'static str) -> &'static str {
    crate::modules::mt(ID, id)
}

/// A text of the module with `{ $name }` arguments.
pub(crate) fn ta(id: &str, args: &[(&str, &str)]) -> String {
    crate::modules::mta(ID, id, args)
}

#[cfg(test)]
mod tests;
