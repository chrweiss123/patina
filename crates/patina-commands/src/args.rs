// SPDX-License-Identifier: GPL-3.0-or-later
//! Typed command arguments: [`Args`] (ordered, named values), [`ArgSpec`] (what a command takes)
//! and the check of the one against the other.
//!
//! Arguments come from users, plugins, Lua scripts and the AI, so every bound is enforced when
//! a value is added (and when one is read from JSON), not only when a command is run.

use patina_ids::{valid_id, HostKey, MsgRef};
use serde::{Deserialize, Serialize};
use std::fmt;

/// The most arguments a command call (or a command) has.
pub const MAX_ARGS: usize = 16;
/// The longest name of an argument.
pub const MAX_NAME_LEN: usize = 32;
/// The longest text value, in bytes.
pub const MAX_TEXT_LEN: usize = 64 * 1024;
/// The most bytes of all text values of one call together.
pub const MAX_TOTAL_TEXT: usize = 256 * 1024;
/// The most entries of a choice.
pub const MAX_CHOICES: usize = 256;

/// One value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
pub enum ArgValue {
    Text(String),
    /// Finite; an integer is a number without a fraction (see [`ArgKind::Number`]).
    Number(f64),
    Bool(bool),
    /// The key of an inventory entry.
    Host(HostKey),
}

impl ArgValue {
    fn type_name(&self) -> &'static str {
        match self {
            ArgValue::Text(_) => "text",
            ArgValue::Number(_) => "number",
            ArgValue::Bool(_) => "bool",
            ArgValue::Host(_) => "host",
        }
    }
}

/// Why an argument is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgError {
    /// More than [`MAX_ARGS`].
    TooMany,
    /// The name is empty, longer than [`MAX_NAME_LEN`] or not `[a-z0-9_-]`.
    BadName(String),
    Duplicate(String),
    /// A text longer than [`MAX_TEXT_LEN`], or all texts longer than [`MAX_TOTAL_TEXT`].
    TooLong(String),
    /// Not a finite number.
    NotFinite(String),
    /// Not a valid host key.
    BadHost(String),
    /// The command takes no argument of this name.
    Unknown(String),
    /// A required argument is absent.
    Missing(String),
    /// The value has the wrong type: (name, wanted, given).
    WrongType(String, &'static str, &'static str),
    /// A number outside the allowed range or not an integer.
    OutOfRange(String),
    /// A choice that is not one of the allowed ones.
    NotAChoice(String),
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgError::TooMany => write!(f, "more than {MAX_ARGS} arguments"),
            ArgError::BadName(n) => write!(f, "bad argument name {n:?}"),
            ArgError::Duplicate(n) => write!(f, "argument \"{n}\" given twice"),
            ArgError::TooLong(n) => write!(f, "argument \"{n}\" is too long"),
            ArgError::NotFinite(n) => write!(f, "argument \"{n}\" is not a finite number"),
            ArgError::BadHost(n) => write!(f, "argument \"{n}\" is not a valid host key"),
            ArgError::Unknown(n) => write!(f, "unknown argument \"{n}\""),
            ArgError::Missing(n) => write!(f, "missing argument \"{n}\""),
            ArgError::WrongType(n, want, got) => {
                write!(f, "argument \"{n}\" is {got}, expected {want}")
            }
            ArgError::OutOfRange(n) => write!(f, "argument \"{n}\" is out of range"),
            ArgError::NotAChoice(n) => write!(f, "argument \"{n}\" is not one of the choices"),
        }
    }
}
impl std::error::Error for ArgError {}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_LEN
        && name
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// Ordered named values: the arguments of one command call. At most [`MAX_ARGS`], unique names.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<(String, ArgValue)>", into = "Vec<(String, ArgValue)>")]
pub struct Args(Vec<(String, ArgValue)>);

impl TryFrom<Vec<(String, ArgValue)>> for Args {
    type Error = ArgError;
    fn try_from(list: Vec<(String, ArgValue)>) -> Result<Self, ArgError> {
        let mut args = Args::default();
        for (name, value) in list {
            args.push(&name, value)?;
        }
        Ok(args)
    }
}

