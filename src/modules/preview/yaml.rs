// SPDX-License-Identifier: GPL-3.0-or-later
//! A reader for the part of YAML that configuration files use: block mappings and sequences
//! by indentation, flow collections and quoted or plain scalars on one line, `|` and `>` block
//! scalars, comments, a leading `---`.
//!
//! What it never does: anchors (`&x`), aliases (`*x`), tags (`!x`) and merge keys are refused,
//! not expanded, so no document can grow beyond its own size (no "billion laughs"). Multi-line
//! plain or quoted scalars, complex keys (`? `), directives and tab indentation are refused too
//! (`Why::YamlFeature`); the preview then shows the file as text. Only the first document is
//! read. Depth, value count and scalar length are bounded as for JSON.

use super::tree::{cut, err, Budget, ParseError, Value, Why, MAX_DEPTH};

/// The first document of `text`; `more` tells that another one follows (not shown).
pub fn parse(text: &str) -> Result<(Value, bool), ParseError> {
    let mut lines: Vec<Line> = Vec::new();
    let mut more = false;
    for (i, raw) in text.lines().enumerate() {
        let raw = raw.trim_end_matches('\r');
        if raw.starts_with("---") && (raw.len() == 3 || raw[3..].starts_with([' ', '\t'])) {
            if lines.iter().any(|l| !l.blank()) {
                more = true;
                break;
            }
            // `--- text` puts a value on the marker line; not supported unless empty.
            if !raw[3..].trim().is_empty() && !raw[3..].trim_start().starts_with('#') {
                return err(i + 1, Why::YamlFeature);
            }
            continue;
        }
        if raw.starts_with("...") && raw.len() == 3 {
            more = text.lines().skip(i + 1).any(|l| !l.trim().is_empty());
            break;
        }
        if raw.starts_with('%') && lines.is_empty() {
            return err(i + 1, Why::YamlFeature);
        }
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        if raw[indent..].starts_with('\t') && !raw[indent..].trim().is_empty() {
            return err(i + 1, Why::YamlFeature);
        }
        lines.push(Line {
            no: i + 1,
            indent,
            raw: raw.to_owned(),
            text: raw[indent..].to_owned(),
        });
    }
    let mut p = P {
        lines,
        at: 0,
        budget: Budget::default(),
    };
    p.skip_blank();
    if p.at >= p.lines.len() {
        return Ok((Value::Null, more));
    }
    let indent = p.lines[p.at].indent;
    let v = p.block(indent, 0)?;
    p.skip_blank();
    if p.at < p.lines.len() {
        return err(p.lines[p.at].no, Why::Syntax);
    }
    Ok((v, more))
}

struct Line {
    no: usize,
    indent: usize,
    /// The whole line, for block scalars.
    raw: String,
    /// The line without its indentation.
    text: String,
}

impl Line {
    fn blank(&self) -> bool {
        self.text.is_empty() || self.text.starts_with('#')
    }
}

struct P {
    lines: Vec<Line>,
    at: usize,
    budget: Budget,
}

/// The index of the `:` that ends a plain or quoted key in `s`, if `s` is `key: value`.
fn key_end(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'"' | b'\'')) {
        let q = b[0];
        i = 1;
        while i < b.len() {
            if q == b'"' && b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == q {
                if q == b'\'' && b.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                i += 1;
                break;
            }
            i += 1;
        }
        return (b.get(i) == Some(&b':') && b.get(i + 1).is_none_or(|c| *c == b' ')).then_some(i);
    }
    if matches!(b.first(), Some(b'[' | b'{')) {
        return None;
    }
    while i < b.len() {
        if b[i] == b':' && b.get(i + 1).is_none_or(|c| *c == b' ') {
            return Some(i);
        }
        // a comment ends the line before any key colon
        if b[i] == b'#' && i > 0 && b[i - 1] == b' ' {
            return None;
        }
        i += 1;
    }
    None
}

/// `s` without a trailing comment (a `#` after a space, outside quotes).
fn strip_comment(s: &str) -> &str {
    let mut quote = None;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (quote, b[i]) {
            (None, b'"' | b'\'')
                if i == 0 || matches!(b[i - 1], b' ' | b'[' | b'{' | b',' | b':') =>
            {
                quote = Some(b[i]);
            }
            (Some(b'"'), b'\\') => i += 1,
            (Some(q), c) if c == q => quote = None,
            (None, b'#') if i == 0 || b[i - 1] == b' ' => return s[..i].trim_end(),
            _ => {}
        }
        i += 1;
    }
    s.trim_end()
}

