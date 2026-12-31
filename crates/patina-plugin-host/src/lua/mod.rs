// SPDX-License-Identifier: GPL-3.0-or-later
//! Lua scripts as [`Guest`]s.
//!
//! A script is a few source files of the plugin package (`main.lua` and the files it
//! `require`s). It sees the same imports as a WebAssembly component, as the table `patina`, and
//! reaches them only through [`Gated`]: the same rights, checked on every call, the same size
//! limits, the same budget (fuel is counted in Lua instructions, plus what library functions
//! cost), the same time limit and a memory limit.
//!
//! Every call runs in a fresh Lua state: `main.lua` runs again from the top and then the
//! function of the call (`init`, `on_event`, `view`, ...) is called. Nothing survives a call
//! except what the script keeps in `patina.store`. See `docs/plugins/src/lua.md`.

#[macro_use]
mod convert;
mod contrib;
#[cfg(fuzzing)]
pub mod fuzz;
mod hook;
mod host;
mod json;
mod pattern;
mod sandbox;
mod strlib;
mod tree;

use std::sync::Arc;

use mlua::{Lua, MultiValue, Table, Value};

use crate::gate::{Allowed, Gated};
use crate::guest::{CallError, CallResult, Guest};
use crate::limits::*;
use crate::wasm::{Budget, LoadError};
use crate::wit::patina::plugin::types::{
    Card, Error, ErrorCode, Event, HoverCtx, Mark, TreeChange, UiEvent, Value as WitValue, ViewSize,
};

pub use host::Files;
use sandbox::{Dead, Fail, Sandbox};

/// The entry file of a Lua plugin.
pub const MAIN: &str = "main.lua";

/// A Lua plugin: its source files and what it may import.
pub struct LuaGuest {
    files: Arc<Files>,
    allowed: Allowed,
    gated: Arc<Gated>,
    budget: Budget,
}

/// A file name of the package: `a-z 0-9 _ - . /`, ends with `.lua`, no `..`, no leading `/`.
fn valid_name(n: &str) -> bool {
    n.len() <= 128
        && n.ends_with(".lua")
        && !n.starts_with('/')
        && !n.contains("..")
        && !n.contains("//")
        && n.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.' | b'/')
        })
}

impl LuaGuest {
    /// Checks the files (names, sizes, `main.lua` present, every file parses) and keeps them
    /// ready for calls. `allowed` are the interfaces the plugin's rights open.
    pub fn load(
        files: Files,
        allowed: Allowed,
        gated: Arc<Gated>,
        budget: Budget,
    ) -> Result<LuaGuest, LoadError> {
        let invalid = |m: String| Err(LoadError::Invalid(m));
        if files.len() > MAX_LUA_FILES {
            return invalid(format!("more than {MAX_LUA_FILES} Lua files"));
        }
        if files.values().map(String::len).sum::<usize>() > MAX_LUA_TOTAL {
            return Err(LoadError::TooLarge);
        }
        if !files.contains_key(MAIN) {
            return invalid(format!("the package has no {MAIN}"));
        }
        // A scratch state with no library at all: it only parses (and so also refuses bytecode).
        let lua = Lua::new_with(mlua::StdLib::NONE, mlua::LuaOptions::new())
            .map_err(|e| LoadError::Invalid(e.to_string()))?;
        lua.set_memory_limit(budget.memory)
            .map_err(|e| LoadError::Invalid(e.to_string()))?;
        for (name, src) in &files {
            if !valid_name(name) {
                return invalid(format!("{name:?} is no valid file name"));
            }
            if src.len() > MAX_LUA_FILE {
                return Err(LoadError::TooLarge);
            }
            lua.load(src.as_str())
                .set_name(format!("={name}"))
                .set_mode(mlua::chunk::ChunkMode::Text)
                .into_function()
                .map_err(|e| LoadError::Invalid(first_line(&e.to_string())))?;
        }
        Ok(LuaGuest {
            files: Arc::new(files),
            allowed,
            gated,
            budget,
        })
    }