impl From<Args> for Vec<(String, ArgValue)> {
    fn from(args: Args) -> Self {
        args.0
    }
}

impl Args {
    pub fn new() -> Args {
        Args::default()
    }

    /// Adds a value; refuses what breaks a bound (see the constants of this module).
    pub fn push(&mut self, name: &str, value: ArgValue) -> Result<(), ArgError> {
        if self.0.len() >= MAX_ARGS {
            return Err(ArgError::TooMany);
        }
        if !valid_name(name) {
            return Err(ArgError::BadName(name.chars().take(MAX_NAME_LEN).collect()));
        }
        if self.0.iter().any(|(n, _)| n == name) {
            return Err(ArgError::Duplicate(name.to_owned()));
        }
        match &value {
            ArgValue::Text(t) => {
                let total: usize = self.text_bytes() + t.len();
                if t.len() > MAX_TEXT_LEN || total > MAX_TOTAL_TEXT {
                    return Err(ArgError::TooLong(name.to_owned()));
                }
            }
            ArgValue::Number(n) if !n.is_finite() => {
                return Err(ArgError::NotFinite(name.to_owned()))
            }
            ArgValue::Host(h) if !valid_id(h.as_str()) => {
                return Err(ArgError::BadHost(name.to_owned()))
            }
            _ => {}
        }
        self.0.push((name.to_owned(), value));
        Ok(())
    }

    /// `push` for chains: `Args::new().with("host", ...)?`.
    pub fn with(mut self, name: &str, value: ArgValue) -> Result<Args, ArgError> {
        self.push(name, value)?;
        Ok(self)
    }

    fn text_bytes(&self) -> usize {
        self.0
            .iter()
            .map(|(_, v)| match v {
                ArgValue::Text(t) => t.len(),
                _ => 0,
            })
            .sum()
    }

    pub fn get(&self, name: &str) -> Option<&ArgValue> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            ArgValue::Text(t) => Some(t),
            _ => None,
        }
    }
    pub fn number(&self, name: &str) -> Option<f64> {
        match self.get(name)? {
            ArgValue::Number(n) => Some(*n),
            _ => None,
        }
    }
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name)? {
            ArgValue::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn host(&self, name: &str) -> Option<&HostKey> {
        match self.get(name)? {
            ArgValue::Host(h) => Some(h),
            _ => None,
        }
    }
    /// In the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ArgValue)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Checks the arguments against what a command takes: no unknown name, every required one
    /// present, each of the right type and inside its bounds.
    pub fn check(&self, specs: &[ArgSpec]) -> Result<(), ArgError> {
        for (name, value) in &self.0 {
            let spec = specs
                .iter()
                .find(|s| &s.name == name)
                .ok_or_else(|| ArgError::Unknown(name.clone()))?;
            spec.kind.check(name, value)?;
        }
        match specs
            .iter()
            .find(|s| s.required && self.get(&s.name).is_none())
        {
            Some(spec) => Err(ArgError::Missing(spec.name.clone())),
            None => Ok(()),
        }
    }
}

/// What kind of value an argument takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ArgKind {
    /// Text of at most `max_len` bytes (and never more than [`MAX_TEXT_LEN`]).
    Text {
        max_len: usize,
    },
    /// A finite number in `min..=max`; with `integer` it has no fraction.
    Number {
        min: f64,
        max: f64,
        integer: bool,
    },
    Bool,
    /// The key of an inventory entry.
    Host,
    /// A text that is one of these.
    Choice(Vec<String>),
}