impl P {
    fn skip_blank(&mut self) {
        while self.lines.get(self.at).is_some_and(Line::blank) {
            self.at += 1;
        }
    }

    fn no(&self) -> usize {
        self.lines.get(self.at).map_or(0, |l| l.no)
    }

    /// The node that starts at the current line, whose indentation is `indent`.
    fn block(&mut self, indent: usize, depth: usize) -> Result<Value, ParseError> {
        if depth >= MAX_DEPTH {
            return err(self.no(), Why::TooDeep);
        }
        let no = self.no();
        self.budget.take(no)?;
        let text = self.lines[self.at].text.clone();
        if text == "-" || text.starts_with("- ") {
            return self.sequence(indent, depth);
        }
        if text.starts_with("? ") || text == "?" {
            return err(no, Why::YamlFeature);
        }
        if key_end(&text).is_some() {
            return self.mapping(indent, depth);
        }
        // a lone scalar or flow collection
        self.at += 1;
        let v = self.inline(strip_comment(&text), no, depth)?;
        self.skip_blank();
        if self.lines.get(self.at).is_some_and(|l| l.indent >= indent) {
            return err(self.no(), Why::YamlFeature);
        }
        Ok(v)
    }

    fn sequence(&mut self, indent: usize, depth: usize) -> Result<Value, ParseError> {
        let mut items = Vec::new();
        loop {
            self.skip_blank();
            let Some(line) = self.lines.get(self.at) else {
                break;
            };
            if line.indent != indent || !(line.text == "-" || line.text.starts_with("- ")) {
                if line.indent > indent {
                    return err(line.no, Why::Syntax);
                }
                break;
            }
            let no = line.no;
            let rest = line.text[1..].trim_start_matches(' ').to_owned();
            let offset = line.text.len() - rest.len();
            let rest_clean = strip_comment(&rest);
            if rest_clean.is_empty() {
                self.at += 1;
                self.skip_blank();
                match self.lines.get(self.at) {
                    Some(next) if next.indent > indent => {
                        let i = next.indent;
                        items.push(self.block(i, depth + 1)?);
                    }
                    _ => {
                        self.budget.take(no)?;
                        items.push(Value::Null);
                    }
                }
            } else if rest_clean.starts_with(['|', '>']) {
                self.at += 1;
                self.budget.take(no)?;
                items.push(self.block_scalar(rest_clean, indent, no)?);
            } else if rest_clean == "-"
                || rest_clean.starts_with("- ")
                || key_end(rest_clean).is_some()
            {
                // "- key: v" and "- - x": the rest of the line is a node of its own, indented
                // by what stands in front of it.
                let l = &mut self.lines[self.at];
                l.indent = indent + offset;
                l.text = rest;
                let i = l.indent;
                items.push(self.block(i, depth + 1)?);
            } else {
                self.at += 1;
                self.budget.take(no)?;
                items.push(self.inline(rest_clean, no, depth + 1)?);
                self.no_continuation(indent)?;
            }
        }
        Ok(Value::List(items))
    }

    /// A line indented deeper than its parent after a one-line value would continue it.
    fn no_continuation(&mut self, indent: usize) -> Result<(), ParseError> {
        self.skip_blank();
        match self.lines.get(self.at) {
            Some(l) if l.indent > indent => err(l.no, Why::YamlFeature),
            _ => Ok(()),
        }
    }

    fn mapping(&mut self, indent: usize, depth: usize) -> Result<Value, ParseError> {
        let mut pairs = Vec::new();
        loop {
            self.skip_blank();
            let Some(line) = self.lines.get(self.at) else {
                break;
            };
            if line.indent != indent {
                if line.indent > indent {
                    return err(line.no, Why::Syntax);
                }
                break;
            }
            let no = line.no;
            let Some(colon) = key_end(&line.text) else {
                return err(no, Why::Syntax);
            };
            let key_text = line.text[..colon].to_owned();
            let rest = strip_comment(line.text[colon + 1..].trim_start()).to_owned();
            let key = match self.inline(&key_text, no, depth + 1)? {
                Value::Str(s) | Value::Num(s) => s,
                Value::Bool(b) => b.to_string(),
                Value::Null => "null".into(),
                _ => return err(no, Why::YamlFeature),
            };
            self.at += 1;
            self.budget.take(no)?;
            let value = if rest.is_empty() {
                self.skip_blank();
                match self.lines.get(self.at) {
                    Some(next) if next.indent > indent => {
                        let i = next.indent;
                        self.block(i, depth + 1)?
                    }
                    // "key:" followed by "- item" at the same indentation
                    Some(next)
                        if next.indent == indent
                            && (next.text == "-" || next.text.starts_with("- ")) =>
                    {
                        self.sequence(indent, depth + 1)?
                    }
                    _ => Value::Null,
                }
            } else if rest.starts_with(['|', '>']) {
                self.block_scalar(&rest, indent, no)?
            } else {
                let v = self.inline(&rest, no, depth + 1)?;
                self.no_continuation(indent)?;
                v
            };
            pairs.push((cut(key), value));
        }
        Ok(Value::Map(pairs))
    }

