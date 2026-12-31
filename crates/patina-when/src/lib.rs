// SPDX-License-Identifier: GPL-3.0-or-later
//! The `when` expressions and the context they are evaluated in (commands, settings, dock points).
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//!
//! Grammar (lowest precedence first):
//!
//! ```text
//! expr    = and { "||" and }
//! and     = unary { "&&" unary }
//! unary   = "!" unary | "(" expr ")" | operand [ ("==" | "!=") operand ]
//! operand = key | "text" | true | false
//! key     = [A-Za-z_] { [A-Za-z0-9_.-] }          (dots and dashes: `module.plugin.alarm-list.enabled`)
//! ```
//!
//! A bare key is true for `Bool(true)` and for non-empty text. An unknown key is `false` / empty
//! text, so a command or setting with a stale `when` is hidden, never a panic. Text escapes are
//! `\"` and `\\` only. Input is bounded ([`MAX_SOURCE`], [`MAX_DEPTH`]).
#![forbid(unsafe_code)]

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Longest accepted expression in bytes.
pub const MAX_SOURCE: usize = 1024;
/// Deepest nesting of `!` and parentheses.
pub const MAX_DEPTH: usize = 32;

/// A parsed expression such as `pane.is_ssh && module.ai.enabled` or `focus == "terminal"`.
/// Serialised as its source text; deserialising parses (and fails on a bad expression).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct When {
    source: String,
    /// `None` is the empty expression: always true.
    ast: Option<Expr>,
}

/// Why an expression does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhenError(pub String);

impl fmt::Display for WhenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for WhenError {}

/// The values the expressions read: `pane.kind`, `pane.is_ssh`, `focus`, `selection`, `module.<id>.enabled`, ...
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    values: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Text(String),
}

impl Context {
    pub fn set(&mut self, key: &str, v: Value) {
        self.values.insert(key.to_owned(), v);
    }
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.values.get(key)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Operand {
    Key(String),
    Lit(Value),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expr {
    Or(Vec<Expr>),
    And(Vec<Expr>),
    Not(Box<Expr>),
    /// `a == b` (`negate == false`) or `a != b`.
    Cmp(Operand, Operand, bool),
    Atom(Operand),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Text(t) => !t.is_empty(),
        }
    }
    fn as_text(&self) -> &str {
        match self {
            Value::Bool(true) => "true",
            Value::Bool(false) => "false",
            Value::Text(t) => t,
        }
    }
}

impl Operand {
    /// `like` is the other side of a comparison: an unknown key is `false` next to a bool and
    /// empty text otherwise.
    fn value(&self, ctx: &Context, like: Option<&Operand>) -> Value {
        match self {
            Operand::Lit(v) => v.clone(),
            Operand::Key(k) => ctx.get(k).cloned().unwrap_or(match like {
                Some(Operand::Lit(Value::Bool(_))) => Value::Bool(false),
                _ => Value::Text(String::new()),
            }),
        }
    }
}

impl Expr {
    fn eval(&self, ctx: &Context) -> bool {
        match self {
            Expr::Or(v) => v.iter().any(|e| e.eval(ctx)),
            Expr::And(v) => v.iter().all(|e| e.eval(ctx)),
            Expr::Not(e) => !e.eval(ctx),
            Expr::Atom(o) => o.value(ctx, None).truthy(),
            Expr::Cmp(a, b, negate) => {
                let eq = a.value(ctx, Some(b)).as_text() == b.value(ctx, Some(a)).as_text();
                eq != *negate
            }
        }
    }

    /// The `key == literal` facts that hold along this `&&` chain (nested `||` and `!` add none).
    fn facts<'a>(&'a self, out: &mut Vec<(&'a str, &'a Value)>) {
        match self {
            Expr::And(v) => v.iter().for_each(|e| e.facts(out)),
            Expr::Cmp(Operand::Key(k), Operand::Lit(l), false)
            | Expr::Cmp(Operand::Lit(l), Operand::Key(k), false) => out.push((k, l)),
            _ => {}
        }
    }

    fn may_overlap(&self, other: &Expr) -> bool {
        if let Expr::Or(v) = self {
            return v.iter().any(|e| e.may_overlap(other));
        }
        if let Expr::Or(v) = other {
            return v.iter().any(|e| self.may_overlap(e));
        }
        let (mut a, mut b) = (Vec::new(), Vec::new());
        self.facts(&mut a);
        other.facts(&mut b);
        !a.iter()
            .any(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && clash(v, v2)))
    }
}