impl ArgKind {
    fn check(&self, name: &str, value: &ArgValue) -> Result<(), ArgError> {
        let wrong =
            |want: &'static str| ArgError::WrongType(name.to_owned(), want, value.type_name());
        match (self, value) {
            (ArgKind::Text { max_len }, ArgValue::Text(t)) => {
                if t.len() > (*max_len).min(MAX_TEXT_LEN) {
                    return Err(ArgError::TooLong(name.to_owned()));
                }
            }
            (ArgKind::Number { min, max, integer }, ArgValue::Number(n)) => {
                if !(n.is_finite() && n >= min && n <= max && (!integer || n.fract() == 0.0)) {
                    return Err(ArgError::OutOfRange(name.to_owned()));
                }
            }
            (ArgKind::Bool, ArgValue::Bool(_)) | (ArgKind::Host, ArgValue::Host(_)) => {}
            (ArgKind::Choice(choices), ArgValue::Text(t)) => {
                if !choices.iter().any(|c| c == t) {
                    return Err(ArgError::NotAChoice(name.to_owned()));
                }
            }
            (ArgKind::Text { .. }, _) => return Err(wrong("text")),
            (ArgKind::Number { .. }, _) => return Err(wrong("number")),
            (ArgKind::Bool, _) => return Err(wrong("bool")),
            (ArgKind::Host, _) => return Err(wrong("host")),
            (ArgKind::Choice(_), _) => return Err(wrong("text")),
        }
        Ok(())
    }
}

/// One argument a command takes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArgSpec {
    /// `[a-z0-9_-]`, at most [`MAX_NAME_LEN`] characters.
    pub name: String,
    /// What the palette asks ("Host:"): a Fluent id of the owner.
    pub title: MsgRef,
    pub kind: ArgKind,
    pub required: bool,
}

impl ArgSpec {
    /// A required argument.
    pub fn new(name: &str, title: MsgRef, kind: ArgKind) -> ArgSpec {
        ArgSpec {
            name: name.to_owned(),
            title,
            kind,
            required: true,
        }
    }
    pub fn optional(mut self) -> ArgSpec {
        self.required = false;
        self
    }