    /// `| >` scalars: the lines more indented than the parent (`indent`) up to the next that is
    /// not. Chomping (`-`, `+`) and an indentation digit are read; folding joins lines with a
    /// space and keeps blank lines as line breaks.
    fn block_scalar(&mut self, head: &str, indent: usize, no: usize) -> Result<Value, ParseError> {
        let folded = head.starts_with('>');
        let mut keep = false;
        let mut strip = false;
        for c in head[1..].chars() {
            match c {
                '-' => strip = true,
                '+' => keep = true,
                '0'..='9' => {}
                _ => return err(no, Why::Syntax),
            }
        }
        let mut body: Vec<&str> = Vec::new();
        let mut block_indent = None;
        let mut total = 0usize;
        while let Some(l) = self.lines.get(self.at) {
            let blank = l.raw.trim().is_empty();
            if !blank {
                if l.indent <= indent {
                    break;
                }
                block_indent.get_or_insert(l.indent);
                if l.indent < block_indent.unwrap_or(0) {
                    break;
                }
            }
            total += l.raw.len();
            if total > 4 * super::tree::MAX_SCALAR * 64 {
                return err(l.no, Why::TooMany);
            }
            body.push(if blank {
                ""
            } else {
                &l.raw[block_indent.unwrap_or(0)..]
            });
            self.at += 1;
        }
        // lines are borrowed from self.lines; build the text before touching self again
        let mut text = String::new();
        let mut trailing = 0;
        for l in &body {
            if l.is_empty() {
                trailing += 1;
            } else {
                trailing = 0;
            }
        }
        let content = &body[..body.len() - trailing];
        for (i, l) in content.iter().enumerate() {
            if i > 0 {
                let prev = content[i - 1];
                if !folded || l.is_empty() || l.starts_with(' ') || prev.starts_with(' ') {
                    text.push('\n');
                } else if !prev.is_empty() {
                    text.push(' ');
                }
            }
            text.push_str(l);
        }
        if !strip && !content.is_empty() {
            text.push('\n');
            if keep {
                for _ in 0..trailing {
                    text.push('\n');
                }
            }
        }
        Ok(Value::Str(cut(text)))
    }

    /// A scalar or flow collection on one line.
    fn inline(&mut self, s: &str, no: usize, depth: usize) -> Result<Value, ParseError> {
        let s = s.trim();
        let (v, rest) = self.flow_value(s, no, depth, false)?;
        if !rest.trim().is_empty() {
            return err(no, Why::Syntax);
        }
        Ok(v)
    }

