// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina.json`: `decode(text)` and `encode(value)` for scripts. JSON `null` is
//! `patina.json.null` (a value that is not `nil`, so that arrays keep their holes).

use std::collections::BTreeMap;

use mlua::{Lua, MultiValue, Table, Value};

use super::sandbox::{limit_error, Shared};
use crate::limits::*;
use std::rc::Rc;

fn to_lua(lua: &Lua, v: &serde_json::Value, depth: usize) -> mlua::Result<Value> {
    if depth > MAX_LUA_DEPTH {
        return Err(mlua::Error::runtime("json: nested too deep"));
    }
    Ok(match v {
        serde_json::Value::Null => Value::NULL,
        serde_json::Value::Bool(b) => Value::Boolean(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        },
        serde_json::Value::String(s) => Value::String(lua.create_string(s)?),
        serde_json::Value::Array(a) => {
            let t = lua.create_table_with_capacity(a.len(), 0)?;
            for (i, x) in a.iter().enumerate() {
                t.raw_set(i + 1, to_lua(lua, x, depth + 1)?)?;
            }
            Value::Table(t)
        }
        serde_json::Value::Object(o) => {
            let t = lua.create_table_with_capacity(0, o.len())?;
            for (k, x) in o {
                t.raw_set(lua.create_string(k)?, to_lua(lua, x, depth + 1)?)?;
            }
            Value::Table(t)
        }
    })
}

fn from_lua(v: &Value, depth: usize) -> Result<serde_json::Value, String> {
    if depth > MAX_LUA_DEPTH {
        return Err("nested too deep (or a table that contains itself)".into());
    }
    Ok(match v {
        Value::Nil => serde_json::Value::Null,
        v if v.is_null() => serde_json::Value::Null,
        Value::Boolean(b) => (*b).into(),
        Value::Integer(i) => (*i).into(),
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .ok_or("a number that is not finite")?
            .into(),
        Value::String(s) => s
            .to_str()
            .map_err(|_| "a string that is not UTF-8")?
            .to_owned()
            .into(),
        Value::Table(t) => table(t, depth)?,
        other => return Err(format!("a {} cannot be written as JSON", other.type_name())),
    })
}

/// An array when the keys are 1..n, else an object with text keys (in key order); `{}` is `[]`.
fn table(t: &Table, depth: usize) -> Result<serde_json::Value, String> {
    let n = t.raw_len();
    let mut count = 0usize;
    let mut array = true;
    let mut object = BTreeMap::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| e.to_string())?;
        count += 1;
        if count > MAX_LUA_LIST {
            return Err("too many entries".into());
        }
        match &k {
            Value::Integer(i) if usize::try_from(*i).is_ok_and(|i| (1..=n).contains(&i)) => {}
            _ => array = false,
        }
        let key = match k {
            Value::String(s) => s
                .to_str()
                .map_err(|_| "a key that is not UTF-8")?
                .to_owned(),
            Value::Integer(i) => i.to_string(),
            other => return Err(format!("a key that is a {}", other.type_name())),
        };
        object.insert(key, from_lua(&v, depth + 1)?);
    }
    if array && count == n {
        let items = (1..=n)
            .map(|i| {
                t.raw_get::<Value>(i)
                    .map_err(|e| e.to_string())
                    .and_then(|v| from_lua(&v, depth + 1))
            })
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(items.into());
    }
    Ok(serde_json::Value::Object(object.into_iter().collect()))
}

pub(super) fn table_of(lua: &Lua, shared: &Rc<Shared>) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    let sh = shared.clone();
    t.set(
        "decode",
        lua.create_function(move |lua, text: mlua::LuaString| {
            let text = text.as_bytes();
            if text.len() > MAX_LUA_JSON {
                return Ok(MultiValue::from_vec(vec![
                    Value::Nil,
                    Value::String(lua.create_string("json: the text is too long")?),
                ]));
            }
            if !sh.spend((text.len() / 8) as u64) {
                return Err(limit_error());
            }
            match serde_json::from_slice::<serde_json::Value>(&text) {
                Ok(v) => Ok(MultiValue::from_vec(vec![to_lua(lua, &v, 0)?])),
                Err(e) => Ok(MultiValue::from_vec(vec![
                    Value::Nil,
                    Value::String(lua.create_string(format!("json: {e}"))?),
                ])),
            }
        })?,
    )?;
    let sh = shared.clone();
    t.set(
        "encode",
        lua.create_function(move |lua, v: Value| {
            let v = from_lua(&v, 0).map_err(|e| mlua::Error::runtime(format!("json: {e}")))?;
            let out = serde_json::to_string(&v)
                .map_err(|e| mlua::Error::runtime(format!("json: {e}")))?;
            if out.len() > MAX_LUA_STRING {
                return Err(mlua::Error::runtime("json: the text is too long"));
            }
            if !sh.spend((out.len() / 8) as u64) {
                return Err(limit_error());
            }
            lua.create_string(out)
        })?,
    )?;
    t.set("null", Value::NULL)?;
    Ok(t)
}
