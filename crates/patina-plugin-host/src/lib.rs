// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin API 7 (7.1; components of 7.0 load too): the host of WebAssembly components (and, later, Lua scripts).
pub use patina_ids::PLUGIN_API;

pub mod api;
pub mod check;
mod compat70;
pub mod gate;
pub mod guest;
pub mod limits;
pub mod lua;
pub mod runtime;
pub mod wasm;
pub mod wit;

pub use gate::{Allowed, Gate, Gated, Iface, Permit, RightGate};
pub use guest::{dispatch, Call, CallError, CallResult, Guest, Reply};
pub use lua::LuaGuest;
pub use runtime::{LuaPlugin, Runtime, WasmPlugin};
pub use wasm::{check, check_bounded, check_component, engine, Budget, LoadError, WasmGuest};

#[cfg(test)]
mod tests;