/// Two literals one key is compared to cannot both hold. An unset key is `false` next to a bool
/// and `""` next to text, so `k == false` and `k == ""` both hold for it and do not clash.
fn clash(a: &Value, b: &Value) -> bool {
    let unset = |x: &Value, y: &Value| *x == Value::Bool(false) && *y == Value::Text(String::new());
    a.as_text() != b.as_text() && !unset(a, b) && !unset(b, a)
}

impl When {
    /// Always true (the empty expression).
    pub fn always() -> When {
        When::default()
    }

    /// Never true (a literal `false`): what stands in for an expression that does not parse, so
    /// a typo hides the thing it guards instead of showing it everywhere.
    pub fn never() -> When {
        When {
            source: "false".to_owned(),
            ast: Some(Expr::Atom(Operand::Lit(Value::Bool(false)))),
        }
    }

    pub fn parse(s: &str) -> Result<When, WhenError> {
        let source = s.trim();
        if source.len() > MAX_SOURCE {
            return Err(WhenError(format!(
                "expression longer than {MAX_SOURCE} bytes"
            )));
        }
        if source.is_empty() {
            return Ok(When::default());
        }
        let toks = lex(source)?;
        let mut p = Parser { toks, at: 0 };
        let ast = p.expr(0)?;
        if let Some((tok, pos)) = p.toks.get(p.at) {
            return Err(WhenError(format!("unexpected {tok} at {pos}")));
        }
        Ok(When {
            source: source.to_owned(),
            ast: Some(ast),
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// Evaluate against `ctx`. The empty expression is true; unknown keys are false / empty text.
    pub fn eval(&self, ctx: &Context) -> bool {
        self.ast.as_ref().is_none_or(|e| e.eval(ctx))
    }

    /// True unless the two expressions can never both be true. Conservative: false only when both
    /// sides hold `key == literal` along an `&&` chain with the same key and different literals
    /// (checked per `||` branch); every other case is true.
    pub fn may_overlap(&self, other: &When) -> bool {
        match (&self.ast, &other.ast) {
            (Some(a), Some(b)) => a.may_overlap(b),
            _ => true,
        }
    }
}

impl Serialize for When {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.source)
    }
}

impl<'de> Deserialize<'de> for When {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        When::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Key(String),
    Text(String),
    True,
    False,
    Eq,
    Ne,
    Not,
    And,
    Or,
    Open,
    Close,
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tok::Key(k) => write!(f, "`{k}`"),
            Tok::Text(_) => f.write_str("text"),
            Tok::True => f.write_str("`true`"),
            Tok::False => f.write_str("`false`"),
            Tok::Eq => f.write_str("`==`"),
            Tok::Ne => f.write_str("`!=`"),
            Tok::Not => f.write_str("`!`"),
            Tok::And => f.write_str("`&&`"),
            Tok::Or => f.write_str("`||`"),
            Tok::Open => f.write_str("`(`"),
            Tok::Close => f.write_str("`)`"),
        }
    }
}