    /// One value from the start of `s`; the rest of `s` after it. `in_flow`: `, ] }` end a
    /// plain scalar.
    fn flow_value<'a>(
        &mut self,
        s: &'a str,
        no: usize,
        depth: usize,
        in_flow: bool,
    ) -> Result<(Value, &'a str), ParseError> {
        if depth >= MAX_DEPTH {
            return err(no, Why::TooDeep);
        }
        let s = s.trim_start();
        match s.chars().next() {
            None => Ok((Value::Null, s)),
            Some('&' | '*' | '!') => err(no, Why::YamlReference),
            Some('[') => {
                let mut rest = s[1..].trim_start();
                let mut items = Vec::new();
                loop {
                    if let Some(r) = rest.strip_prefix(']') {
                        return Ok((Value::List(items), r));
                    }
                    self.budget.take(no)?;
                    let (v, r) = self.flow_value(rest, no, depth + 1, true)?;
                    items.push(v);
                    rest = r.trim_start();
                    if let Some(r) = rest.strip_prefix(',') {
                        rest = r.trim_start();
                    } else if !rest.starts_with(']') {
                        return err(no, Why::Syntax);
                    }
                }
            }
            Some('{') => {
                let mut rest = s[1..].trim_start();
                let mut pairs = Vec::new();
                loop {
                    if let Some(r) = rest.strip_prefix('}') {
                        return Ok((Value::Map(pairs), r));
                    }
                    self.budget.take(no)?;
                    let (k, r) = self.flow_value(rest, no, depth + 1, true)?;
                    let key = match k {
                        Value::Str(s) | Value::Num(s) => s,
                        Value::Bool(b) => b.to_string(),
                        Value::Null => "null".into(),
                        _ => return err(no, Why::YamlFeature),
                    };
                    rest = r.trim_start();
                    let value = if let Some(r) = rest.strip_prefix(':') {
                        let (v, r) = self.flow_value(r, no, depth + 1, true)?;
                        rest = r.trim_start();
                        v
                    } else {
                        Value::Null
                    };
                    pairs.push((cut(key), value));
                    if let Some(r) = rest.strip_prefix(',') {
                        rest = r.trim_start();
                    } else if !rest.starts_with('}') {
                        return err(no, Why::Syntax);
                    }
                }
            }
            Some(q @ ('"' | '\'')) => {
                let (text, rest) = quoted(s, q).ok_or(ParseError {
                    line: no,
                    why: Why::YamlFeature,
                })?;
                Ok((Value::Str(cut(text)), rest))
            }
            Some('|' | '>' | '@' | '`' | '%') => err(no, Why::YamlFeature),
            Some(_) => {
                let end = if in_flow {
                    // inside [ ] and { } a plain scalar ends at , ] } or `: `
                    let b = s.as_bytes();
                    let mut i = 0;
                    while i < b.len()
                        && !matches!(b[i], b',' | b']' | b'}')
                        && !(b[i] == b':'
                            && b.get(i + 1)
                                .is_none_or(|c| matches!(c, b' ' | b',' | b']' | b'}')))
                    {
                        i += 1;
                    }
                    i
                } else {
                    s.len()
                };
                Ok((scalar(s[..end].trim_end()), &s[end..]))
            }
        }
    }
}

/// A quoted scalar from the start of `s` (which starts with `q`) and what follows it.
fn quoted(s: &str, q: char) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut it = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = it.next() {
        if c == q {
            if q == '\'' && it.peek().is_some_and(|(_, n)| *n == '\'') {
                out.push('\'');
                it.next();
                continue;
            }
            return Some((out, &s[i + 1..]));
        }
        if q == '"' && c == '\\' {
            let (_, e) = it.next()?;
            match e {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '0' => out.push('\0'),
                '"' | '\\' | '/' | ' ' => out.push(e),
                'x' | 'u' | 'U' => {
                    let n = match e {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut code = 0u32;
                    for _ in 0..n {
                        code = code * 16 + it.next()?.1.to_digit(16)?;
                    }
                    out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                _ => return None,
            }
        } else {
            out.push(c);
        }
        if out.len() > 8 * super::tree::MAX_SCALAR {
            return None;
        }
    }
    None
}

/// A plain scalar and what it means.
fn scalar(s: &str) -> Value {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => Value::Null,
        "true" | "True" | "TRUE" => Value::Bool(true),
        "false" | "False" | "FALSE" => Value::Bool(false),
        _ if is_number(s) => Value::Num(s.to_owned()),
        _ => Value::Str(cut(s.to_owned())),
    }
}

