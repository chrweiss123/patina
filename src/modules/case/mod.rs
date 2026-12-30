// SPDX-License-Identifier: GPL-3.0-or-later
//! The `case` module: the evidence log, the case file and its timeline. See `docs/modules.md`.
//!
//! * `module.rs`: the manifest, the commands and what the module stops;
//! * `file/`: the case file (a chain of entries) with its store and export, pure;
//! * `evidence/`: the evidence log of a pane: format, redaction, store and export, pure;
//! * `card.rs`, `app.rs`: the card "Case file" and its work in the app;
//! * `evidence_list.rs`, `evidence_app.rs`: the card "Evidence logs" and the recording in the app;
//! * `de_*.rs`: the German texts of the module's own, keyed by the English text;
//! * `locales/{en,de}.ftl`: the texts of the manifest, the commands and the menu entry.

pub(crate) mod app;
pub mod card;
pub mod de_case;
pub mod de_evidence;
pub mod evidence;
pub(crate) mod evidence_app;
pub mod evidence_list;
pub mod file;
mod module;

pub(super) use module::{MENU_ENTRIES, MODULE};

/// The module's id, owner of its commands.
pub(crate) const ID: &str = "case";
