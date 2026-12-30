// SPDX-License-Identifier: GPL-3.0-or-later
//! Lua values to the types of the WIT file and back. Everything is read with raw access (no
//! metamethod runs while a table is read) and with a depth and size bound, so a hostile table
//! costs the host little. Messages name the place (`views[1].title: ...`).

use mlua::{Lua, Table, Value};

use crate::limits::*;
use crate::wit::patina::plugin::types::*;

pub(super) type R<T> = Result<T, String>;

/// A table being read, and where it is (for messages).
pub(super) struct Obj<'a> {
    pub t: &'a Table,
    pub at: String,
}

fn kebab(s: &str) -> String {
    s.replace('_', "-")
}

pub(super) fn describe(v: &Value) -> &'static str {
    v.type_name()
}

impl<'a> Obj<'a> {
    pub fn new(t: &'a Table, at: impl Into<String>) -> Obj<'a> {
        Obj { t, at: at.into() }
    }

    pub fn path(&self, key: &str) -> String {
        format!("{}.{key}", self.at)
    }

    pub fn raw(&self, key: &str) -> R<Value> {
        self.t.raw_get(key).map_err(|e| e.to_string())
    }

    fn wrong<T>(&self, key: &str, want: &str, got: &Value) -> R<T> {
        Err(format!(
            "{}: expected {want}, got {}",
            self.path(key),
            describe(got)
        ))
    }

    pub fn opt_str(&self, key: &str) -> R<Option<String>> {
        match self.raw(key)? {
            Value::Nil => Ok(None),
            v => text_of(&v)
                .map(Some)
                .ok_or_else(|| self.wrong::<()>(key, "text", &v).unwrap_err()),
        }
    }

    pub fn str(&self, key: &str) -> R<String> {
        self.opt_str(key)?
            .ok_or_else(|| format!("{}: missing", self.path(key)))
    }

    pub fn str_or(&self, key: &str, default: &str) -> R<String> {
        Ok(self.opt_str(key)?.unwrap_or_else(|| default.to_owned()))
    }

    pub fn opt_bool(&self, key: &str) -> R<Option<bool>> {
        match self.raw(key)? {
            Value::Nil => Ok(None),
            Value::Boolean(b) => Ok(Some(b)),
            v => self.wrong(key, "true or false", &v),
        }
    }

    pub fn bool_or(&self, key: &str, default: bool) -> R<bool> {
        Ok(self.opt_bool(key)?.unwrap_or(default))
    }

    pub fn opt_f64(&self, key: &str) -> R<Option<f64>> {
        match self.raw(key)? {
            Value::Nil => Ok(None),
            Value::Integer(i) => Ok(Some(i as f64)),
            Value::Number(n) if n.is_finite() => Ok(Some(n)),
            v => self.wrong(key, "a number", &v),
        }
    }

    pub fn opt_f32(&self, key: &str) -> R<Option<f32>> {
        Ok(self.opt_f64(key)?.map(|n| n as f32))
    }

    pub fn f32_or(&self, key: &str, default: f32) -> R<f32> {
        Ok(self.opt_f32(key)?.unwrap_or(default))
    }

    pub fn opt_int(&self, key: &str) -> R<Option<i64>> {
        match self.raw(key)? {
            Value::Nil => Ok(None),
            Value::Integer(i) => Ok(Some(i)),
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => Ok(Some(n as i64)),
            v => self.wrong(key, "an integer", &v),
        }
    }

    /// An integer that fits `T`.
    pub fn opt_num<T: TryFrom<i64>>(&self, key: &str) -> R<Option<T>> {
        match self.opt_int(key)? {
            None => Ok(None),
            Some(i) => T::try_from(i)
                .map(Some)
                .map_err(|_| format!("{}: {i} is out of range", self.path(key))),
        }
    }

    pub fn num_or<T: TryFrom<i64>>(&self, key: &str, default: T) -> R<T> {
        Ok(self.opt_num(key)?.unwrap_or(default))
    }

    /// An enum by its name (`pane-header` or `pane_header`).
    pub fn opt_enum<E>(
        &self,
        key: &str,
        parse: fn(&str) -> Option<E>,
        names: &str,
    ) -> R<Option<E>> {
        match self.opt_str(key)? {
            None => Ok(None),
            Some(s) => parse(&kebab(&s))
                .map(Some)
                .ok_or_else(|| format!("{}: {s:?} is none of {names}", self.path(key))),
        }
    }

    pub fn enum_or<E>(
        &self,
        key: &str,
        parse: fn(&str) -> Option<E>,
        names: &str,
        default: E,
    ) -> R<E> {
        Ok(self.opt_enum(key, parse, names)?.unwrap_or(default))
    }

    /// A sub-table, or none when the field is nil.
    pub fn opt_table(&self, key: &str) -> R<Option<Table>> {
        match self.raw(key)? {
            Value::Nil => Ok(None),
            Value::Table(t) => Ok(Some(t)),
            v => self.wrong(key, "a table", &v),
        }
    }

    /// The array part of the field (empty when nil).
    pub fn list(&self, key: &str) -> R<Vec<Value>> {
        match self.opt_table(key)? {
            None => Ok(vec![]),
            Some(t) => array(&t, &self.path(key)),
        }
    }

    pub fn items(&self) -> R<Vec<Value>> {
        array(self.t, &self.at)
    }

    pub fn color(&self, key: &str) -> R<Option<Color>> {
        self.opt_enum(key, color_of, COLORS)
    }

    pub fn color_or(&self, key: &str) -> R<Color> {
        Ok(self.color(key)?.unwrap_or(Color::Default))
    }
}

/// A string or a number as text.
pub(super) fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => s.to_str().ok().map(|s| s.to_owned()),
        Value::Integer(i) => Some(i.to_string()),
        Value::Number(n) if n.is_finite() => Some(n.to_string()),
        _ => None,
    }
}

