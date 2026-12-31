// SPDX-License-Identifier: GPL-3.0-or-later
//! The pattern of a mark rule: a small subset of regular expressions that a linear-time engine
//! (regex-automata) compiles without backtracking. The subset is checked here, at registration,
//! so a plugin cannot hand the matcher anything it does not expect.
//!
//! Accepted:
//! - an optional leading `(?i)` (ignore case)
//! - literal printable ASCII characters; the special ones `\ . | ? * + ( ) [ ] { } ^ $` need a `\`
//!   in front, and `^` and `$` are not accepted at all (a mark is not anchored)
//! - `.` (any character), the classes `\d \w \s \D \W \S`, and `\t`
//! - sets `[abc]`, `[a-z0-9_]`, `[^...]` with ASCII members, ranges and the classes above
//! - groups `( ... )` and `(?: ... )`, alternation `a|b`
//! - repetition `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}` with at most 64 as a number
//!
//! Refused: back references, look-around, `\b`, anchors, lazy repetition, flags other than a
//! leading `(?i)`, non-ASCII text, a pattern that can match the empty string, more than 256 bytes,
//! nesting deeper than 8, or an expanded size above 1000.

use serde::{Deserialize, Serialize};
use std::fmt;

/// The longest pattern in bytes.
pub const MAX_LEN: usize = 256;
const MAX_DEPTH: usize = 8;
const MAX_COUNT: usize = 64;
const MAX_SIZE: usize = 1000;

/// Why a pattern is refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    TooLong,
    /// Not part of the accepted subset, at this byte offset.
    Unsupported(usize),
    /// Malformed (unclosed group, bad range, ...), at this byte offset.
    Syntax(usize),
    /// Could match the empty string.
    MatchesEmpty,
    /// Nested too deep or expands too large.
    TooComplex,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => write!(f, "pattern longer than {MAX_LEN} bytes"),
            Self::Unsupported(at) => write!(f, "not in the accepted pattern subset (byte {at})"),
            Self::Syntax(at) => write!(f, "pattern syntax error (byte {at})"),
            Self::MatchesEmpty => f.write_str("pattern can match the empty string"),
            Self::TooComplex => f.write_str("pattern too deep or too large"),
        }
    }
}
impl std::error::Error for PatternError {}

/// A validated pattern. Deserializing validates too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct MarkPattern(String);