    /// Whether the spec itself is sound (a registry refuses a command otherwise).
    pub(crate) fn validate(&self) -> bool {
        valid_name(&self.name)
            && match &self.kind {
                ArgKind::Choice(c) => {
                    !c.is_empty() && c.len() <= MAX_CHOICES && c.iter().all(|s| s.len() <= 256)
                }
                ArgKind::Number { min, max, .. } => {
                    min.is_finite() && max.is_finite() && min <= max
                }
                ArgKind::Text { max_len } => *max_len > 0,
                _ => true,
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> ArgValue {
        ArgValue::Text(s.into())
    }
    fn host(s: &str) -> ArgValue {
        ArgValue::Host(HostKey(s.into()))
    }

    #[test]
    fn huge_numbers_survive_the_text_round_trip_exactly() {
        // Without serde_json's `float_roundtrip` a long digit string reads up to 1 ulp off.
        let json = format!(r#"[["n",{{"type":"number","value":{}}}]]"#, "3".repeat(86));
        let args: Args = serde_json::from_str(&json).unwrap();
        let back = serde_json::to_string(&args).unwrap();
        assert_eq!(serde_json::from_str::<Args>(&back).unwrap(), args);
    }

    #[test]
    fn args_keep_their_order_and_read_by_type() {
        let args = Args::new()
            .with("zeta", t("a"))
            .unwrap()
            .with("alpha", ArgValue::Number(2.5))
            .unwrap()
            .with("flag", ArgValue::Bool(true))
            .unwrap()
            .with("target", host("web-1"))
            .unwrap();
        let names: Vec<_> = args.iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["zeta", "alpha", "flag", "target"]);
        assert_eq!(args.text("zeta"), Some("a"));
        assert_eq!(args.number("alpha"), Some(2.5));
        assert_eq!(args.bool("flag"), Some(true));
        assert_eq!(args.host("target"), Some(&HostKey("web-1".into())));
        // The wrong type reads as absent, never as a converted value.
        assert_eq!(args.text("alpha"), None);
        assert_eq!(args.number("zeta"), None);
        assert_eq!(args.len(), 4);
    }

    #[test]
    fn bounds_hold_when_a_value_is_added() {
        let mut args = Args::new();
        assert!(matches!(args.push("", t("x")), Err(ArgError::BadName(_))));
        assert!(matches!(args.push("Up", t("x")), Err(ArgError::BadName(_))));
        assert!(matches!(
            args.push("a b", t("x")),
            Err(ArgError::BadName(_))
        ));
        assert!(matches!(
            args.push(&"n".repeat(33), t("x")),
            Err(ArgError::BadName(_))
        ));
        args.push("a", t("x")).unwrap();
        assert_eq!(args.push("a", t("y")), Err(ArgError::Duplicate("a".into())));
        assert!(matches!(
            args.push("b", ArgValue::Number(f64::NAN)),
            Err(ArgError::NotFinite(_))
        ));
        assert!(matches!(
            args.push("b", ArgValue::Number(f64::INFINITY)),
            Err(ArgError::NotFinite(_))
        ));
        assert!(matches!(
            args.push("b", host("Not A Key")),
            Err(ArgError::BadHost(_))
        ));
        assert!(matches!(
            args.push("b", t(&"x".repeat(MAX_TEXT_LEN + 1))),
            Err(ArgError::TooLong(_))
        ));
        args.push("b", t(&"x".repeat(MAX_TEXT_LEN))).unwrap();
        // Four full-size texts exceed the total, though each one is fine.
        args.push("c", t(&"x".repeat(MAX_TEXT_LEN))).unwrap();
        args.push("d", t(&"x".repeat(MAX_TEXT_LEN))).unwrap();
        assert!(matches!(
            args.push("e", t(&"x".repeat(MAX_TEXT_LEN))),
            Err(ArgError::TooLong(_))
        ));
        // Failed pushes left nothing behind.
        assert_eq!(args.len(), 4);
        let mut many = Args::new();
        for i in 0..MAX_ARGS {
            many.push(&format!("a{i}"), ArgValue::Bool(true)).unwrap();
        }
        assert_eq!(
            many.push("more", ArgValue::Bool(true)),
            Err(ArgError::TooMany)
        );
    }

    #[test]
    fn hostile_names_are_cut_in_the_error() {
        let long = "ü".repeat(10_000);
        match Args::new().push(&long, t("x")) {
            Err(ArgError::BadName(n)) => assert!(n.chars().count() <= MAX_NAME_LEN),
            other => panic!("{other:?}"),
        }
    }

    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("host", MsgRef::new("arg-host"), ArgKind::Host),
            ArgSpec::new(
                "count",
                MsgRef::new("arg-count"),
                ArgKind::Number {
                    min: 1.0,
                    max: 10.0,
                    integer: true,
                },
            )
            .optional(),
            ArgSpec::new(
                "mode",
                MsgRef::new("arg-mode"),
                ArgKind::Choice(vec!["fast".into(), "slow".into()]),
            )
            .optional(),
            ArgSpec::new(
                "note",
                MsgRef::new("arg-note"),
                ArgKind::Text { max_len: 5 },
            )
            .optional(),
            ArgSpec::new("loud", MsgRef::new("arg-loud"), ArgKind::Bool).optional(),
        ]
    }

    #[test]
    fn check_enforces_the_specs() {
        let ok = Args::new()
            .with("host", host("web"))
            .unwrap()
            .with("count", ArgValue::Number(3.0))
            .unwrap()
            .with("mode", t("fast"))
            .unwrap()
            .with("note", t("12345"))
            .unwrap()
            .with("loud", ArgValue::Bool(false))
            .unwrap();
        assert_eq!(ok.check(&specs()), Ok(()));
        assert_eq!(Args::new().check(&[]), Ok(()));

        let only = |name: &str, v: ArgValue| {
            Args::new()
                .with("host", host("web"))
                .unwrap()
                .with(name, v)
                .unwrap()
                .check(&specs())
        };
        assert_eq!(
            Args::new().check(&specs()),
            Err(ArgError::Missing("host".into()))
        );
        assert!(matches!(
            only("count", ArgValue::Number(0.0)),
            Err(ArgError::OutOfRange(_))
        ));
        assert!(matches!(
            only("count", ArgValue::Number(11.0)),
            Err(ArgError::OutOfRange(_))
        ));
        assert!(matches!(
            only("count", ArgValue::Number(2.5)),
            Err(ArgError::OutOfRange(_))
        ));
        assert!(matches!(
            only("count", t("3")),
            Err(ArgError::WrongType(..))
        ));
        assert!(matches!(
            only("mode", t("medium")),
            Err(ArgError::NotAChoice(_))
        ));
        assert!(matches!(
            only("mode", ArgValue::Bool(true)),
            Err(ArgError::WrongType(..))
        ));
        assert!(matches!(
            only("note", t("123456")),
            Err(ArgError::TooLong(_))
        ));
        assert!(matches!(
            only("loud", t("yes")),
            Err(ArgError::WrongType(..))
        ));
        assert!(matches!(only("extra", t("x")), Err(ArgError::Unknown(_))));
        // A command that takes nothing refuses any argument.
        assert!(matches!(
            Args::new().with("x", t("y")).unwrap().check(&[]),
            Err(ArgError::Unknown(_))
        ));
        assert!(!ArgError::TooMany.to_string().is_empty());
    }

