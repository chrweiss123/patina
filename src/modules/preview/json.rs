// SPDX-License-Identifier: GPL-3.0-or-later
//! A strict JSON reader for the preview: keeps the order of keys and the text of numbers,
//! reads at most [`MAX_DEPTH`] levels and [`MAX_NODES`] values, and never recurses deeper than
//! that, so a hostile file ends in an error, not in a crash or a long wait.

use super::tree::{cut, err, Budget, ParseError, Value, Why, MAX_DEPTH};

pub fn parse(text: &str) -> Result<Value, ParseError> {
    // A byte order mark is no part of the document (JSON from Windows tools starts with one).
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut p = P {
        s: text.as_bytes(),
        at: 0,
        line: 1,
        budget: Budget::default(),
    };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.at != p.s.len() {
        return err(p.line, Why::Syntax);
    }
    Ok(v)
}

struct P<'a> {
    s: &'a [u8],
    at: usize,
    line: usize,
    budget: Budget,
}

impl P<'_> {
    fn ws(&mut self) {
        while let Some(&b) = self.s.get(self.at) {
            match b {
                b'\n' => self.line += 1,
                b' ' | b'\t' | b'\r' => {}
                _ => break,
            }
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn fail<T>(&self) -> Result<T, ParseError> {
        err(self.line, Why::Syntax)
    }

    fn word(&mut self, w: &str, v: Value) -> Result<Value, ParseError> {
        if self.s[self.at..].starts_with(w.as_bytes()) {
            self.at += w.len();
            Ok(v)
        } else {
            self.fail()
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.budget.take(self.line)?;
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::Str(cut(self.string()?))),
            Some(b't') => self.word("true", Value::Bool(true)),
            Some(b'f') => self.word("false", Value::Bool(false)),
            Some(b'n') => self.word("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => self.fail(),
        }
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.at;
        let digits = |p: &mut Self| {
            let from = p.at;
            while p.peek().is_some_and(|b| b.is_ascii_digit()) {
                p.at += 1;
            }
            p.at > from
        };
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        if self.peek() == Some(b'0') {
            self.at += 1;
        } else if !digits(self) {
            return self.fail();
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if !digits(self) {
                return self.fail();
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if !digits(self) {
                return self.fail();
            }
        }
        // ASCII only, so the slice is valid text.
        let text = String::from_utf8_lossy(&self.s[start..self.at]).into_owned();
        Ok(Value::Num(cut(text)))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let mut n = 0;
        for _ in 0..4 {
            let d = self.peek().and_then(|b| (b as char).to_digit(16));
            let Some(d) = d else { return self.fail() };
            n = n * 16 + d;
            self.at += 1;
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.at += 1; // the quote
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(b) = self.peek() else {
                return self.fail();
            };
            self.at += 1;
            match b {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return self.fail();
                    };
                    self.at += 1;
                    let c = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xd800..0xdc00).contains(&hi)
                                && self.s[self.at..].starts_with(b"\\u")
                            {
                                self.at += 2;
                                let lo = self.hex4()?;
                                if (0xdc00..0xe000).contains(&lo) {
                                    0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
                                } else {
                                    0xfffd
                                }
                            } else {
                                hi
                            };
                            char::from_u32(code).unwrap_or('\u{fffd}')
                        }
                        _ => return self.fail(),
                    };
                    let mut buf = [0; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
                0..=0x1f => return self.fail(),
                _ => out.push(b),
            }
            // A string is cut when stored; stop collecting far before memory matters.
            if out.len() > 8 * super::tree::MAX_SCALAR {
                self.skip_string()?;
                break;
            }
        }
        // The input is valid UTF-8 (a `&str`) and escapes are encoded whole; a cut may split
        // a character, which `from_utf8_lossy` repairs.
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// The rest of a string that is too long to keep.
    fn skip_string(&mut self) -> Result<(), ParseError> {
        loop {
            match self.peek() {
                None | Some(0..=0x1f) => return self.fail(),
                Some(b'"') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(b'\\') => self.at += 2,
                Some(_) => self.at += 1,
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth >= MAX_DEPTH {
            return err(self.line, Why::TooDeep);
        }
        self.at += 1;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.at += 1;
            return Ok(Value::List(items));
        }
        loop {
            self.ws();
            items.push(self.value(depth + 1)?);
            self.ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b']') => {
                    self.at += 1;
                    return Ok(Value::List(items));
                }
                _ => return self.fail(),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth >= MAX_DEPTH {
            return err(self.line, Why::TooDeep);
        }
        self.at += 1;
        let mut pairs = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.at += 1;
            return Ok(Value::Map(pairs));
        }
        loop {
            self.ws();
            if self.peek() != Some(b'"') {
                return self.fail();
            }
            let key = cut(self.string()?);
            self.ws();
            if self.peek() != Some(b':') {
                return self.fail();
            }
            self.at += 1;
            self.ws();
            pairs.push((key, self.value(depth + 1)?));
            self.ws();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(b'}') => {
                    self.at += 1;
                    return Ok(Value::Map(pairs));
                }
                _ => return self.fail(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_order_mark_before_the_document_is_not_a_syntax_error() {
        assert!(parse("\u{feff}{\"a\": 1}").is_ok());
        // Only at the very start; inside the document it is still a stray character.
        assert!(parse("{\u{feff}\"a\": 1}").is_err());
    }

    #[test]
    fn reads_everything_json_has_in_file_order() {
        let v = parse(
            r#" {"b": [1, -2.5e3, true, null], "a": {"x": "h\u00e9\n\ud83d\ude00"}, "b": 0} "#,
        )
        .unwrap();
        let Value::Map(m) = v else { panic!() };
        assert_eq!(m[0].0, "b");
        assert_eq!(m[1].0, "a");
        assert_eq!(m[2].0, "b", "a repeated key stays");
        assert_eq!(
            m[0].1,
            Value::List(vec![
                Value::Num("1".into()),
                Value::Num("-2.5e3".into()),
                Value::Bool(true),
                Value::Null
            ])
        );
        assert_eq!(
            m[1].1,
            Value::Map(vec![("x".into(), Value::Str("hé\n😀".into()))])
        );
    }

    #[test]
    fn broken_json_names_the_line() {
        for bad in [
            "",
            "{",
            "[1,]",
            "{\"a\" 1}",
            "01",
            "1.",
            "\"a",
            "nul",
            "[1] 2",
            "\"\u{1}\"",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse("[1,\n2,\n x]").unwrap_err().line, 3);
    }

    #[test]
    fn deep_nesting_is_refused_without_a_deep_stack() {
        let deep = "[".repeat(100_000);
        assert_eq!(parse(&deep).unwrap_err().why, Why::TooDeep);
        let ok = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok).is_ok());
        let one_more = format!(
            "{}1{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        assert_eq!(parse(&one_more).unwrap_err().why, Why::TooDeep);
    }

    #[test]
    fn too_many_values_are_refused() {
        let wide = format!("[{}]", "0,".repeat(super::super::tree::MAX_NODES) + "0");
        assert_eq!(parse(&wide).unwrap_err().why, Why::TooMany);
    }

    #[test]
    fn a_huge_string_is_cut() {
        let big = format!("\"{}\"", "a".repeat(1 << 20));
        let Value::Str(s) = parse(&big).unwrap() else {
            panic!()
        };
        assert!(s.chars().count() <= super::super::tree::MAX_SCALAR + 1);
        let escapes = format!("\"{}\"", "\\n".repeat(1 << 20));
        assert!(parse(&escapes).is_ok());
    }
}
