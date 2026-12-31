// SPDX-License-Identifier: GPL-3.0-or-later
//! The file preview (module `preview`, pane kind `preview`): a read-only view of one file, on
//! this computer or on the pane's ssh host.
//!
//! * [`Document`] and [`parse`] (here, `text`, `tree`, `json`, `yaml`, `csv`, `markdown`): the
//!   bytes of a file become a model that holds no layout. Pure functions of bytes; every parser
//!   keeps hard limits (size, lines, depth, values, rows), so hostile files end in a refusal or
//!   a cut, never in a crash or a long wait.
//! * `source`: reading the bytes, locally or over SFTP, read only and bounded.
//! * `view`: the pane's content (header, body, footer).
//!
//! Formats: Markdown, PNG images, JSON, YAML, CSV/TSV, logs, other text; binary files show the
//! start as a hex dump. Other image formats are refused with a message: the decoder of the
//! terminal's own graphics handles PNG only.

#![allow(
    dead_code,
    reason = "the pane and its entry points are wired in when the layout tree plumbing lands"
)]

pub mod app;
pub mod csv;
pub mod doc;
pub mod json;
pub mod markdown;
mod module;
pub mod saved;
pub(crate) use module::settings_of;
pub(super) use module::MODULE;
pub(crate) use saved::PANE_KIND;
pub mod source;
pub mod text;
pub mod tree;
pub mod view;
pub mod yaml;

pub use doc::*;