fn is_number(s: &str) -> bool {
    let t = s.strip_prefix(['-', '+']).unwrap_or(s);
    if t.is_empty() || t.len() > 40 {
        return false;
    }
    if let Some(h) = t.strip_prefix("0x") {
        return !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let (mut digits, mut dot, mut exp) = (false, false, false);
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'0'..=b'9' => digits = true,
            b'.' if !dot && !exp => dot = true,
            b'e' | b'E' if digits && !exp => {
                exp = true;
                if matches!(b.get(i + 1), Some(b'+' | b'-')) {
                    i += 1;
                }
                if i + 1 >= b.len() {
                    return false;
                }
            }
            _ => return false,
        }
        i += 1;
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn val(s: &str) -> Value {
        parse(s).unwrap().0
    }
    fn s(x: &str) -> Value {
        Value::Str(x.into())
    }
    fn n(x: &str) -> Value {
        Value::Num(x.into())
    }

    #[test]
    fn a_config_file_reads_as_a_tree() {
        let v = val("# top\nname: patina   # comment\nversion: 3\nports: [22, 8080]\nopts: {a: 1, b: \"x, y\"}\nhosts:\n  - name: a\n    up: true\n  - name: 'it''s'\n    up: no\nempty:\nlist:\n- 1\n- two\nurl: http://h:80/x#frag\n");
        let Value::Map(m) = v else { panic!() };
        let get = |k: &str| m.iter().find(|(n, _)| n == k).unwrap().1.clone();
        assert_eq!(get("name"), s("patina"));
        assert_eq!(get("version"), n("3"));
        assert_eq!(get("ports"), Value::List(vec![n("22"), n("8080")]));
        assert_eq!(
            get("opts"),
            Value::Map(vec![("a".into(), n("1")), ("b".into(), s("x, y"))])
        );
        assert_eq!(
            get("hosts"),
            Value::List(vec![
                Value::Map(vec![
                    ("name".into(), s("a")),
                    ("up".into(), Value::Bool(true))
                ]),
                Value::Map(vec![("name".into(), s("it's")), ("up".into(), s("no"))]),
            ])
        );
        assert_eq!(get("empty"), Value::Null);
        assert_eq!(get("list"), Value::List(vec![n("1"), s("two")]));
        assert_eq!(get("url"), s("http://h:80/x#frag"));
    }

    #[test]
    fn block_scalars_keep_or_fold_their_lines() {
        let v = val("a: |\n  one\n  two\nb: >-\n  fold\n  me\n\n  para\nc: x\n");
        let Value::Map(m) = v else { panic!() };
        assert_eq!(m[0].1, s("one\ntwo\n"));
        assert_eq!(m[1].1, s("fold me\npara"));
        assert_eq!(m[2].1, s("x"));
    }

    #[test]
    fn nested_sequences_and_a_second_document() {
        let (v, more) = parse("---\n- - 1\n  - 2\n- x\n---\nignored: 1\n").unwrap();
        assert!(more);
        assert_eq!(
            v,
            Value::List(vec![Value::List(vec![n("1"), n("2")]), s("x")])
        );
    }

    #[test]
    fn anchors_aliases_tags_and_merge_keys_are_refused_not_expanded() {
        for bad in [
            "a: &x [1,2]\nb: *x\n",
            "a: &x 1\n",
            "a: !!str 1\n",
            "- *x\n",
            "a: [*x, 2]\n",
            "<<: *base\n",
        ] {
            assert_eq!(parse(bad).unwrap_err().why, Why::YamlReference, "{bad:?}");
        }
    }

    #[test]
    fn a_billion_laughs_file_is_refused_at_once() {
        let mut y = String::from("a: &a [x, x, x, x, x, x, x, x, x]\n");
        for (i, p) in ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'].iter().enumerate() {
            let next = (b'b' + i as u8) as char;
            y += &format!(
                "{next}: &{next} [*{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}, *{p}]\n"
            );
        }
        assert_eq!(parse(&y).unwrap_err().why, Why::YamlReference);
    }

    #[test]
    fn what_is_outside_the_subset_is_refused() {
        for bad in [
            "? a\n: b\n",
            "a: b\n  c\n",
            "\ta: 1\n",
            "%YAML 1.2\n---\na: 1\n",
            "a: [1, 2\n",
            "a: \"x\n",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn deep_nesting_and_wide_files_are_bounded() {
        let mut y = String::new();
        for i in 0..200 {
            y += &format!("{}k:\n", " ".repeat(i));
        }
        assert_eq!(parse(&y).unwrap_err().why, Why::TooDeep);
        let flow = format!("a: {}{}", "[".repeat(5000), "]".repeat(5000));
        assert_eq!(parse(&flow).unwrap_err().why, Why::TooDeep);
        let wide: String = (0..super::super::tree::MAX_NODES + 1)
            .map(|i| format!("- {i}\n"))
            .collect();
        assert_eq!(parse(&wide).unwrap_err().why, Why::TooMany);
    }

    #[test]
    fn numbers_and_words_are_told_apart() {
        for (t, v) in [
            ("1", n("1")),
            ("-1.5e3", n("-1.5e3")),
            ("0x1F", n("0x1F")),
            ("1.2.3", s("1.2.3")),
            ("1e", s("1e")),
            ("e", s("e")),
            ("-", s("-")),
            ("yes", s("yes")),
        ] {
            assert_eq!(
                val(&format!("k: {t}")),
                Value::Map(vec![("k".into(), v)]),
                "{t}"
            );
        }
    }
}
