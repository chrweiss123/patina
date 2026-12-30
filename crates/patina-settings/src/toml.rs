// SPDX-License-Identifier: GPL-3.0-or-later
//! The small TOML subset of the settings file.
//!
//! Read: `[a.b]` tables with bare dotted names, `key = value` and dotted keys (`a.b = 1`),
//! values of `true`/`false`, integers (also `+1`, `-1`, `1_000`), floats (`1.5`, `1e3`),
//! `"basic"` strings with escapes, `'literal'` strings, and arrays of those (also over several
//! lines, with a trailing comma and comments). Everything else (inline tables, `[[tables]]`,
//! multi-line strings, dates, quoted keys, `inf`/`nan`) is a syntax issue, never a crash and
//! never silently skipped.
//!
//! Written: only what the schema's non-default values need; keys sorted, one `[table]` per
//! key prefix.

use crate::value::{Value, MAX_DEPTH, MAX_LIST, MAX_TEXT};
use std::collections::BTreeSet;

/// Longest settings file read (bytes). A larger one is refused whole.
pub const MAX_INPUT: usize = 1024 * 1024;
const MAX_KEY: usize = 256;

pub(crate) struct Entry {
    pub line: usize,
    pub key: String,
    pub value: Value,
}

/// A problem found while reading, with the (1-based) line.
pub(crate) struct Problem {
    pub line: usize,
    pub key: Option<String>,
    pub kind: ProblemKind,
}

