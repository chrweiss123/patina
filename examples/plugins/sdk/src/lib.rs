// SPDX-License-Identifier: MIT OR Apache-2.0
//! SDK for Patina plugins of API 7 (7.0 and 7.1; the 7.1 additions are marked in the docs).
//!
//! A plugin is a WebAssembly component of the world `plugin` (`wit/patina-plugin.wit`). Implement
//! [`Guest`] on a type, call `export_plugin!(MyPlugin)`, build for `wasm32-unknown-unknown` and
//! turn the module into a component with the `componentize` tool (see `examples/plugins/README.md`).
//!
//! What the plugin may call (`patina::plugin::*`, the `host` side) depends on the rights it asks
//! for in plugin.toml and the user grants; a call without the right returns the error `denied`.
//! Every call runs in a fresh instance: keep state in `store` or the settings, not in statics.

#[allow(
    missing_docs,
    clippy::all,
    unsafe_op_in_unsafe_fn,
    reason = "generated from wit/patina-plugin.wit, which documents it"
)]
#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../../wit/patina-plugin.wit",
        world: "plugin",
        pub_export_macro: true,
        export_macro_name: "export_plugin",
        default_bindings_module: "patina_plugin_sdk::bindings",
        additional_derives: [Clone, PartialEq],
    });
}

pub use bindings::export_plugin;
pub use bindings::patina::plugin::types::*;
pub use bindings::patina::plugin::{
    clipboard, commands, docks, env, events, files, log, net, panes, secrets, settings, store,
    timer, toast,
};
pub use bindings::Guest;

mod ui;
pub use ui::{contributions, item, span, Ui};
