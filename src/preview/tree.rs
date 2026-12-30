// SPDX-License-Identifier: GPL-3.0-or-later
//! The value tree of JSON and YAML documents, and the limits every parser keeps. Nothing here
//! allocates more than the limits allow, whatever the input says.

/// Deepest nesting of arrays and objects.
pub const MAX_DEPTH: usize = 64;
/// Most values (every scalar, array and object counts one) in one document.
pub const MAX_NODES: usize = 200_000;
/// Longest scalar kept, in characters; a longer one is cut and ends in `…`.
pub const MAX_SCALAR: usize = 2000;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    /// A number as it was written (never converted, so no precision is lost).
    Num(String),
    Str(String),
    List(Vec<Value>),
    /// Pairs in file order; a repeated key stays as it is.
    Map(Vec<(String, Value)>),
}

/// Why a document could not be read as a tree. The line is 1-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub why: Why,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Syntax,
    TooDeep,
    TooMany,
    /// YAML anchors, aliases, tags, merge keys: never expanded, so never read.
    YamlReference,
    /// YAML that is valid but outside the subset (multi-line plain scalars, complex keys, ...).
    YamlFeature,
}

pub fn err<T>(line: usize, why: Why) -> Result<T, ParseError> {
    Err(ParseError { line, why })
}

/// Counts the values of a document against [`MAX_NODES`].
#[derive(Default)]
pub struct Budget(usize);

impl Budget {
    pub fn take(&mut self, line: usize) -> Result<(), ParseError> {
        self.0 += 1;
        if self.0 > MAX_NODES {
            return err(line, Why::TooMany);
        }
        Ok(())
    }
}

/// `s` cut to [`MAX_SCALAR`] characters.
pub fn cut(s: String) -> String {
    match s.char_indices().nth(MAX_SCALAR) {
        None => s,
        Some((at, _)) => {
            let mut s = s;
            s.truncate(at);
            s.push('…');
            s
        }
    }
}

/// The one-line form of a scalar or the head of a container, as the tree view shows it.
pub fn summary(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Num(n) => n.clone(),
        Value::Str(s) => format!("\"{}\"", s.replace('\n', "\\n")),
        Value::List(l) => format!("[{}]", l.len()),
        Value::Map(m) => format!("{{{}}}", m.len()),
    }
}

/// How many values the tree holds (tests).
#[cfg(test)]
pub fn count(v: &Value) -> usize {
    1 + match v {
        Value::List(l) => l.iter().map(count).sum(),
        Value::Map(m) => m.iter().map(|(_, v)| count(v)).sum(),
        _ => 0,
    }
}
