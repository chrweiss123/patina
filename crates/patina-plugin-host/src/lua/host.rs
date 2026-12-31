// SPDX-License-Identifier: GPL-3.0-or-later
//! The table `H` of the prelude: every function a script can reach in the host. Each one converts
//! its arguments, calls `Gated` (the one place that checks rights and sizes) and answers
//! `true, value` or `false, code, message`; `prelude.lua` turns the second form into a Lua error
//! with a table `{code=, message=}`.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use mlua::{FromLuaMulti, IntoLuaMulti, Lua, MultiValue, Table, Value};

use super::convert::*;
use super::sandbox::{limit_error, Dead, Shared};
use super::{contrib, strlib};
use crate::gate::{Allowed, Gated, Iface};
use crate::limits::*;
use crate::wit::patina::plugin::net;
use crate::wit::patina::plugin::types::{Error, ErrorCode};

/// The files of a plugin: names to texts.
pub type Files = BTreeMap<String, String>;

fn code(c: ErrorCode) -> &'static str {
    match c {
        ErrorCode::Denied => "denied",
        ErrorCode::NeedsApproval => "needs-approval",
        ErrorCode::NotFound => "not-found",
        ErrorCode::Invalid => "invalid",
        ErrorCode::TooLarge => "too-large",
        ErrorCode::Unavailable => "unavailable",
        ErrorCode::Failed => "failed",
    }
}

fn invalid(m: String) -> Error {
    Error {
        code: ErrorCode::Invalid,
        message: m,
    }
}

/// Registers `name` in `h`: `f` gets the converted arguments, its error becomes `false, code, message`.
fn reg<A, R>(
    lua: &Lua,
    h: &Table,
    name: &str,
    f: impl Fn(&Lua, A) -> Result<R, Error> + 'static,
) -> mlua::Result<()>
where
    A: FromLuaMulti,
    R: IntoLuaMulti,
{
    h.set(
        name,
        lua.create_function(move |lua, args: A| {
            let mut out = MultiValue::new();
            match f(lua, args) {
                Ok(r) => {
                    out.push_back(Value::Boolean(true));
                    out.extend(r.into_lua_multi(lua)?);
                }
                Err(e) => {
                    out.push_back(Value::Boolean(false));
                    out.push_back(Value::String(lua.create_string(code(e.code))?));
                    out.push_back(Value::String(lua.create_string(&e.message)?));
                }
            }
            Ok(out)
        })?,
    )
}

fn s(v: &mlua::LuaString) -> Result<String, Error> {
    v.to_str()
        .map(|s| s.to_owned())
        .map_err(|_| invalid("expected UTF-8 text".into()))
}

/// A value that is text or a number, as text (store values, texts of toasts, ...).
fn text(v: &Value, what: &str) -> Result<String, Error> {
    text_of(v).ok_or_else(|| invalid(format!("{what}: expected text, got {}", describe(v))))
}

fn bytes_of(v: &Value, what: &str) -> Result<Vec<u8>, Error> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        other => Ok(text(other, what)?.into_bytes()),
    }
}

fn texts(t: &Table, at: &str) -> Result<Vec<String>, Error> {
    array(t, at)
        .map_err(invalid)?
        .iter()
        .map(|v| text(v, at))
        .collect()
}

fn request(t: &Table) -> R<net::Request> {
    let o = Obj::new(t, "request");
    let method = match o.str_or("method", "get")?.to_ascii_lowercase().as_str() {
        "get" => net::Method::Get,
        "post" => net::Method::Post,
        "put" => net::Method::Put,
        "delete" => net::Method::Delete,
        other => {
            return Err(format!(
                "request.method: {other:?} is none of get post put delete"
            ))
        }
    };
    let headers = match o.raw("headers")? {
        Value::Nil => vec![],
        v => pairs_of(&v, "request.headers")?,
    };
    let secret_headers = o
        .list("secret_headers")?
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let at = format!("request.secret_headers[{}]", i + 1);
            let h = Obj::new(table_at(v, &at)?, at);
            Ok(net::SecretHeader {
                secret: h.str("secret")?,
                header: h.str("header")?,
                prefix: h.str_or("prefix", "")?,
            })
        })
        .collect::<R<_>>()?;
    let body = match o.raw("body")? {
        Value::Nil => None,
        Value::String(b) => Some(b.as_bytes().to_vec()),
        v => Some(
            text_of(&v)
                .ok_or("request.body: expected text")?
                .into_bytes(),
        ),
    };
    Ok(net::Request {
        target: o.str("target")?,
        method,
        path: o.str("path")?,
        headers,
        secret_headers,
        body,
    })
}