    #[test]
    fn a_text_spec_never_allows_more_than_the_global_limit() {
        let spec = [ArgSpec::new(
            "t",
            MsgRef::new("t"),
            ArgKind::Text {
                max_len: usize::MAX,
            },
        )];
        // Built around `push` on purpose: only the spec's own bound is looked at here.
        assert_eq!(
            spec[0].kind.check("t", &t(&"x".repeat(MAX_TEXT_LEN + 1))),
            Err(ArgError::TooLong("t".into()))
        );
    }

    #[test]
    fn specs_are_validated() {
        let ok = ArgSpec::new("a", MsgRef::new("m"), ArgKind::Bool);
        assert!(ok.validate());
        assert!(!ArgSpec::new("A", MsgRef::new("m"), ArgKind::Bool).validate());
        assert!(!ArgSpec::new("a", MsgRef::new("m"), ArgKind::Choice(vec![])).validate());
        assert!(!ArgSpec::new(
            "a",
            MsgRef::new("m"),
            ArgKind::Number {
                min: 2.0,
                max: 1.0,
                integer: false
            }
        )
        .validate());
        assert!(!ArgSpec::new(
            "a",
            MsgRef::new("m"),
            ArgKind::Number {
                min: f64::NAN,
                max: 1.0,
                integer: false
            }
        )
        .validate());
        assert!(!ArgSpec::new(
            "a",
            MsgRef::new("m"),
            ArgKind::Choice(vec!["x".into(); MAX_CHOICES + 1])
        )
        .validate());
    }

    #[test]
    fn json_goes_through_the_same_bounds() {
        let args = Args::new()
            .with("n", ArgValue::Number(1.5))
            .unwrap()
            .with("h", host("web"))
            .unwrap();
        let json = serde_json::to_string(&args).unwrap();
        assert_eq!(serde_json::from_str::<Args>(&json).unwrap(), args);
        // Hostile input: a duplicate name, a bad name, too many, a huge text, a bad host.
        for bad in [
            r#"[["a",{"type":"bool","value":true}],["a",{"type":"bool","value":true}]]"#.to_owned(),
            r#"[["A b",{"type":"bool","value":true}]]"#.to_owned(),
            format!(
                "[{}]",
                (0..=MAX_ARGS)
                    .map(|i| format!(r#"["a{i}",{{"type":"bool","value":true}}]"#))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            format!(
                r#"[["t",{{"type":"text","value":"{}"}}]]"#,
                "x".repeat(MAX_TEXT_LEN + 1)
            ),
            r#"[["h",{"type":"host","value":"No Key"}]]"#.to_owned(),
            r#"[["a",{"type":"nope","value":1}]]"#.to_owned(),
            r#"{"a":1}"#.to_owned(),
        ] {
            assert!(
                serde_json::from_str::<Args>(&bad).is_err(),
                "{}",
                &bad[..bad.len().min(60)]
            );
        }
    }

    #[test]
    fn deeply_nested_json_is_refused_not_followed() {
        // serde_json stops at its own depth limit; nothing here recurses.
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        assert!(serde_json::from_str::<Args>(&deep).is_err());
    }
}
