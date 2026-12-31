// SPDX-License-Identifier: GPL-3.0-or-later
//! Values, kinds and the validation of a value by its kind.

use patina_ids::{MsgRef, ViewId};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Longest text a value may hold (bytes).
pub const MAX_TEXT: usize = 64 * 1024;
/// Most elements of one list.
pub const MAX_LIST: usize = 4096;
/// Deepest nesting of lists.
pub const MAX_DEPTH: usize = 4;
/// Longest path (bytes).
const MAX_PATH: usize = 4096;

/// A setting's value. A colour, chord, path or choice is a `Text`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    List(Vec<Value>),
}

/// One entry of a [`Kind::Choice`]: the stored text and the title shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub value: String,
    pub title: MsgRef,
    /// The name of a design token (`success`, `danger`, ...) the value is shown in; never a raw
    /// colour. Older data has none, and none is written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

impl Choice {
    pub fn new(value: &str, title: &str) -> Self {
        Self {
            value: value.to_owned(),
            title: MsgRef::new(title),
            color: None,
        }
    }

    /// The choice shown in the design token `color`.
    #[must_use]
    pub fn coloured(mut self, color: &str) -> Self {
        self.color = Some(color.to_owned());
        self
    }
}

/// What a setting holds and how it is edited.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Bool,
    Int {
        min: i64,
        max: i64,
        step: i64,
    },
    Float {
        min: f64,
        max: f64,
        step: f64,
    },
    /// `secret`: never written to the file, never shown in a search hit's value.
    Text {
        secret: bool,
        multiline: bool,
    },
    Choice(Vec<Choice>),
    List(Box<Kind>),
    /// `#rrggbb`, `#rrggbbaa` or the name of a design token (`accent`).
    Color,
    /// `ctrl+shift+t`; the empty text is "no shortcut".
    Chord,
    Path,
    /// A button that runs an action of the owner and holds no value (the value is the empty
    /// text). Plugin pages use it for a command of the plugin.
    Button(Option<MsgRef>),
    /// Rows the owner writes and the user only reads: the value is the rows as plain text (the
    /// owner's format, size limited like any text). Plugin pages use it for a list or tree.
    Tree,
    /// Drawn by the module (the view); any value that is plain data (size and depth limited).
    Custom(ViewId),
}

/// Why a value is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invalid {
    UnknownKey,
    /// A policy pins this setting.
    Locked,
    /// The policy cannot pin it (the item names no right).
    NotLockable,
    /// A secret text is never read from the file.
    Secret,
    WrongType {
        expected: &'static str,
    },
    OutOfRange {
        min: String,
        max: String,
    },
    NotFinite,
    NotAChoice,
    TooLong,
    TooMany,
    TooDeep,
    BadFormat(&'static str),
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Invalid::UnknownKey => f.write_str("unknown setting"),
            Invalid::Locked => f.write_str("locked by the system policy"),
            Invalid::NotLockable => f.write_str("cannot be pinned by a policy"),
            Invalid::Secret => f.write_str("a secret is never read from the settings file"),
            Invalid::WrongType { expected } => write!(f, "expected {expected}"),
            Invalid::OutOfRange { min, max } => write!(f, "must be between {min} and {max}"),
            Invalid::NotFinite => f.write_str("not a finite number"),
            Invalid::NotAChoice => f.write_str("not one of the choices"),
            Invalid::TooLong => f.write_str("too long"),
            Invalid::TooMany => f.write_str("too many elements"),
            Invalid::TooDeep => f.write_str("nested too deeply"),
            Invalid::BadFormat(what) => write!(f, "not a valid {what}"),
        }
    }
}
impl std::error::Error for Invalid {}

impl Kind {
    /// The value in its normal form (an integer for a float setting becomes a float, colours and
    /// chords are lower-cased), or why it is refused.
    pub fn validate(&self, v: &Value) -> Result<Value, Invalid> {
        check(self, v, 0)
    }
}

fn wrong(expected: &'static str) -> Invalid {
    Invalid::WrongType { expected }
}

