// SPDX-License-Identifier: GPL-3.0-or-later
//! The `soc` module: the tools for incident response in a terminal. See `docs/modules.md` for how
//! a module is built.
//!
//! * `module.rs`: the manifest: commands, what happens when it goes off;
//! * `decoder.rs`, `decoder_app.rs`, `decoder_card.rs`: decode a selection (Base64, hex, URL, JWT, …);
//! * `iocs.rs`, `iocs_app.rs`, `iocs_card.rs`: find indicators of compromise in a selection, the
//!   scrollback or a command block, and enrich them;
//! * `ioc_marks.rs`, `ioc_marks_app.rs`: the marks on indicators in the terminal text;
//! * `timeline.rs`, `timeline_app.rs`, `timeline_card.rs`: the timeline of all panes;
//! * `triage.rs`, `triage_app.rs`, `triage_card.rs`: the triage sets (read-only first-response
//!   commands);
//! * `locales/{en,de}.ftl`: the module's own texts.

mod app;
pub(crate) mod decoder;
pub(crate) mod decoder_app;
pub(crate) mod decoder_card;
pub(crate) mod ioc_marks;
pub(crate) mod ioc_marks_app;
pub(crate) mod iocs;
pub(crate) mod iocs_app;
pub(crate) mod iocs_card;
mod module;
#[cfg(test)]
mod tests;
pub(crate) mod timeline;
pub(crate) mod timeline_app;
pub(crate) mod timeline_card;
pub(crate) mod triage;
pub(crate) mod triage_app;
pub(crate) mod triage_card;

pub(super) use module::MODULE;

/// The id of the module.
pub(crate) const ID: &str = "soc";
