// SPDX-License-Identifier: GPL-3.0-or-later
//! The state of one call: a fresh Lua 5.4 with only `string`, `table`, `math` and `utf8` opened,
//! a hard memory limit, an instruction hook for fuel and the clock, and the prelude that builds
//! the script's world (see `prelude.lua`).
//!
//! The real globals are never handed to a script: it runs in a table `E` the prelude fills
//! (no `io`, `os`, `debug`, `package`, `dofile`, `loadfile`, `collectgarbage`, `print`, no
//! bytecode loader, no coroutines, no `__gc`). Limits end a call even inside `pcall`: the hook
//! raises again at every tick once a limit is hit, and the `pcall` the script sees asks the
//! host before it hands an error back.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use mlua::{
    chunk::ChunkMode, Function, HookTriggers, Lua, LuaOptions, MultiValue, StdLib, Table, Value,
    VmState,
};

use crate::limits::*;
use crate::wasm::Budget;

/// Which limit ended the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dead {
    Fuel,
    Time,
    Memory,
}

/// What the hook and the library functions of one call share.
pub(super) struct Shared {
    dead: Cell<Option<Dead>>,
    fuel: Cell<u64>,
    deadline: Instant,
}

impl Shared {
    pub fn new(b: &Budget) -> Shared {
        Shared {
            dead: Cell::new(None),
            fuel: Cell::new(b.fuel),
            deadline: Instant::now() + TICK * u32::try_from(b.ticks).unwrap_or(u32::MAX),
        }
    }

    pub fn dead(&self) -> Option<Dead> {
        self.dead.get()
    }

    pub fn kill(&self, why: Dead) {
        if self.dead.get().is_none() {
            self.dead.set(Some(why));
        }
    }

    /// Uses `n` units of fuel; false (and the call is dead) when there is not enough.
    pub fn spend(&self, n: u64) -> bool {
        let left = self.fuel.get();
        if left < n {
            self.fuel.set(0);
            self.kill(Dead::Fuel);
            false
        } else {
            self.fuel.set(left - n);
            true
        }
    }

    /// True when the call is dead or its time is over.
    pub fn over(&self) -> bool {
        if self.dead.get().is_some() {
            return true;
        }
        if Instant::now() >= self.deadline {
            self.kill(Dead::Time);
            return true;
        }
        false
    }
}

/// The error the hook and the checks raise; the host maps the call to its real reason.
pub(super) fn limit_error() -> mlua::Error {
    mlua::Error::runtime("the script reached a limit")
}

/// A state with the script's world built, ready for calls.
pub(super) struct Sandbox {
    pub lua: Lua,
    pub env: Table,
    pub entry: Function,
    pub shared: Rc<Shared>,
}

const PRELUDE: &str = include_str!("prelude.lua");

impl Sandbox {
    /// `host` makes the table of host functions (`host.rs`).
    pub fn new(
        budget: &Budget,
        host: impl FnOnce(&Lua, &Rc<Shared>) -> mlua::Result<Table>,
    ) -> mlua::Result<Sandbox> {
        let lua = Lua::new_with(
            StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::UTF8,
            LuaOptions::new(),
        )?;
        lua.set_memory_limit(budget.memory)?;
        let shared = Rc::new(Shared::new(budget));
        let hook = shared.clone();
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(LUA_HOOK_COUNT),
            move |_, _| {
                if hook.dead().is_some() || !hook.spend(u64::from(LUA_HOOK_COUNT)) || hook.over() {
                    Err(limit_error())
                } else {
                    Ok(VmState::Continue)
                }
            },
        )?;
        let h = host(&lua, &shared)?;
        let (env, entry): (Table, Function) = lua
            .load(PRELUDE)
            .set_name("=prelude")
            .set_mode(ChunkMode::Text)
            .into_function()?
            .call(h)?;
        Ok(Sandbox {
            lua,
            env,
            entry,
            shared,
        })
    }

    /// Calls `f(args)` through the entry function of the prelude.
    pub fn call(&self, f: &Function, args: MultiValue) -> Result<Value, Fail> {
        let mut all = MultiValue::with_capacity(args.len() + 1);
        all.push_back(Value::Function(f.clone()));
        all.extend(args);
        let out: MultiValue = match self.entry.call(all) {
            Ok(v) => v,
            Err(e) => return Err(self.fail_of(e)),
        };
        if let Some(d) = self.shared.dead() {
            return Err(Fail::Dead(d));
        }
        let mut it = out.into_iter();
        match it.next() {
            Some(Value::Boolean(true)) => Ok(it.next().unwrap_or(Value::Nil)),
            _ => {
                let kind = text(it.next());
                let (a, b) = (text(it.next()), text(it.next()));
                Err(match kind.as_deref() {
                    Some("plugin") => Fail::Plugin(a.unwrap_or_default(), b.unwrap_or_default()),
                    _ => Fail::Trap(a.unwrap_or_else(|| "the script stopped".into())),
                })
            }
        }
    }

    fn fail_of(&self, e: mlua::Error) -> Fail {
        if let Some(d) = self.shared.dead() {
            return Fail::Dead(d);
        }
        match e {
            mlua::Error::MemoryError(_) => Fail::Dead(Dead::Memory),
            e => Fail::Trap(e.to_string()),
        }
    }
}

fn text(v: Option<Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.to_string_lossy()),
        _ => None,
    }
}

/// Why a call into the script did not give a value.
#[derive(Debug)]
pub(super) enum Fail {
    Dead(Dead),
    /// An error table: its `code` and `message`.
    Plugin(String, String),
    Trap(String),
}

/// Compiles source text in the world of `env` (text only, never bytecode).
pub(super) fn compile(lua: &Lua, src: &[u8], name: &str, env: &Table) -> mlua::Result<Function> {
    lua.load(src)
        .set_name(name)
        .set_mode(ChunkMode::Text)
        .set_environment(env.clone())
        .into_function()
}