fn response_table(lua: &Lua, r: net::Response) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("status", r.status)?;
    let headers = lua.create_table()?;
    for (i, (k, v)) in r.headers.iter().enumerate() {
        let pair = lua.create_table()?;
        pair.set(1, lua.create_string(k)?)?;
        pair.set(2, lua.create_string(v)?)?;
        headers.set(i + 1, pair)?;
    }
    t.set("headers", headers)?;
    t.set("body", lua.create_string(&r.body)?)?;
    Ok(t)
}

fn module_name(name: &str) -> Option<String> {
    let ok = !name.is_empty()
        && name.len() <= 128
        && name.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
        })
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..");
    ok.then(|| format!("{}.lua", name.replace('.', "/")))
}

/// Everything `prelude.lua` needs from the host.
pub(super) fn build(
    lua: &Lua,
    shared: &Rc<Shared>,
    gated: &Arc<Gated>,
    files: &Arc<Files>,
    allowed: &Allowed,
) -> mlua::Result<Table> {
    let h = lua.create_table()?;
    h.set("string", strlib::table(lua, shared)?)?;
    h.set("json", super::json::table_of(lua, shared)?)?;
    h.set("max_move", MAX_LUA_MOVE)?;
    h.set("max_sort", MAX_LUA_SORT)?;
    let (a, all) = (lua.create_table()?, lua.create_table()?);
    for i in Iface::ALL {
        all.set(i.name(), true)?;
        if allowed.contains(i) {
            a.set(i.name(), true)?;
        }
    }
    h.set("allowed", a)?;
    h.set("interfaces", all)?;

    // Limits: an error a script caught is looked at before it is handed back.
    let sh = shared.clone();
    h.set(
        "failed",
        lua.create_function(move |_, err: Value| {
            if is_memory_error(&err) {
                sh.kill(Dead::Memory);
            }
            if sh.over() {
                Err(limit_error())
            } else {
                Ok(())
            }
        })?,
    )?;
    let sh = shared.clone();
    h.set(
        "is_dead",
        lua.create_function(move |_, err: Value| {
            if is_memory_error(&err) {
                sh.kill(Dead::Memory);
            }
            Ok(sh.dead().is_some())
        })?,
    )?;

    // Text only, from memory: the one loader of the script.
    let sh = shared.clone();
    h.set(
        "load",
        lua.create_function(
            move |lua, (chunk, name, env): (mlua::LuaString, Option<String>, Table)| {
                let src = chunk.as_bytes();
                if src.len() > MAX_LUA_FILE {
                    return Ok((Value::Nil, Some("the chunk is too long".to_owned())));
                }
                if !sh.spend((src.len() / 16) as u64) {
                    return Err(limit_error());
                }
                let name: String = name.unwrap_or_default().chars().take(40).collect();
                match super::sandbox::compile(lua, &src, &format!("={name}"), &env) {
                    Ok(f) => Ok((Value::Function(f), None)),
                    Err(e) => Ok((Value::Nil, Some(e.to_string()))),
                }
            },
        )?,
    )?;
    let (sh, files) = (shared.clone(), files.clone());
    h.set(
        "module",
        lua.create_function(move |lua, (name, env): (String, Table)| {
            let file = module_name(&name)
                .ok_or_else(|| mlua::Error::runtime(format!("bad module name {name:?}")))?;
            let src = files.get(&file).ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "module '{name}' not found in the plugin package ({file})"
                ))
            })?;
            if !sh.spend((src.len() / 16) as u64) {
                return Err(limit_error());
            }
            super::sandbox::compile(lua, src.as_bytes(), &format!("={file}"), &env)
        })?,
    )?;

    let g = gated.clone();
    h.set(
        "log",
        lua.create_function(move |_, (level, message): (String, String)| {
            if let Ok(level) = level_arg(&level) {
                g.log(level, &message);
            }
            Ok(())
        })?,
    )?;
    let g = gated.clone();
    reg(lua, &h, "fetch", move |lua, req: Table| {
        let r = request(&req).map_err(invalid)?;
        let r = g.fetch(r)?;
        response_table(lua, r).map_err(|e| invalid(e.to_string()))
    })?;
    let g = gated.clone();
    reg(lua, &h, "store_get", move |lua, key: mlua::LuaString| {
        Ok(match g.store_get(&s(&key)?)? {
            Some(v) => Value::String(lua.create_string(&v).map_err(|e| invalid(e.to_string()))?),
            None => Value::Nil,
        })
    })?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "store_set",
        move |_, (key, value): (mlua::LuaString, Value)| {
            g.store_set(&s(&key)?, &bytes_of(&value, "value")?)
        },
    )?;
    let g = gated.clone();
    reg(lua, &h, "store_delete", move |_, key: mlua::LuaString| {
        g.store_delete(&s(&key)?)
    })?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "store_keys",
        move |lua, prefix: Option<mlua::LuaString>| {
            let prefix = prefix.map(|p| s(&p)).transpose()?.unwrap_or_default();
            lua.create_sequence_from(g.store_keys(&prefix)?)
                .map_err(|e| invalid(e.to_string()))
        },
    )?;
    let g = gated.clone();
    reg(lua, &h, "store_clear", move |_, ()| g.store_clear())?;
    let g = gated.clone();
    reg(lua, &h, "secret_has", move |_, name: mlua::LuaString| {
        g.secret_has(&s(&name)?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "secret_names", move |lua, ()| {
        lua.create_sequence_from(g.secret_names()?)
            .map_err(|e| invalid(e.to_string()))
    })?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "pane_read_text",
        move |_, (pane, lines): (u64, u32)| g.pane_read_text(pane, lines),
    )?;
    let g = gated.clone();
    reg(lua, &h, "pane_selection", move |_, pane: u64| {
        g.pane_selection(pane)
    })?;
    let g = gated.clone();
    reg(lua, &h, "pane_cwd", move |_, pane: u64| g.pane_cwd(pane))?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "pane_send_text",
        move |_, (pane, t): (u64, mlua::LuaString)| g.pane_send_text(pane, &s(&t)?),
    )?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "run_command",
        move |_, (id, args): (mlua::LuaString, Option<Table>)| {
            let args = match args {
                Some(t) => string_map(&t, "args").map_err(invalid)?,
                None => vec![],
            };
            g.run_command(&s(&id)?, &args)
        },
    )?;
    let g = gated.clone();
    reg(lua, &h, "events_subscribe", move |_, kinds: Table| {
        g.events_subscribe(&texts(&kinds, "kinds")?)
    })?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "events_publish",
        move |_, (name, data): (mlua::LuaString, Value)| {
            g.events_publish(&s(&name)?, &text(&data, "data")?)
        },
    )?;
    let g = gated.clone();
    reg(lua, &h, "toast", move |_, (level, t): (String, Value)| {
        g.toast(level_arg(&level).map_err(invalid)?, &text(&t, "text")?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "clipboard_write", move |_, t: Value| {
        g.clipboard_write(&text(&t, "text")?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "setting_get", move |lua, key: mlua::LuaString| {
        Ok(match g.setting_get(&s(&key)?)? {
            Some(v) => value_to_lua(lua, &v).map_err(|e| invalid(e.to_string()))?,
            None => Value::Nil,
        })
    })?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "setting_set",
        move |_, (key, v): (mlua::LuaString, Value)| {
            g.setting_set(&s(&key)?, value_to_wit(&v, "value").map_err(invalid)?)
        },
    )?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "timer_start",
        move |_, (id, ms, repeat): (mlua::LuaString, u32, Option<bool>)| {
            g.timer_start(&s(&id)?, ms, repeat.unwrap_or(true))
        },
    )?;
    let g = gated.clone();
    reg(lua, &h, "timer_cancel", move |_, id: mlua::LuaString| {
        g.timer_cancel(&s(&id)?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "register", move |_, t: Table| {
        g.register(contrib::contributions(&t).map_err(invalid)?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "refresh", move |_, id: mlua::LuaString| {
        g.refresh(&s(&id)?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "open_view", move |_, id: mlua::LuaString| {
        g.open_view(&s(&id)?)
    })?;
    let g = gated.clone();
    reg(lua, &h, "pane_host", move |lua, pane: u64| {
        Ok(match g.pane_host(pane)? {
            Some(host) => {
                let t = lua.create_table().map_err(|e| invalid(e.to_string()))?;
                let set = |k: &str, v: Value| t.set(k, v).map_err(|e| invalid(e.to_string()));
                set(
                    "name",
                    Value::String(
                        lua.create_string(&host.name)
                            .map_err(|e| invalid(e.to_string()))?,
                    ),
                )?;
                if let Some(user) = &host.user {
                    set(
                        "user",
                        Value::String(
                            lua.create_string(user)
                                .map_err(|e| invalid(e.to_string()))?,
                        ),
                    )?;
                }
                set(
                    "protocol",
                    Value::String(
                        lua.create_string(&host.protocol)
                            .map_err(|e| invalid(e.to_string()))?,
                    ),
                )?;
                if let Some(port) = host.port {
                    set("port", Value::Integer(i64::from(port)))?;
                }
                Value::Table(t)
            }
            None => Value::Nil,
        })
    })?;
    // No right, no error: the time and the language are open to every script.
    let g = gated.clone();
    h.set(
        "clock",
        lua.create_function(move |lua, ()| {
            let c = g.clock();
            let t = lua.create_table()?;
            t.set("unix", c.unix)?;
            t.set("utc_offset", c.utc_offset)?;
            t.set("zone", lua.create_string(&c.zone)?)?;
            Ok(t)
        })?,
    )?;
    let g = gated.clone();
    h.set(
        "language",
        lua.create_function(move |lua, ()| lua.create_string(g.language()))?,
    )?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "files_open",
        move |_, (id, title, ext): (mlua::LuaString, mlua::LuaString, Option<Table>)| {
            let ext = match ext {
                Some(t) => texts(&t, "extensions")?,
                None => vec![],
            };
            g.files_open(&s(&id)?, &s(&title)?, &ext)
        },
    )?;
    let g = gated.clone();
    reg(
        lua,
        &h,
        "files_save",
        move |_,
              (id, title, name, data): (
            mlua::LuaString,
            mlua::LuaString,
            mlua::LuaString,
            Value,
        )| { g.files_save(&s(&id)?, &s(&title)?, &s(&name)?, &bytes_of(&data, "data")?) },
    )?;
    let g = gated.clone();
    reg(lua, &h, "files_take", move |lua, id: mlua::LuaString| {
        Ok(match g.files_take(&s(&id)?)? {
            Some(v) => Value::String(lua.create_string(&v).map_err(|e| invalid(e.to_string()))?),
            None => Value::Nil,
        })
    })?;
    Ok(h)
}

/// What a script catches when memory runs out: the message of `lmem.c` when the allocator of Lua
/// refused, or an error of `mlua` (a library function of the host could not allocate).
fn is_memory_error(v: &Value) -> bool {
    fn deep(e: &mlua::Error) -> bool {
        match e {
            mlua::Error::MemoryError(_) => true,
            mlua::Error::CallbackError { cause, .. } | mlua::Error::WithContext { cause, .. } => {
                deep(cause)
            }
            _ => false,
        }
    }
    match v {
        Value::String(s) => s.as_bytes().as_ref() == b"not enough memory",
        Value::Error(e) => deep(e),
        _ => false,
    }
}