pub(crate) enum ProblemKind {
    Syntax(&'static str),
    Duplicate,
    TooLarge,
}

pub(crate) fn parse(text: &str) -> (Vec<Entry>, Vec<Problem>) {
    if text.len() > MAX_INPUT {
        let p = Problem {
            line: 0,
            key: None,
            kind: ProblemKind::TooLarge,
        };
        return (Vec::new(), vec![p]);
    }
    let mut p = Parser {
        s: text.strip_prefix('\u{feff}').unwrap_or(text),
        pos: 0,
        line: 1,
    };
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut table = String::new();
    // After a table header that was not understood, its keys must not land in the table before.
    let mut skipping = false;
    loop {
        p.skip_blank();
        if p.eof() {
            break;
        }
        let line = p.line;
        let is_header = p.peek() == Some('[');
        match p.statement(&mut table) {
            Ok(None) => skipping = false,
            Ok(Some(_)) if skipping => problems.push(Problem {
                line,
                key: None,
                kind: ProblemKind::Syntax("a key below a table header that was not understood"),
            }),
            Ok(Some((key, value))) => {
                let key = if table.is_empty() {
                    key
                } else {
                    format!("{table}.{key}")
                };
                match conflict(&seen, &key) {
                    Some(kind) => problems.push(Problem {
                        line,
                        key: Some(key),
                        kind,
                    }),
                    None => {
                        seen.insert(key.clone());
                        entries.push(Entry { line, key, value });
                    }
                }
            }
            Err(why) => {
                skipping |= is_header;
                problems.push(Problem {
                    line,
                    key: None,
                    kind: ProblemKind::Syntax(why),
                });
                p.skip_line();
            }
        }
    }
    (entries, problems)
}

/// A key twice, or a key that is the start (at a dot) of another: TOML would refuse it.
fn conflict(seen: &BTreeSet<String>, key: &str) -> Option<ProblemKind> {
    if seen.contains(key) {
        return Some(ProblemKind::Duplicate);
    }
    let mut head = key;
    while let Some((h, _)) = head.rsplit_once('.') {
        if seen.contains(h) {
            return Some(ProblemKind::Syntax("a key is also used as a table"));
        }
        head = h;
    }
    let below = format!("{key}.");
    match seen.range(below.clone()..).next() {
        Some(other) if other.starts_with(&below) => {
            Some(ProblemKind::Syntax("a table is also used as a key"))
        }
        _ => None,
    }
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
    line: usize,
}

type R<T> = Result<T, &'static str>;

impl Parser<'_> {
    fn eof(&self) -> bool {
        self.pos >= self.s.len()
    }
    fn peek(&self) -> Option<char> {
        self.s[self.pos..].chars().next()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.bump();
        }
    }
    fn skip_comment(&mut self) {
        if self.peek() == Some('#') {
            while !matches!(self.peek(), None | Some('\n')) {
                self.bump();
            }
        }
    }
    /// Spaces, comments and line breaks.
    fn skip_blank(&mut self) {
        loop {
            self.skip_spaces();
            self.skip_comment();
            if !matches!(self.peek(), Some('\n' | '\r')) {
                return;
            }
            self.bump();
        }
    }
    /// To the end of the line, including the line break.
    fn skip_line(&mut self) {
        while let Some(c) = self.bump() {
            if c == '\n' {
                return;
            }
        }
    }
    fn end_of_statement(&mut self) -> R<()> {
        self.skip_spaces();
        self.skip_comment();
        match self.peek() {
            None | Some('\n') => Ok(()),
            Some('\r') => {
                self.bump();
                if matches!(self.peek(), None | Some('\n')) {
                    Ok(())
                } else {
                    Err("a stray carriage return")
                }
            }
            Some(_) => Err("unexpected text after the value"),
        }
    }

    /// A table header (sets `table`, returns `None`) or `key = value`.
    fn statement(&mut self, table: &mut String) -> R<Option<(String, Value)>> {
        if self.eat('[') {
            if self.peek() == Some('[') {
                return Err("arrays of tables are not supported");
            }
            self.skip_spaces();
            let name = self.key()?;
            self.skip_spaces();
            if !self.eat(']') {
                return Err("a table header needs a closing bracket");
            }
            self.end_of_statement()?;
            *table = name;
            return Ok(None);
        }
        let key = self.key()?;
        self.skip_spaces();
        if !self.eat('=') {
            return Err("a key needs a value (`key = value`)");
        }
        self.skip_spaces();
        let value = self.value(0)?;
        self.end_of_statement()?;
        Ok(Some((key, value)))
    }

    /// A bare dotted key.
    fn key(&mut self) -> R<String> {
        let start = self.pos;
        loop {
            let part = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-')
            {
                self.bump();
            }
            if self.pos == part {
                return Err(match self.peek() {
                    Some('"' | '\'') => "quoted keys are not supported",
                    _ => "a key is missing or has a character that is not allowed",
                });
            }
            if self.pos - start > MAX_KEY {
                return Err("the key is too long");
            }
            if !self.eat('.') {
                return Ok(self.s[start..self.pos].to_owned());
            }
        }
    }

    fn value(&mut self, depth: usize) -> R<Value> {
        match self.peek() {
            Some('"') => self.basic_string().map(Value::Text),
            Some('\'') => self.literal_string().map(Value::Text),
            Some('[') => self.array(depth),
            Some('{') => Err("inline tables are not supported"),
            Some(_) => self.scalar(),
            None => Err("the value is missing"),
        }
    }

    fn array(&mut self, depth: usize) -> R<Value> {
        if depth >= MAX_DEPTH {
            return Err("arrays are nested too deeply");
        }
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_blank();
            if self.eat(']') {
                return Ok(Value::List(items));
            }
            if items.len() >= MAX_LIST {
                return Err("the array has too many elements");
            }
            items.push(self.value(depth + 1)?);
            self.skip_blank();
            if self.eat(',') {
                continue;
            }
            if self.eat(']') {
                return Ok(Value::List(items));
            }
            return Err("an array needs a comma or a closing bracket");
        }
    }

    fn literal_string(&mut self) -> R<String> {
        self.bump();
        if self.s[self.pos..].starts_with("''") {
            return Err("multi-line strings are not supported");
        }
        let start = self.pos;
        loop {
            match self.bump() {
                Some('\'') => return Ok(self.s[start..self.pos - 1].to_owned()),
                Some(c) if c.is_control() && c != '\t' => {
                    return Err("a control character in a string")
                }
                Some(_) if self.pos - start > MAX_TEXT => return Err("the string is too long"),
                Some(_) => {}
                None => return Err("a string is not closed"),
            }
        }
    }

    fn basic_string(&mut self) -> R<String> {
        self.bump();
        if self.s[self.pos..].starts_with("\"\"") {
            return Err("multi-line strings are not supported");
        }
        let mut out = String::new();
        loop {
            let c = self.bump().ok_or("a string is not closed")?;
            if out.len() > MAX_TEXT {
                return Err("the string is too long");
            }
            match c {
                '"' => return Ok(out),
                '\\' => out.push(self.escape()?),
                c if c.is_control() && c != '\t' => return Err("a control character in a string"),
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self) -> R<char> {
        let digits = match self.bump().ok_or("a string is not closed")? {
            'b' => return Ok('\u{8}'),
            't' => return Ok('\t'),
            'n' => return Ok('\n'),
            'f' => return Ok('\u{c}'),
            'r' => return Ok('\r'),
            '"' => return Ok('"'),
            '\\' => return Ok('\\'),
            'u' => 4,
            'U' => 8,
            _ => return Err("an unknown escape in a string"),
        };
        let mut code = 0u32;
        for _ in 0..digits {
            let d = self.bump().and_then(|c| c.to_digit(16));
            code = code * 16 + d.ok_or("a bad \\u escape in a string")?;
        }
        char::from_u32(code).ok_or("a bad \\u escape in a string")
    }

    fn scalar(&mut self) -> R<Value> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if !c.is_whitespace() && !matches!(c, ',' | ']' | '#' | '[' | '{' | '"' | '\''))
        {
            self.bump();
        }
        let token = &self.s[start..self.pos];
        match token {
            "true" => return Ok(Value::Bool(true)),
            "false" => return Ok(Value::Bool(false)),
            _ => {}
        }
        number(token).ok_or("not a value this file understands")
    }
}

