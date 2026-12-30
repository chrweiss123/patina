// SPDX-License-Identifier: GPL-3.0-or-later
//! The count hook that enforces fuel and the clock.
//!
//! The hook is the one place of this crate that talks to the Lua C API. It must not be the hook
//! of `mlua`: when that raises an error it clears the stack of the interrupted function from
//! inside the hook, and Lua then runs `__close` handlers of that function with hooks switched
//! off, so a handler with an endless loop would never be stopped. This hook raises with
//! `luaL_error`, like `lua.c` does, so the handlers run during the normal unwinding, with the
//! hook on, and the hook raises again in every one of them.

use std::ffi::{c_int, c_void};
use std::rc::Rc;

use mlua::ffi::{
    luaL_error, lua_Debug, lua_State, lua_pushlightuserdata, lua_rawgetp, lua_rawsetp, lua_sethook,
    lua_settop, lua_touserdata, LUA_MASKCOUNT, LUA_REGISTRYINDEX,
};

use super::sandbox::Shared;
use crate::limits::LUA_HOOK_COUNT;

/// The address of this static is the registry key of the pointer to the `Shared`.
static KEY: u8 = 0;

fn key() -> *const c_void {
    std::ptr::addr_of!(KEY).cast()
}

/// Installs the hook on `state`. The state keeps a raw pointer to `shared`; `remove` must run
/// before the `Rc` of the caller is dropped.
///
/// # Safety
/// `state` is a live Lua state that is only used on this thread.
pub(super) unsafe fn install(state: *mut lua_State, shared: &Rc<Shared>) {
    // SAFETY: `state` is live (the caller's promise); the pointer stays valid until `remove`,
    // and the hook reads it only while the state runs on this thread.
    unsafe {
        lua_pushlightuserdata(state, Rc::as_ptr(shared).cast_mut().cast());
        lua_rawsetp(state, LUA_REGISTRYINDEX, key());
        lua_sethook(
            state,
            Some(count_hook),
            LUA_MASKCOUNT,
            LUA_HOOK_COUNT as c_int,
        );
    }
}

/// Takes the hook off again.
///
/// # Safety
/// `state` is the live state `install` was called with.
pub(super) unsafe fn remove(state: *mut lua_State) {
    // SAFETY: `state` is live (the caller's promise).
    unsafe {
        lua_sethook(state, None, 0, 0);
        lua_pushlightuserdata(state, std::ptr::null_mut());
        lua_rawsetp(state, LUA_REGISTRYINDEX, key());
    }
}

/// True when the call is over its fuel, its time or already dead.
///
/// # Safety
/// `state` is the live state `install` was called with and `remove` has not run yet.
unsafe fn must_stop(state: *mut lua_State) -> bool {
    // SAFETY: a hook always has room for a few stack slots; the pointer was stored by
    // `install` from an `Rc<Shared>` that outlives the hook (see `remove`).
    let shared = unsafe {
        lua_rawgetp(state, LUA_REGISTRYINDEX, key());
        let p = lua_touserdata(state, -1).cast::<Shared>();
        lua_settop(state, -2);
        p.as_ref()
    };
    match shared {
        Some(s) => s.dead().is_some() || !s.spend(u64::from(LUA_HOOK_COUNT)) || s.over(),
        None => true,
    }
}

unsafe extern "C-unwind" fn count_hook(state: *mut lua_State, _ar: *mut lua_Debug) {
    // SAFETY: Lua calls the hook with its own live state, which `install` prepared.
    if unsafe { must_stop(state) } {
        // SAFETY: nothing with a destructor is alive in this frame, so the long jump of the
        // error cannot skip a drop.
        unsafe {
            luaL_error(state, c"the script reached a limit".as_ptr());
        }
    }
}
