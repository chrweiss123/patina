// SPDX-License-Identifier: GPL-3.0-or-later
//! The string functions of the script that must not be the C ones: `find`, `match`, `gmatch`,
//! `gsub` (a step budget and the clock, see `pattern.rs`) and `rep` (a size limit).

use std::cell::Cell;
use std::rc::Rc;

use mlua::{Function, Lua, MultiValue, Table, Value};

use super::pattern::{no_specials, Captured, Matcher, Meter, Stop};
use super::sandbox::{limit_error, Shared};
use crate::limits::*;

struct Clock(Rc<Shared>);

impl Meter for Clock {
    fn over(&mut self) -> bool {
        self.0.over()
    }
}

type M<'a> = Matcher<'a, Clock>;

fn matcher<'a>(shared: &Rc<Shared>, src: &'a [u8], pat: &'a [u8]) -> M<'a> {
    Matcher::new(src, pat, LUA_PATTERN_STEPS, Clock(shared.clone()))
}

/// What a matcher cost goes into the fuel of the call.
fn charge(shared: &Shared, m: &M) -> mlua::Result<()> {
    if shared.spend(m.spent()) {
        Ok(())
    } else {
        Err(limit_error())
    }
}

fn stop(shared: &Shared, s: Stop) -> mlua::Error {
    match s {
        Stop::Error(m) => mlua::Error::runtime(m),
        Stop::Steps => mlua::Error::runtime("pattern too complex (step limit)"),
        Stop::Time => {
            shared.over();
            limit_error()
        }
    }
}

/// `init` of the manual: 1-based, negative from the end; the 0-based index.
fn start_index(pos: Option<i64>, len: usize) -> usize {
    let pos = pos.unwrap_or(1);
    let one = if pos > 0 {
        usize::try_from(pos).unwrap_or(usize::MAX)
    } else if pos == 0 || pos < -i64::try_from(len).unwrap_or(i64::MAX) {
        1
    } else {
        len - usize::try_from(-pos).unwrap_or(0) + 1
    };
    one - 1
}

fn captured(lua: &Lua, c: Captured) -> mlua::Result<Value> {
    Ok(match c {
        Captured::Text(t) => Value::String(lua.create_string(t)?),
        Captured::Position(p) => Value::Integer(i64::try_from(p).unwrap_or(i64::MAX)),
    })
}

/// The captures of a match `s..e` (the whole match when the pattern has none).
fn push_captures(
    lua: &Lua,
    sh: &Shared,
    m: &M,
    s: usize,
    e: usize,
    out: &mut MultiValue,
) -> mlua::Result<()> {
    for i in 0..m.count(true) {
        out.push_back(captured(lua, m.get(i, s, e).map_err(|x| stop(sh, x))?)?);
    }
    Ok(())
}

fn find_aux(
    lua: &Lua,
    shared: &Rc<Shared>,
    find: bool,
    (s, p, init, plain): (mlua::LuaString, mlua::LuaString, Option<i64>, Option<Value>),
) -> mlua::Result<MultiValue> {
    let (src, pat) = (s.as_bytes(), p.as_bytes());
    let init = start_index(init, src.len());
    if init > src.len() {
        return Ok(MultiValue::from_vec(vec![Value::Nil]));
    }
    let plain = plain.is_some_and(|v| !matches!(v, Value::Nil | Value::Boolean(false)));
    if find && (plain || no_specials(&pat)) {
        shared.spend((src.len() / 64) as u64);
        return Ok(match memchr::memmem::find(&src[init..], &pat) {
            Some(i) => MultiValue::from_vec(vec![
                Value::Integer((init + i + 1) as i64),
                Value::Integer((init + i + pat.len()) as i64),
            ]),
            None => MultiValue::from_vec(vec![Value::Nil]),
        });
    }
    let (anchor, pat) = match pat.strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, &pat[..]),
    };
    let mut m = matcher(shared, &src, pat);
    let mut s1 = init;
    loop {
        m.reset();
        match m.run(s1, 0) {
            Err(x) => {
                charge(shared, &m).ok();
                return Err(stop(shared, x));
            }
            Ok(Some(e)) => {
                let mut out = MultiValue::new();
                if find {
                    out.push_back(Value::Integer((s1 + 1) as i64));
                    out.push_back(Value::Integer(e as i64));
                    push_captures_if(lua, shared, &m, s1, e, &mut out)?;
                } else {
                    push_captures(lua, shared, &m, s1, e, &mut out)?;
                }
                charge(shared, &m)?;
                return Ok(out);
            }
            Ok(None) => {}
        }
        s1 += 1;
        if anchor || s1 > src.len() {
            break;
        }
    }
    charge(shared, &m)?;
    Ok(MultiValue::from_vec(vec![Value::Nil]))
}

