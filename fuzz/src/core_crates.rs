// SPDX-License-Identifier: GPL-3.0-or-later
//! The pure crates of 3.0 (`crates/`): their parsers of untrusted text.

use patina_when::{Context, Value, When};

/// `when` expressions (two, separated by a NUL byte): never panics, what parses keeps its source
/// and serialises back to an equal expression, evaluation is deterministic, and
/// `may_overlap == false` is never wrong: no context makes both expressions true.
pub fn when_expr(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let (a_src, b_src) = text.split_once('\0').unwrap_or((text, ""));
    let (Ok(a), Ok(b)) = (When::parse(a_src), When::parse(b_src)) else {
        for src in [a_src, b_src] {
            let _ = When::parse(src);
        }
        return;
    };
    for w in [&a, &b] {
        let json = serde_json::to_string(w).unwrap();
        assert_eq!(&serde_json::from_str::<When>(&json).unwrap(), w);
        assert_eq!(&When::parse(w.source()).unwrap(), w);
    }
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
        .filter(|w| !w.is_empty())
        .take(24)
        .collect();
    let overlap = a.may_overlap(&b);
    assert_eq!(overlap, a.may_overlap(&b));
    assert_eq!(overlap, b.may_overlap(&a), "overlap must be symmetric");
    for n in 0..16usize {
        let mut ctx = Context::default();
        for (i, key) in words.iter().enumerate() {
            let v = match (n * (i + 3) + i) % 5 {
                0 => Value::Bool(true),
                1 => Value::Bool(false),
                2 => Value::Text(String::new()),
                3 => Value::Text("terminal".into()),
                _ => Value::Text("a".into()),
            };
            ctx.set(key, v);
        }
        let (x, y) = (a.eval(&ctx), b.eval(&ctx));
        assert_eq!(x, a.eval(&ctx));
        assert!(overlap || !(x && y), "{a_src:?} and {b_src:?} overlap");
    }
}