fn number(token: &str) -> Option<Value> {
    let digits = |s: &str| {
        !s.is_empty()
            && !s.starts_with('_')
            && !s.ends_with('_')
            && !s.contains("__")
            && s.bytes().all(|b| b.is_ascii_digit() || b == b'_')
    };
    let unsigned = token.strip_prefix(['+', '-']).unwrap_or(token);
    if digits(unsigned) {
        return token.replace('_', "").parse().ok().map(Value::Int);
    }
    // A float: digits, optional `.digits`, optional exponent; nothing else (no inf, nan, hex).
    let (mantissa, exp) = match unsigned.find(['e', 'E']) {
        Some(i) => (&unsigned[..i], Some(&unsigned[i + 1..])),
        None => (unsigned, None),
    };
    let (int, frac) = match mantissa.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (mantissa, None),
    };
    let exp_ok = exp.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)));
    if !digits(int) || !frac.is_none_or(digits) || !exp_ok || (frac.is_none() && exp.is_none()) {
        return None;
    }
    token
        .replace('_', "")
        .parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
        .map(Value::Float)
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

/// The text of `entries` (key, value): keys sorted, grouped in `[tables]` by their prefix.
pub(crate) fn write<'a>(entries: impl Iterator<Item = (&'a str, &'a Value)>) -> String {
    let mut rows: Vec<(&str, &str, &Value)> = entries
        .map(|(key, v)| match key.rsplit_once('.') {
            Some((table, name)) => (table, name, v),
            None => ("", key, v),
        })
        .collect();
    rows.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let mut out = String::new();
    let mut current = "";
    for (table, name, v) in rows {
        if table != current {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push('[');
            out.push_str(table);
            out.push_str("]\n");
            current = table;
        }
        out.push_str(name);
        out.push_str(" = ");
        write_value(&mut out, v);
        out.push('\n');
    }
    out
}

fn write_value(out: &mut String, v: &Value) {
    match v {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        // `{:?}` always shows a `.0` or an exponent, so a float stays a float.
        Value::Float(f) if f.is_finite() => out.push_str(&format!("{f:?}")),
        // Never stored; written as text rather than as something the reader refuses.
        Value::Float(_) => out.push_str("\"nan\""),
        Value::Text(s) => write_string(out, s),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_value(out, item);
            }
            out.push(']');
        }
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