    /// Runs `main.lua` and then the global function `name` in a fresh state. A script without
    /// that function answers `Unsupported` when `required`, else the call does nothing.
    fn call<T>(
        &self,
        name: &str,
        required: bool,
        args: impl FnOnce(&Lua) -> mlua::Result<MultiValue>,
        answer: impl FnOnce(&Value) -> convert::R<T>,
    ) -> CallResult<T> {
        let sb = Sandbox::new(&self.budget, |lua, shared| {
            host::build(lua, shared, &self.gated, &self.files, &self.allowed)
        })
        .map_err(|e| CallError::Trap(first_line(&e.to_string())))?;
        let src = &self.files[MAIN];
        let main = sandbox::compile(&sb.lua, src.as_bytes(), &format!("={MAIN}"), &sb.env)
            .map_err(|e| CallError::Trap(first_line(&e.to_string())))?;
        sb.call(&main, MultiValue::new()).map_err(call_error)?;
        let f = match sb.env.raw_get::<Value>(name) {
            Ok(Value::Function(f)) => f,
            Ok(Value::Nil) if !required => return answer(&Value::Nil).map_err(CallError::Invalid),
            Ok(Value::Nil) => return Err(CallError::Unsupported),
            Ok(other) => {
                return Err(CallError::Trap(format!(
                    "{name} is a {}, not a function",
                    other.type_name()
                )))
            }
            Err(e) => return Err(CallError::Trap(first_line(&e.to_string()))),
        };
        let args = args(&sb.lua).map_err(|e| CallError::Trap(first_line(&e.to_string())))?;
        let v = sb.call(&f, args).map_err(call_error)?;
        answer(&v).map_err(CallError::Invalid)
    }
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(200).collect()
}

fn call_error(f: Fail) -> CallError {
    match f {
        Fail::Dead(Dead::Fuel) => CallError::OutOfFuel,
        Fail::Dead(Dead::Time) => CallError::TimeLimit,
        Fail::Dead(Dead::Memory) => CallError::OutOfMemory,
        Fail::Trap(m) => CallError::Trap(first_line(&m)),
        Fail::Plugin(code, message) => CallError::Plugin(Error {
            code: match code.as_str() {
                "denied" => ErrorCode::Denied,
                "needs-approval" => ErrorCode::NeedsApproval,
                "not-found" => ErrorCode::NotFound,
                "invalid" => ErrorCode::Invalid,
                "too-large" => ErrorCode::TooLarge,
                "unavailable" => ErrorCode::Unavailable,
                _ => ErrorCode::Failed,
            },
            message: message.chars().take(MAX_TEXT).collect(),
        }),
    }
}

fn table(lua: &Lua, fields: &[(&str, Value)]) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (k, v) in fields {
        t.raw_set(*k, v.clone())?;
    }
    Ok(t)
}

fn text(lua: &Lua, s: &str) -> mlua::Result<Value> {
    Ok(Value::String(lua.create_string(s)?))
}

fn opt_text(lua: &Lua, s: Option<&str>) -> mlua::Result<Value> {
    s.map_or(Ok(Value::Nil), |s| text(lua, s))
}

fn size_table(lua: &Lua, s: ViewSize) -> mlua::Result<Value> {
    Ok(Value::Table(table(
        lua,
        &[
            ("width", Value::Integer(s.width.into())),
            ("height", Value::Integer(s.height.into())),
        ],
    )?))
}

fn one(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![v]))
}

fn nothing(_: &Value) -> convert::R<()> {
    Ok(())
}

impl LuaGuest {
    /// `on_command`; `interactive`: the user started it (see `Gated::open_view`).
    fn command(
        &mut self,
        id: &str,
        args: &[(String, String)],
        interactive: bool,
    ) -> CallResult<()> {
        self.gated.set_interactive(interactive);
        let r = self.call(
            "on_command",
            true,
            |lua| {
                let a = lua.create_table()?;
                for (k, v) in args {
                    a.raw_set(lua.create_string(k)?, lua.create_string(v)?)?;
                }
                Ok(MultiValue::from_vec(vec![text(lua, id)?, Value::Table(a)]))
            },
            nothing,
        );
        self.gated.set_interactive(false);
        r
    }
}

impl Guest for LuaGuest {
    fn on_command(&mut self, id: &str, args: &[(String, String)]) -> CallResult<()> {
        self.command(id, args, true)
    }