/// The elements 1..n of a table (raw), at most [`MAX_LUA_LIST`].
pub(super) fn array(t: &Table, at: &str) -> R<Vec<Value>> {
    let n = t.raw_len();
    if n > MAX_LUA_LIST {
        return Err(format!("{at}: more than {MAX_LUA_LIST} entries"));
    }
    (1..=n)
        .map(|i| t.raw_get::<Value>(i).map_err(|e| e.to_string()))
        .collect()
}

/// The table an element is, or a message naming the place.
pub(super) fn table_at<'v>(v: &'v Value, at: &str) -> R<&'v Table> {
    match v {
        Value::Table(t) => Ok(t),
        other => Err(format!("{at}: expected a table, got {}", describe(other))),
    }
}

macro_rules! names {
    ($fname:ident, $consts:ident, $t:ty, { $($s:literal => $v:expr),* $(,)? }) => {
        pub(super) fn $fname(s: &str) -> Option<$t> {
            match s { $($s => Some($v),)* _ => None }
        }
        pub(super) const $consts: &str = concat!($($s, " "),*);
    };
}

names!(color_of, COLORS, Color, {
    "default" => Color::Default, "dim" => Color::Dim, "accent" => Color::Accent,
    "success" => Color::Success, "warning" => Color::Warning, "danger" => Color::Danger,
    "info" => Color::Info, "yellow" => Color::Yellow, "orange" => Color::Orange,
    "purple" => Color::Purple,
});
names!(level_of, LEVELS, Level, {
    "debug" => Level::Debug, "info" => Level::Info, "warn" => Level::Warn, "error" => Level::Error,
});
names!(align_of, ALIGNS, Align, {
    "start" => Align::Start, "center" => Align::Center, "end" => Align::End,
});
names!(underline_of, UNDERLINES, Underline, {
    "none" => Underline::None, "solid" => Underline::Solid, "dotted" => Underline::Dotted,
    "dashed" => Underline::Dashed, "wavy" => Underline::Wavy,
});

/// `args` of a command: a table name to value, in key order (a Lua table has no order).
pub(super) fn string_map(t: &Table, at: &str) -> R<Vec<(String, String)>> {
    let mut out = Vec::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| e.to_string())?;
        if out.len() >= MAX_LUA_LIST {
            return Err(format!("{at}: too many entries"));
        }
        let k = text_of(&k).ok_or_else(|| format!("{at}: a key is not text"))?;
        let v = match &v {
            Value::Boolean(b) => b.to_string(),
            v => {
                text_of(v).ok_or_else(|| format!("{at}.{k}: expected text, got {}", describe(v)))?
            }
        };
        out.push((k, v));
    }
    out.sort();
    Ok(out)
}

/// A list of pairs `{{"k", "v"}, ...}` or a map.
pub(super) fn pairs_of(v: &Value, at: &str) -> R<Vec<(String, String)>> {
    let t = table_at(v, at)?;
    if t.raw_len() == 0 {
        return string_map(t, at);
    }
    array(t, at)?
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let at = format!("{at}[{}]", i + 1);
            let p = array(table_at(p, &at)?, &at)?;
            match p.as_slice() {
                [k, v] => Ok((
                    text_of(k).ok_or_else(|| format!("{at}: not text"))?,
                    text_of(v).ok_or_else(|| format!("{at}: not text"))?,
                )),
                _ => Err(format!("{at}: expected {{name, value}}")),
            }
        })
        .collect()
}

pub(super) fn value_to_wit(v: &Value, at: &str) -> R<Value_> {
    Ok(match v {
        Value::Boolean(b) => Value_::Flag(*b),
        Value::Integer(i) => Value_::Integer(*i),
        Value::Number(n) if n.is_finite() => Value_::Number(*n),
        Value::String(s) => Value_::Text(
            s.to_str()
                .map_err(|_| format!("{at}: not UTF-8"))?
                .to_owned(),
        ),
        other => {
            return Err(format!(
                "{at}: expected a setting value, got {}",
                describe(other)
            ))
        }
    })
}

/// The WIT `value`, under another name (the Lua `Value` is used here).
pub(super) type Value_ = crate::wit::patina::plugin::types::Value;

pub(super) fn value_to_lua(lua: &Lua, v: &Value_) -> mlua::Result<Value> {
    Ok(match v {
        Value_::Flag(b) => Value::Boolean(*b),
        Value_::Integer(i) => Value::Integer(*i),
        Value_::Number(n) => Value::Number(*n),
        Value_::Text(t) => Value::String(lua.create_string(t)?),
    })
}

pub(super) fn level_arg(s: &str) -> R<Level> {
    level_of(s).ok_or_else(|| format!("level: {s:?} is none of {LEVELS}"))
}