impl MarkPattern {
    pub fn new(s: &str) -> Result<Self, PatternError> {
        check(s)?;
        Ok(Self(s.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for MarkPattern {
    type Error = PatternError;
    fn try_from(s: String) -> Result<Self, PatternError> {
        check(&s)?;
        Ok(Self(s))
    }
}
impl From<MarkPattern> for String {
    fn from(p: MarkPattern) -> String {
        p.0
    }
}

/// Checks `s` against the accepted subset.
pub fn check(s: &str) -> Result<(), PatternError> {
    if s.len() > MAX_LEN {
        return Err(PatternError::TooLong);
    }
    let body = s.strip_prefix("(?i)").unwrap_or(s);
    let off = s.len() - body.len();
    let mut p = Parser {
        b: body.as_bytes(),
        i: 0,
        off,
        icase: off > 0,
    };
    if let Some(&c) = body.as_bytes().iter().find(|c| !(0x20..0x7f).contains(*c)) {
        let at = body.bytes().position(|x| x == c).unwrap_or(0) + off;
        return Err(PatternError::Unsupported(at));
    }
    let n = p.alt(0)?;
    if p.i != p.b.len() {
        return Err(p.syntax()); // a stray `)`
    }
    if n.nullable {
        return Err(PatternError::MatchesEmpty);
    }
    Ok(())
}

/// The size of the class `\c`, in units of the size limit (about 256 bytes of compiled automaton
/// each, from the limit of the matcher): the Unicode classes are far bigger than one character,
/// and a pattern the matcher cannot compile would be accepted here and then never mark anything.
fn class_size(c: u8) -> usize {
    match c {
        b'w' | b'W' => 200,
        b'D' => 50,
        b'd' => 20,
        b'S' => 8,
        b's' => 3,
        _ => 1,
    }
}

/// The size of a character that is not a literal (`.`, a negated set), in the same units.
const ANY_CHAR: usize = 8;

/// What a part of the pattern tells the caller: can it match nothing, and how big is it.
struct Node {
    nullable: bool,
    size: usize,
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    /// Bytes cut off in front (`(?i)`), for error offsets.
    off: usize,
    /// The pattern starts with `(?i)`.
    icase: bool,
}

/// A set under `(?i)` also holds the other case of every member, which costs the matcher about
/// four units (measured: [a-zA-Z0-9_] compiles 696 times, 2728 times without `(?i)`).
const ICASE_SET: usize = 4;

impl Parser<'_> {
    fn syntax(&self) -> PatternError {
        PatternError::Syntax(self.i + self.off)
    }
    fn unsupported(&self) -> PatternError {
        PatternError::Unsupported(self.i + self.off)
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn alt(&mut self, depth: usize) -> Result<Node, PatternError> {
        if depth > MAX_DEPTH {
            return Err(PatternError::TooComplex);
        }
        let mut n = self.concat(depth)?;
        while self.peek() == Some(b'|') {
            self.i += 1;
            let m = self.concat(depth)?;
            n = Node {
                nullable: n.nullable || m.nullable,
                size: add(n.size, m.size)?,
            };
        }
        Ok(n)
    }

    fn concat(&mut self, depth: usize) -> Result<Node, PatternError> {
        let mut n = Node {
            nullable: true,
            size: 0,
        };
        while !matches!(self.peek(), None | Some(b'|') | Some(b')')) {
            let a = self.repeat(depth)?;
            n = Node {
                nullable: n.nullable && a.nullable,
                size: add(n.size, a.size)?,
            };
        }
        Ok(n)
    }

    fn repeat(&mut self, depth: usize) -> Result<Node, PatternError> {
        let a = self.atom(depth)?;
        let (min, max) = match self.peek() {
            Some(b'*') => (0, 1),
            Some(b'+') => (1, 1),
            Some(b'?') => (0, 1),
            Some(b'{') => {
                self.i += 1;
                let lo = self.number()?;
                let hi = if self.peek() == Some(b',') {
                    self.i += 1;
                    if self.peek() == Some(b'}') {
                        lo + 1 // `{n,}`: n copies and a loop
                    } else {
                        let hi = self.number()?;
                        if hi < lo || hi == 0 {
                            return Err(self.syntax());
                        }
                        hi
                    }
                } else {
                    if lo == 0 {
                        return Err(self.syntax());
                    }
                    lo
                };
                if self.peek() != Some(b'}') {
                    return Err(self.syntax());
                }
                (lo, hi)
            }
            _ => return Ok(a),
        };
        self.i += 1;
        if matches!(self.peek(), Some(b'?' | b'*' | b'+' | b'{')) {
            return Err(self.unsupported()); // lazy or stacked repetition
        }
        let size = a.size.checked_mul(max).ok_or(PatternError::TooComplex)?;
        if size > MAX_SIZE {
            return Err(PatternError::TooComplex);
        }
        Ok(Node {
            nullable: a.nullable || min == 0,
            size,
        })
    }

    fn number(&mut self) -> Result<usize, PatternError> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
            if self.i - start > 3 {
                return Err(PatternError::TooComplex);
            }
        }
        let n: usize = std::str::from_utf8(&self.b[start..self.i])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| self.syntax())?;
        if n > MAX_COUNT {
            return Err(PatternError::TooComplex);
        }
        Ok(n)
    }

    fn atom(&mut self, depth: usize) -> Result<Node, PatternError> {
        let one = Node {
            nullable: false,
            size: 1,
        };
        match self.peek() {
            Some(b'(') => {
                self.i += 1;
                if self.peek() == Some(b'?') {
                    if self.b[self.i..].starts_with(b"?:") {
                        self.i += 2;
                    } else {
                        return Err(self.unsupported()); // flags, look-around, named groups
                    }
                }
                let n = self.alt(depth + 1)?;
                if self.peek() != Some(b')') {
                    return Err(self.syntax());
                }
                self.i += 1;
                Ok(n)
            }
            Some(b'[') => {
                self.i += 1;
                let mut size = self.set()?;
                if self.icase {
                    size = size.max(ICASE_SET);
                }
                Ok(Node {
                    nullable: false,
                    size,
                })
            }
            Some(b'\\') => {
                self.i += 1;
                self.escape()?;
                Ok(Node {
                    nullable: false,
                    size: class_size(self.b[self.i - 1]),
                })
            }
            Some(b'.') => {
                self.i += 1;
                // any Unicode character: measured at about six units (`.{64}` six times over)
                Ok(Node {
                    nullable: false,
                    size: ANY_CHAR,
                })
            }
            Some(b'^' | b'$') => Err(self.unsupported()),
            Some(b'*' | b'+' | b'?' | b'{' | b'}' | b']') => Err(self.syntax()),
            Some(_) => {
                self.i += 1;
                Ok(one)
            }
            None => Err(self.syntax()),
        }
    }

    /// After a `\`: a class, `\t`, or an escaped special character. Returns false for a class.
    fn escape(&mut self) -> Result<bool, PatternError> {
        let c = self.peek().ok_or_else(|| self.syntax())?;
        let literal = match c {
            b'd' | b'w' | b's' | b'D' | b'W' | b'S' => false,
            b't' | b'\\' | b'.' | b'|' | b'?' | b'*' | b'+' | b'(' | b')' | b'[' | b']' | b'{'
            | b'}' | b'^' | b'$' | b'-' | b'/' | b':' | b'@' | b'#' | b'%' | b'&' | b'=' | b'!'
            | b',' | b';' | b'~' | b'"' | b'\'' | b' ' => true,
            // `\b`, `\1`, `\p{..}`, and `\<` `\>` (word boundaries to the matcher, an error in a set)
            _ => return Err(self.unsupported()),
        };
        self.i += 1;
        Ok(literal)
    }

    /// Parses a set after its `[`; returns its size (see [`class_size`]).
    fn set(&mut self) -> Result<usize, PatternError> {
        let negated = self.peek() == Some(b'^');
        if negated {
            self.i += 1;
        }
        let mut members = 0;
        let mut size = 1;
        loop {
            let c = self.peek().ok_or_else(|| self.syntax())?;
            self.i += 1;
            let lo = match c {
                b']' if members > 0 => {
                    // the complement of a Unicode class is about as big as `\D`
                    return Ok(match (negated, size) {
                        (true, 1) => ANY_CHAR, // `[^x]` is any other Unicode character
                        (true, _) => size.max(class_size(b'D')),
                        _ => size,
                    });
                }
                b'[' => return Err(self.unsupported()), // nested sets, `[[:alpha:]]`
                b'\\' => {
                    if !self.escape()? {
                        members += 1;
                        size += class_size(self.b[self.i - 1]) - 1;
                        // a class cannot start a range: `[\s-z]` is an error for the matcher
                        if self.peek() == Some(b'-')
                            && self.b.get(self.i + 1).is_some_and(|&n| n != b']')
                        {
                            return Err(self.syntax());
                        }
                        continue;
                    }
                    unescaped(self.b[self.i - 1])
                }
                // A bare `-` is a member only first or last (`[-a]`, `[a-]`); in the middle the
                // matcher reads it as a range operator in ways this subset does not follow
                // (`[a-b-c]`, `[--|-x]`): write `\-`.
                b'-' if members > 0 && self.peek() != Some(b']') => return Err(self.syntax()),
                b'-' if self.peek() == Some(b'-') => return Err(self.syntax()),
                // `&&`, `~~` (and `--`, above) are set operators to the matcher, and a long chain
                // of them is nested deeper than its limit: not a pair of literals here.
                b'&' | b'~' if self.peek() == Some(c) => return Err(self.unsupported()),
                c => c,
            };
            members += 1;
            // a range `lo-hi`; a `-` before `]` is a literal
            if self.peek() == Some(b'-') && self.b.get(self.i + 1).is_some_and(|&n| n != b']') {
                self.i += 1;
                let hi = match self.peek().ok_or_else(|| self.syntax())? {
                    b'\\' => {
                        self.i += 1;
                        if !self.escape()? {
                            return Err(self.syntax());
                        }
                        unescaped(self.b[self.i - 1])
                    }
                    b'[' | b']' => return Err(self.syntax()),
                    c => {
                        self.i += 1;
                        c
                    }
                };
                if hi < lo {
                    return Err(self.syntax());
                }
            }
        }
    }
}

/// The character an escape stands for, as a range boundary (`\t` is a tab, not a `t`).
fn unescaped(c: u8) -> u8 {
    if c == b't' {
        b'\t'
    } else {
        c
    }
}

fn add(a: usize, b: usize) -> Result<usize, PatternError> {
    let n = a.saturating_add(b);
    if n > MAX_SIZE {
        Err(PatternError::TooComplex)
    } else {
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_subset() {
        for ok in [
            "CVE-\\d{4}-\\d{4,7}",
            "(?i)error|fail(ed|ure)?",
            "[a-z0-9_.-]+@[a-z]+\\.[a-z]{2,}",
            "[^\\s]+",
            "(?:ab)+c",
            "a\\.b",
            "[\\w-]+",
            "10\\.\\d+\\.\\d+\\.\\d+",
        ] {
            assert!(check(ok).is_ok(), "{ok}: {:?}", check(ok));
        }
    }

    #[test]
    fn refuses_what_a_linear_engine_does_not_take() {
        for (bad, why) in [
            ("(a)\\1", "back reference"),
            ("a(?=b)", "look-ahead"),
            ("(?<=a)b", "look-behind"),
            ("\\bfoo", "word boundary"),
            ("\\<foo\\>", "word boundary"),
            ("[a\\>]x", "word boundary in a set"),
            ("[\\s-z]x", "a class starts a range"),
            ("[a-b-c]x", "a bare dash in the middle"),
            ("[a&&b]x", "set intersection"),
            ("[a~~b]x", "symmetric difference"),
            ("[--|-b]x", "a bare dash in the middle"),
            ("[a\\d-|b]x", "a class starts a range"),
            ("^foo", "anchor"),
            ("foo$", "anchor"),
            ("a*?", "lazy"),
            ("a**", "stacked"),
            ("(?s)a", "flag"),
            ("(?P<n>a)", "named group"),
            ("[[:alpha:]]", "posix class"),
            ("\\p{L}", "unicode class"),
            ("é", "non ASCII"),
            ("a\u{7}", "control character"),
        ] {
            assert!(check(bad).is_err(), "{why}: {bad:?}");
        }
    }

    #[test]
    fn refuses_malformed_patterns() {
        for bad in [
            "(a", "a)", "[abc", "[]", "[z-a]", "a{", "a{2", "a{2,1}", "a{0}", "{2}", "*a", "+",
            "a|*", "\\", "[a-]x[",
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn refuses_a_pattern_that_matches_nothing_at_all() {
        for bad in [
            "a*", "a?", "(a|)", "()", "(a*)(b*)", "|", "", "(?i)", "x{0,3}",
        ] {
            assert_eq!(check(bad), Err(PatternError::MatchesEmpty), "{bad:?}");
        }
        assert!(check("a*b").is_ok());
        assert!(check("(a*)+b?c").is_ok());
    }

    #[test]
    fn unicode_classes_count_by_their_real_size() {
        // The matcher (Unicode mode, 256 KiB of automaton) compiles five `\w` but not six: a
        // pattern it cannot compile must be refused here, not accepted and then never mark.
        assert!(check(r"\w{5}").is_ok());
        for bad in [
            r"\w{6}",
            r"\w{64}\D[^x]-{1,}",
            r"[\w-]{6}",
            r"[^\w]{6}",
            r"\D{21}",
            r"[^\d]{21}",
        ] {
            assert_eq!(check(bad), Err(PatternError::TooComplex), "{bad:?}");
        }
        assert!(check(r"\D{20}").is_ok());
        assert!(check(r"\d{50}").is_ok());
        assert!(check(r"\w+@\w+\.\w+").is_ok());
        assert!(check(r"[a-z]{64}.{64}\s{64}").is_ok());
        // `.` and a negated set are Unicode too (measured: 252 of them compile, not 1000), and a
        // set under `(?i)` holds both cases: nested repetition must multiply their weight.
        for bad in [
            "(Ta)(T.{6}){64}",
            "(.{64}){3}",
            "([^x]{64}){3}",
            "(?i)([a-z]{20}){50}",
            "(?i)(([ -~]{1}){20}){50}",
        ] {
            assert_eq!(check(bad), Err(PatternError::TooComplex), "{bad:?}");
        }
        assert!(check(".{64}").is_ok());
        assert!(check("[^x]{64}").is_ok());
        assert!(check("(?i)[a-z]{64}").is_ok());
    }

    #[test]
    fn bounds_length_depth_and_size() {
        assert_eq!(check(&"a".repeat(MAX_LEN + 1)), Err(PatternError::TooLong));
        assert!(check(&"a".repeat(MAX_LEN)).is_ok());
        let deep = format!("{}a{}", "(".repeat(20), ")".repeat(20));
        assert_eq!(check(&deep), Err(PatternError::TooComplex));
        assert!(check("a{65}").is_err());
        // nested counted repetition would blow up the automaton
        assert_eq!(check("((a{64}){64}){64}"), Err(PatternError::TooComplex));
        assert_eq!(check("(a{60}b{60}){20}"), Err(PatternError::TooComplex));
        assert!(check("a{9999}").is_err());
    }

    #[test]
    fn serde_validates() {
        let p: MarkPattern = serde_json::from_str("\"CVE-\\\\d+\"").unwrap();
        assert_eq!(p.as_str(), "CVE-\\d+");
        assert!(serde_json::from_str::<MarkPattern>("\"(a)\\\\1\"").is_err());
        assert_eq!(serde_json::to_string(&p).unwrap(), "\"CVE-\\\\d+\"");
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let mut s = 0x9e3779b97f4a7c15u64;
        let alphabet = b"()[]{}|?*+.\\^$-:ab01,dws";
        for _ in 0..20_000 {
            let n = 1 + (s % 40) as usize;
            let t: String = (0..n)
                .map(|_| {
                    s ^= s << 13;
                    s ^= s >> 7;
                    s ^= s << 17;
                    alphabet[(s % alphabet.len() as u64) as usize] as char
                })
                .collect();
            let _ = check(&t);
        }
    }
}
