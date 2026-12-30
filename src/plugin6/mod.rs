// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin packages of API 6 (Patina 3.0): the format of `plugin.toml`, the package file, its
//! signature, repositories and the install folder. The 2.x code in `crate::plugin` stays until
//! the app is wired to API 6; what is format-independent (the ustar reader, trust on first use,
//! repository addresses, hashes) is shared with it, not copied.
//!
//! - `manifest`: plugin.toml, read strictly.
//! - `sign`: hybrid Ed25519 + ML-DSA-87 signatures (the composite scheme of `patina-link`), key
//!   files and fingerprints.
//! - `archive`: the package (`.patina-plugin`, a plain ustar archive with a hash list and a
//!   signature), its limits, `open` and `pack`.
//! - `repo`: the signed list of a repository (`index.json`) of API 6 packages.
//! - `install`: the data folder: install, enable, disable, remove, and the consent record that
//!   is kept apart from the package.
//! - `registration`: `check_registration`, what `init` registers against `[docks]`.
//! - `component`: a component imports only what its rights open (without running it).
//! - `tool`: `patina --plugin-tool` for API 6.
//!
//! The app-facing errors are English text for authors and the log; the integrator maps the
//! variants to Fluent messages where the UI shows them.
// The app is wired to API 6 later (the integrator); until then only the tool uses this.
#![allow(dead_code, reason = "wired to the app by the integrator")]

pub mod archive;
pub mod manifest;
pub mod repo;
pub mod sign;

#[cfg(test)]
pub mod fixtures;

#[cfg(not(fuzzing))]
pub mod component;
#[cfg(not(fuzzing))]
pub mod install;
#[cfg(not(fuzzing))]
pub mod registration;
#[cfg(not(fuzzing))]
pub mod tool;

/// The name of the package file's manifest.
pub const MANIFEST: &str = "plugin.toml";
