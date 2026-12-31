// SPDX-License-Identifier: GPL-3.0-or-later
//! The Rust types of `wit/patina-plugin.wit` (API 7.1), generated.
#![allow(
    missing_docs,
    reason = "generated from the WIT file, which documents them"
)]
#![allow(clippy::all, reason = "generated code")]

wasmtime::component::bindgen!({
    path: "../../wit/patina-plugin.wit",
    world: "plugin",
    additional_derives: [Clone, PartialEq],
});