    fn on_plugin_command(&mut self, id: &str, args: &[(String, String)]) -> CallResult<()> {
        self.command(id, args, false)
    }

    fn init(&mut self) -> CallResult<()> {
        self.gated.set_registering(true);
        let r = self.call("init", false, |_| Ok(MultiValue::new()), nothing);
        self.gated.set_registering(false);
        r
    }

    fn on_event(&mut self, e: &Event) -> CallResult<()> {
        // A one-shot timer that fired is not counted any more.
        if e.kind == "timer" {
            self.gated.timer_fired(&e.data);
        }
        self.call(
            "on_event",
            false,
            |lua| {
                one(Value::Table(table(
                    lua,
                    &[
                        ("kind", text(lua, &e.kind)?),
                        (
                            "pane",
                            e.pane.map_or(Value::Nil, |p| Value::Integer(p as i64)),
                        ),
                        ("data", text(lua, &e.data)?),
                    ],
                )?))
            },
            nothing,
        )
    }

    fn on_ui(&mut self, view: &str, event: &UiEvent) -> CallResult<()> {
        self.gated.set_interactive(true);
        let r = self.call(
            "on_ui",
            true,
            |lua| {
                let (kind, target, extra): (&str, _, Vec<(&str, Value)>) = match event {
                    UiEvent::Click(t) => ("click", t, vec![]),
                    UiEvent::Remove(t) => ("remove", t, vec![]),
                    UiEvent::Change(c) => {
                        ("change", &c.target, vec![("value", text(lua, &c.value)?)])
                    }
                    UiEvent::Toggle(t) => {
                        ("toggle", &t.target, vec![("open", Value::Boolean(t.open))])
                    }
                };
                let ev = table(
                    lua,
                    &[("kind", text(lua, kind)?), ("id", text(lua, &target.id)?)],
                )?;
                for (k, v) in extra {
                    ev.raw_set(k, v)?;
                }
                if let Some(it) = &target.item {
                    ev.raw_set(
                        "item",
                        table(
                            lua,
                            &[
                                ("list_id", text(lua, &it.list_id)?),
                                ("key", text(lua, &it.key)?),
                            ],
                        )?,
                    )?;
                }
                Ok(MultiValue::from_vec(vec![
                    text(lua, view)?,
                    Value::Table(ev),
                ]))
            },
            nothing,
        );
        self.gated.set_interactive(false);
        r
    }

    fn view(&mut self, id: &str, size: ViewSize) -> CallResult<TreeChange> {
        self.call(
            "view",
            true,
            |lua| {
                Ok(MultiValue::from_vec(vec![
                    text(lua, id)?,
                    size_table(lua, size)?,
                ]))
            },
            tree::tree_change,
        )
    }

    fn pane(&mut self, kind: &str, pane: u64, size: ViewSize) -> CallResult<TreeChange> {
        self.call(
            "pane",
            true,
            |lua| {
                Ok(MultiValue::from_vec(vec![
                    text(lua, kind)?,
                    Value::Integer(pane as i64),
                    size_table(lua, size)?,
                ]))
            },
            tree::tree_change,
        )
    }

    fn marks(&mut self, text_: &str) -> CallResult<Vec<Mark>> {
        self.call("marks", true, |lua| one(text(lua, text_)?), tree::marks)
    }

    fn hover(&mut self, id: &str, ctx: &HoverCtx) -> CallResult<Card> {
        self.call(
            "hover",
            true,
            |lua| {
                let c = table(
                    lua,
                    &[
                        (
                            "pane",
                            ctx.pane.map_or(Value::Nil, |p| Value::Integer(p as i64)),
                        ),
                        ("text", text(lua, &ctx.text)?),
                        ("data", opt_text(lua, ctx.data.as_deref())?),
                    ],
                )?;
                Ok(MultiValue::from_vec(vec![text(lua, id)?, Value::Table(c)]))
            },
            tree::card,
        )
    }

    fn settings_changed(&mut self, key: &str, value: &WitValue) -> CallResult<()> {
        self.call(
            "settings_changed",
            false,
            |lua| {
                Ok(MultiValue::from_vec(vec![
                    text(lua, key)?,
                    convert::value_to_lua(lua, value)?,
                ]))
            },
            nothing,
        )
    }
}