fn check(kind: &Kind, v: &Value, depth: usize) -> Result<Value, Invalid> {
    if depth > MAX_DEPTH {
        return Err(Invalid::TooDeep);
    }
    match (kind, v) {
        (Kind::Bool, Value::Bool(_)) => Ok(v.clone()),
        (Kind::Bool, _) => Err(wrong("true or false")),
        (Kind::Int { min, max, .. }, Value::Int(i)) => {
            if (*min..=*max).contains(i) {
                Ok(v.clone())
            } else {
                Err(Invalid::OutOfRange {
                    min: min.to_string(),
                    max: max.to_string(),
                })
            }
        }
        (Kind::Int { .. }, _) => Err(wrong("a whole number")),
        (Kind::Float { min, max, .. }, Value::Float(_) | Value::Int(_)) => {
            let f = match v {
                Value::Float(f) => *f,
                Value::Int(i) => *i as f64,
                _ => unreachable!("matched above"),
            };
            if !f.is_finite() {
                Err(Invalid::NotFinite)
            } else if f < *min || f > *max {
                Err(Invalid::OutOfRange {
                    min: min.to_string(),
                    max: max.to_string(),
                })
            } else {
                Ok(Value::Float(f))
            }
        }
        (Kind::Float { .. }, _) => Err(wrong("a number")),
        (Kind::Text { multiline, .. }, Value::Text(s)) => {
            text_ok(s, *multiline)?;
            Ok(v.clone())
        }
        (Kind::Text { .. }, _) => Err(wrong("text")),
        (Kind::Choice(choices), Value::Text(s)) => {
            if choices.iter().any(|c| &c.value == s) {
                Ok(v.clone())
            } else {
                Err(Invalid::NotAChoice)
            }
        }
        (Kind::Choice(_), _) => Err(wrong("text")),
        (Kind::List(inner), Value::List(items)) => {
            if items.len() > MAX_LIST {
                return Err(Invalid::TooMany);
            }
            items
                .iter()
                .map(|item| check(inner, item, depth + 1))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::List)
        }
        (Kind::List(_), _) => Err(wrong("a list")),
        (Kind::Color, Value::Text(s)) => color(s).map(Value::Text),
        (Kind::Chord, Value::Text(s)) => chord(s).map(Value::Text),
        (Kind::Path, Value::Text(s)) => {
            if s.len() > MAX_PATH {
                Err(Invalid::TooLong)
            } else if s.chars().any(char::is_control) {
                Err(Invalid::BadFormat("path"))
            } else {
                Ok(v.clone())
            }
        }
        (Kind::Color | Kind::Chord | Kind::Path, _) => Err(wrong("text")),
        (Kind::Button(_), Value::Text(s)) if s.is_empty() => Ok(v.clone()),
        (Kind::Button(_), _) => Err(wrong("no value")),
        (Kind::Tree, Value::Text(s)) if s.len() <= MAX_TEXT => Ok(v.clone()),
        (Kind::Tree, Value::Text(_)) => Err(Invalid::TooLong),
        (Kind::Tree, _) => Err(wrong("text")),
        (Kind::Custom(_), _) => plain_data(v, depth).map(|()| v.clone()),
    }
}

fn text_ok(s: &str, multiline: bool) -> Result<(), Invalid> {
    if s.len() > MAX_TEXT {
        return Err(Invalid::TooLong);
    }
    let bad = |c: char| c.is_control() && c != '\t' && !(multiline && matches!(c, '\n' | '\r'));
    if s.chars().any(bad) {
        return Err(Invalid::BadFormat("text"));
    }
    Ok(())
}

fn plain_data(v: &Value, depth: usize) -> Result<(), Invalid> {
    if depth > MAX_DEPTH {
        return Err(Invalid::TooDeep);
    }
    match v {
        Value::Float(f) if !f.is_finite() => Err(Invalid::NotFinite),
        Value::Text(s) if s.len() > MAX_TEXT || s.contains('\0') => Err(Invalid::TooLong),
        Value::List(items) if items.len() > MAX_LIST => Err(Invalid::TooMany),
        Value::List(items) => items.iter().try_for_each(|i| plain_data(i, depth + 1)),
        _ => Ok(()),
    }
}

fn color(s: &str) -> Result<String, Invalid> {
    let s = s.to_ascii_lowercase();
    let ok = match s.strip_prefix('#') {
        Some(hex) => matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => {
            s.len() <= 32
                && s.starts_with(|c: char| c.is_ascii_lowercase())
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        }
    };
    if ok {
        Ok(s)
    } else {
        Err(Invalid::BadFormat("colour"))
    }
}

const MODIFIERS: [&str; 4] = ["ctrl", "alt", "shift", "super"];

fn chord(s: &str) -> Result<String, Invalid> {
    let bad = Invalid::BadFormat("shortcut");
    if s.is_empty() {
        return Ok(String::new());
    }
    if s.len() > 64 {
        return Err(bad);
    }
    let lower = s.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('+').collect();
    let key = parts.pop().ok_or_else(|| bad.clone())?;
    let key_ok = if key.is_empty() {
        false
    } else if key.len() == 1 {
        key.bytes().all(|b| b.is_ascii_graphic())
    } else {
        key.len() <= 16
            && key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if !key_ok || MODIFIERS.contains(&key) {
        return Err(bad);
    }
    let mut mods = [false; 4];
    for part in parts {
        let i = MODIFIERS
            .iter()
            .position(|m| *m == part)
            .ok_or_else(|| bad.clone())?;
        if std::mem::replace(&mut mods[i], true) {
            return Err(bad);
        }
    }
    let mut out = String::new();
    for (i, m) in MODIFIERS.iter().enumerate() {
        if mods[i] {
            out.push_str(m);
            out.push('+');
        }
    }
    out.push_str(key);
    Ok(out)
}