/// Tokens with their byte offsets.
fn lex(s: &str) -> Result<Vec<(Tok, usize)>, WhenError> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let two = b.get(i..i + 2);
        let (tok, len) = match c {
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
                continue;
            }
            b'(' => (Tok::Open, 1),
            b')' => (Tok::Close, 1),
            b'=' if two == Some(b"==") => (Tok::Eq, 2),
            b'!' if two == Some(b"!=") => (Tok::Ne, 2),
            b'!' => (Tok::Not, 1),
            b'&' if two == Some(b"&&") => (Tok::And, 2),
            b'|' if two == Some(b"||") => (Tok::Or, 2),
            b'"' => {
                let mut text = String::new();
                let mut j = i + 1;
                loop {
                    match b.get(j) {
                        None => return Err(WhenError(format!("unterminated text at {i}"))),
                        Some(b'"') => break,
                        Some(b'\\') => match b.get(j + 1) {
                            Some(&e @ (b'"' | b'\\')) => {
                                text.push(e as char);
                                j += 2;
                            }
                            _ => return Err(WhenError(format!("bad escape at {j}"))),
                        },
                        Some(_) => {
                            // Copy whole chars: `j` always sits on a char boundary here.
                            let ch = s[j..].chars().next().unwrap_or_default();
                            text.push(ch);
                            j += ch.len_utf8();
                        }
                    }
                }
                (Tok::Text(text), j + 1 - i)
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => {
                let end = b[i..]
                    .iter()
                    .position(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-')))
                    .map_or(b.len(), |n| i + n);
                let word = &s[i..end];
                let tok = match word {
                    "true" => Tok::True,
                    "false" => Tok::False,
                    _ => Tok::Key(word.to_owned()),
                };
                (tok, end - i)
            }
            _ => {
                let ch = s[i..].chars().next().unwrap_or_default();
                return Err(WhenError(format!("unexpected character `{ch}` at {i}")));
            }
        };
        out.push((tok, i));
        i += len;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|(t, _)| t)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        let hit = self.peek() == Some(t);
        self.at += usize::from(hit);
        hit
    }

    fn expr(&mut self, depth: usize) -> Result<Expr, WhenError> {
        let mut parts = vec![self.and(depth)?];
        while self.eat(&Tok::Or) {
            parts.push(self.and(depth)?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Expr::Or(parts)
        })
    }

    fn and(&mut self, depth: usize) -> Result<Expr, WhenError> {
        let mut parts = vec![self.unary(depth)?];
        while self.eat(&Tok::And) {
            parts.push(self.unary(depth)?);
        }
        Ok(if parts.len() == 1 {
            parts.remove(0)
        } else {
            Expr::And(parts)
        })
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, WhenError> {
        if depth >= MAX_DEPTH {
            return Err(WhenError(format!("nested deeper than {MAX_DEPTH}")));
        }
        if self.eat(&Tok::Not) {
            return Ok(Expr::Not(Box::new(self.unary(depth + 1)?)));
        }
        if self.eat(&Tok::Open) {
            let e = self.expr(depth + 1)?;
            if !self.eat(&Tok::Close) {
                return Err(self.unexpected("`)`"));
            }
            return Ok(e);
        }
        let a = self.operand()?;
        let negate = match self.peek() {
            Some(Tok::Eq) => false,
            Some(Tok::Ne) => true,
            _ => return Ok(Expr::Atom(a)),
        };
        self.at += 1;
        Ok(Expr::Cmp(a, self.operand()?, negate))
    }

    fn operand(&mut self) -> Result<Operand, WhenError> {
        let op = match self.peek() {
            Some(Tok::Key(k)) => Operand::Key(k.clone()),
            Some(Tok::Text(t)) => Operand::Lit(Value::Text(t.clone())),
            Some(Tok::True) => Operand::Lit(Value::Bool(true)),
            Some(Tok::False) => Operand::Lit(Value::Bool(false)),
            _ => return Err(self.unexpected("a key or a value")),
        };
        self.at += 1;
        Ok(op)
    }

    fn unexpected(&self, wanted: &str) -> WhenError {
        match self.toks.get(self.at) {
            Some((t, pos)) => WhenError(format!("expected {wanted}, found {t} at {pos}")),
            None => WhenError(format!("expected {wanted}, found the end")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> When {
        When::parse(s).unwrap_or_else(|e| panic!("{s:?}: {e}"))
    }

    #[test]
    fn never_is_false_whatever_the_context() {
        let mut ctx = Context::default();
        assert!(!When::never().eval(&ctx));
        ctx.set("false", Value::Bool(true));
        assert!(!When::never().eval(&ctx));
        assert_eq!(When::never().source(), "false");
        assert!(When::parse(When::never().source()).is_ok_and(|p| !p.eval(&ctx)));
    }

    fn ctx() -> Context {
        let mut c = Context::default();
        c.set("focus", Value::Text("terminal".into()));
        c.set("pane.is_ssh", Value::Bool(true));
        c.set("selection", Value::Bool(false));
        c.set("module.ai.enabled", Value::Bool(true));
        c.set("module.plugin.alarm-list.enabled", Value::Bool(true));
        c.set("pane.host", Value::Text("web-1".into()));
        c
    }

    #[test]
    fn empty_is_always_true() {
        assert!(When::always().eval(&Context::default()));
        assert!(w("  ").eval(&Context::default()));
        assert_eq!(w("").source(), "");
    }

    #[test]
    fn evaluates_the_grammar() {
        let c = ctx();
        for (src, want) in [
            ("pane.is_ssh", true),
            ("selection", false),
            ("!selection", true),
            ("pane.is_ssh && module.ai.enabled", true),
            ("pane.is_ssh && selection", false),
            ("selection || pane.is_ssh", true),
            (r#"focus == "terminal""#, true),
            (r#"focus != "terminal""#, false),
            (r#"focus == "input" || focus == "terminal""#, true),
            ("!(selection || !pane.is_ssh)", true),
            ("module.plugin.alarm-list.enabled", true),
            ("selection == false", true),
            ("pane.is_ssh == true", true),
            ("true", true),
            ("false", false),
            (r#""terminal" == focus"#, true),
            (r#"pane.host"#, true),
            // `&&` binds tighter than `||`
            ("true || false && false", true),
            ("(true || false) && false", false),
        ] {
            assert_eq!(w(src).eval(&c), want, "{src}");
        }
    }

    #[test]
    fn unknown_keys_are_false_or_empty() {
        let c = Context::default();
        assert!(!w("nope").eval(&c));
        assert!(w("!nope").eval(&c));
        assert!(w(r#"nope == """#).eval(&c));
        assert!(!w(r#"nope == "x""#).eval(&c));
        assert!(w(r#"nope != "x""#).eval(&c));
        assert!(w("nope == false").eval(&c));
        assert!(!w("nope == true").eval(&c));
        assert!(!w("nope.deep.er && true").eval(&c));
    }

    #[test]
    fn text_escapes_and_unicode() {
        let mut c = Context::default();
        c.set("t", Value::Text("a\"b\\c ä".into()));
        assert!(w(r#"t == "a\"b\\c ä""#).eval(&c));
    }

    #[test]
    fn rejects_bad_input_with_a_message() {
        for src in [
            "&&",
            "a &&",
            "a ||",
            "(a",
            "a)",
            "a b",
            "a = b",
            "a & b",
            "a | b",
            "a == ",
            "a == == b",
            "!",
            r#""open"#,
            r#""bad\n""#,
            "a == b == c",
            "1",
            "a-",
            "-a",
            "a ? b",
            "ä",
        ] {
            let e = When::parse(src);
            if src == "a-" {
                // a trailing dash is part of the key
                assert!(e.is_ok());
            } else {
                assert!(e.is_err(), "{src:?} should not parse");
                assert!(!e.unwrap_err().0.is_empty());
            }
        }
    }

    #[test]
    fn bounds_hold_against_hostile_input() {
        let deep = format!(
            "{}a{}",
            "(".repeat(MAX_DEPTH + 1),
            ")".repeat(MAX_DEPTH + 1)
        );
        assert!(When::parse(&deep).is_err());
        assert!(When::parse(&"!".repeat(100_000)).is_err());
        assert!(When::parse(&"(".repeat(100_000)).is_err());
        let ok = format!(
            "{}a{}",
            "(".repeat(MAX_DEPTH - 1),
            ")".repeat(MAX_DEPTH - 1)
        );
        assert!(When::parse(&ok).is_ok());
        let long = vec!["a"; MAX_SOURCE].join("&&");
        assert!(When::parse(&long).is_err());
        let wide = vec!["a"; 300].join("&&");
        assert!(When::parse(&wide).is_ok_and(|w| !w.eval(&Context::default())));
    }

    #[test]
    fn serde_round_trip_parses() {
        let a = w(r#"pane.is_ssh && focus == "terminal""#);
        let j = serde_json::to_string(&a).unwrap();
        assert_eq!(j, r#""pane.is_ssh && focus == \"terminal\"""#);
        assert_eq!(serde_json::from_str::<When>(&j).unwrap(), a);
        assert!(serde_json::from_str::<When>(r#""a &&""#).is_err());
        assert_eq!(
            serde_json::from_str::<When>(r#""""#).unwrap(),
            When::always()
        );
    }

    #[test]
    fn overlap_is_false_only_for_clashing_equalities() {
        let no = |a: &str, b: &str| {
            assert!(!w(a).may_overlap(&w(b)), "{a} vs {b}");
            assert!(!w(b).may_overlap(&w(a)), "{b} vs {a}");
        };
        let yes = |a: &str, b: &str| {
            assert!(w(a).may_overlap(&w(b)), "{a} vs {b}");
            assert!(w(b).may_overlap(&w(a)), "{b} vs {a}");
        };
        no(r#"focus == "a""#, r#"focus == "b""#);
        no(r#"focus == "a" && x"#, r#"y && focus == "b""#);
        no(r#"x && (focus == "a" && y)"#, r#"focus == "b""#);
        no(r#""a" == focus"#, r#"focus == "b""#);
        no(r#"focus == "a" || focus == "b""#, r#"focus == "c""#);
        no("k == true", "k == false");
        yes(r#"focus == "a""#, r#"focus == "a""#);
        yes(r#"focus == "a""#, r#"other == "b""#);
        yes(r#"focus == "a""#, r#"focus != "b""#);
        yes(r#"focus == "a""#, r#"!(focus == "a")"#);
        yes(r#"focus == "a""#, r#"focus == "b" || x"#);
        yes(r#"focus == "a" || y"#, r#"focus == "b""#);
        yes(r#"(focus == "a" || focus == "b")"#, r#"focus == "b""#);
        yes(r#"focus == "a""#, "");
        yes("", "");
        yes("k == true", r#"k == "true""#);
    }
}