/// `find` returns captures only when the pattern has some.
fn push_captures_if(
    lua: &Lua,
    sh: &Shared,
    m: &M,
    s: usize,
    e: usize,
    out: &mut MultiValue,
) -> mlua::Result<()> {
    for i in 0..m.count(false) {
        out.push_back(captured(lua, m.get(i, s, e).map_err(|x| stop(sh, x))?)?);
    }
    Ok(())
}

fn gmatch(
    lua: &Lua,
    shared: &Rc<Shared>,
    (s, p, init): (mlua::LuaString, mlua::LuaString, Option<i64>),
) -> mlua::Result<Function> {
    let start = start_index(init, s.as_bytes().len()).min(s.as_bytes().len() + 1);
    let state = Cell::new((start, None::<usize>));
    let shared = shared.clone();
    lua.create_function(move |lua, ()| {
        let (src, pat) = (s.as_bytes(), p.as_bytes());
        let mut m = matcher(&shared, &src, &pat);
        let (mut at, last) = state.get();
        while at <= src.len() {
            m.reset();
            match m.run(at, 0) {
                Err(x) => {
                    charge(&shared, &m).ok();
                    return Err(stop(&shared, x));
                }
                Ok(Some(e)) if Some(e) != last => {
                    state.set((e, Some(e)));
                    let mut out = MultiValue::new();
                    push_captures(lua, &shared, &m, at, e, &mut out)?;
                    charge(&shared, &m)?;
                    return Ok(out);
                }
                Ok(_) => at += 1,
            }
        }
        state.set((at, last));
        charge(&shared, &m)?;
        Ok(MultiValue::from_vec(vec![Value::Nil]))
    })
}

fn too_big() -> mlua::Error {
    mlua::Error::runtime("the resulting string is too large")
}

fn gsub(
    lua: &Lua,
    shared: &Rc<Shared>,
    (s, p, repl, max): (mlua::LuaString, mlua::LuaString, Value, Option<i64>),
) -> mlua::Result<MultiValue> {
    let (src, pat) = (s.as_bytes(), p.as_bytes());
    let (anchor, pat) = match pat.strip_prefix(b"^") {
        Some(rest) => (true, rest),
        None => (false, &pat[..]),
    };
    if !matches!(
        repl,
        Value::String(_)
            | Value::Integer(_)
            | Value::Number(_)
            | Value::Table(_)
            | Value::Function(_)
    ) {
        return Err(mlua::Error::runtime(
            "bad argument #3 to 'gsub' (string/function/table expected)",
        ));
    }
    let max = max.unwrap_or(
        i64::try_from(src.len())
            .unwrap_or(i64::MAX)
            .saturating_add(1),
    );
    let mut m = matcher(shared, &src, pat);
    let mut out: Vec<u8> = Vec::new();
    let (mut at, mut last, mut n) = (0usize, None::<usize>, 0i64);
    while n < max {
        m.reset();
        let e = match m.run(at, 0) {
            Ok(e) => e,
            Err(x) => {
                charge(shared, &m).ok();
                return Err(stop(shared, x));
            }
        };
        match e {
            Some(e) if Some(e) != last => {
                n += 1;
                add_value(lua, shared, &m, &repl, at, e, &mut out)?;
                at = e;
                last = Some(e);
            }
            _ if at < src.len() => {
                out.push(src[at]);
                at += 1;
            }
            _ => break,
        }
        if out.len() > MAX_LUA_STRING {
            return Err(too_big());
        }
        if anchor {
            break;
        }
    }
    out.extend_from_slice(&src[at.min(src.len())..]);
    if out.len() > MAX_LUA_STRING {
        return Err(too_big());
    }
    charge(shared, &m)?;
    shared.spend((out.len() / 64) as u64);
    Ok(MultiValue::from_vec(vec![
        Value::String(lua.create_string(&out)?),
        Value::Integer(n),
    ]))
}

fn add_value(
    lua: &Lua,
    shared: &Rc<Shared>,
    m: &M,
    repl: &Value,
    s: usize,
    e: usize,
    out: &mut Vec<u8>,
) -> mlua::Result<()> {
    let whole = &m.whole(s, e);
    let value = match repl {
        Value::String(r) => return expand(shared, m, &r.as_bytes(), s, e, out),
        Value::Integer(_) | Value::Number(_) => {
            let r = lua
                .coerce_string(repl.clone())?
                .unwrap_or_else(|| lua.create_string("").unwrap());
            return expand(shared, m, &r.as_bytes(), s, e, out);
        }
        Value::Table(t) => {
            let key = captured(lua, m.get(0, s, e).map_err(|x| stop(shared, x))?)?;
            t.get::<Value>(key)?
        }
        Value::Function(f) => {
            let mut args = MultiValue::new();
            push_captures(lua, shared, m, s, e, &mut args)?;
            f.call::<Value>(args)?
        }
        _ => Value::Nil,
    };
    match value {
        Value::Nil | Value::Boolean(false) => out.extend_from_slice(whole),
        Value::String(v) => out.extend_from_slice(&v.as_bytes()),
        v @ (Value::Integer(_) | Value::Number(_)) => {
            let v = lua
                .coerce_string(v)?
                .unwrap_or_else(|| lua.create_string("").unwrap());
            out.extend_from_slice(&v.as_bytes());
        }
        v => {
            return Err(mlua::Error::runtime(format!(
                "invalid replacement value (a {})",
                v.type_name()
            )))
        }
    }
    Ok(())
}

/// A replacement string: `%0` the whole match, `%1`..`%9` captures, `%%` a percent sign.
fn expand(
    shared: &Shared,
    m: &M,
    repl: &[u8],
    s: usize,
    e: usize,
    out: &mut Vec<u8>,
) -> mlua::Result<()> {
    let mut i = 0;
    while i < repl.len() {
        let c = repl[i];
        i += 1;
        if c != b'%' {
            out.push(c);
            continue;
        }
        let Some(&d) = repl.get(i) else {
            return Err(mlua::Error::runtime(
                "invalid use of '%' in replacement string",
            ));
        };
        i += 1;
        match d {
            b'%' => out.push(b'%'),
            b'0' => out.extend_from_slice(m.whole(s, e)),
            b'1'..=b'9' => match m
                .get(usize::from(d - b'1'), s, e)
                .map_err(|x| stop(shared, x))?
            {
                Captured::Text(t) => out.extend_from_slice(t),
                Captured::Position(p) => out.extend_from_slice(p.to_string().as_bytes()),
            },
            _ => {
                return Err(mlua::Error::runtime(
                    "invalid use of '%' in replacement string",
                ))
            }
        }
        if out.len() > MAX_LUA_STRING {
            return Err(too_big());
        }
    }
    Ok(())
}

fn rep(
    lua: &Lua,
    shared: &Shared,
    (s, n, sep): (mlua::LuaString, i64, Option<mlua::LuaString>),
) -> mlua::Result<mlua::LuaString> {
    if n <= 0 {
        return lua.create_string("");
    }
    let s = s.as_bytes();
    let sep = sep.map(|x| x.as_bytes().to_vec()).unwrap_or_default();
    let n = usize::try_from(n).unwrap_or(usize::MAX);
    let total = s
        .len()
        .checked_add(sep.len())
        .and_then(|u| u.checked_mul(n))
        .map(|t| t - sep.len())
        .filter(|&t| t <= MAX_LUA_STRING)
        .ok_or_else(too_big)?;
    if !shared.spend((total / 64) as u64) {
        return Err(limit_error());
    }
    let mut out = Vec::with_capacity(total);
    for i in 0..n {
        if i > 0 {
            out.extend_from_slice(&sep);
        }
        out.extend_from_slice(&s);
    }
    lua.create_string(&out)
}

/// The table `H.string` of the prelude.
pub(super) fn table(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let sh = shared.clone();
    t.set(
        "find",
        lua.create_function(move |l, a| find_aux(l, &sh, true, a))?,
    )?;
    let sh = shared.clone();
    t.set(
        "match",
        lua.create_function(move |l, a| find_aux(l, &sh, false, a))?,
    )?;
    let sh = shared.clone();
    t.set(
        "gmatch",
        lua.create_function(move |l, a| gmatch(l, &sh, a))?,
    )?;
    let sh = shared.clone();
    t.set("gsub", lua.create_function(move |l, a| gsub(l, &sh, a))?)?;
    let sh = shared.clone();
    t.set("rep", lua.create_function(move |l, a| rep(l, &sh, a))?)?;
    Ok(t)
}
