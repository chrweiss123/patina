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
            // Some keys stay unset: an unset key is `false` or empty text by the comparison.
            if (n + i) % 4 == 3 {
                continue;
            }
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

/// Fluent text (first byte: bit 0 picks the arguments, then the `.ftl` file): never panics, a
/// refused file comes with 1 to 16 errors and changes nothing, an accepted one stays within
/// the limits, every message it names is found, formats to a bounded text that is never
/// empty, and leaves with its module.
pub fn fluent_text(data: &[u8]) {
    use patina_fluent::{Args, Catalog, Locale, MAX_FTL_BYTES, MAX_OUTPUT};
    use patina_ids::ModuleId;
    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let Ok(ftl) = std::str::from_utf8(rest) else {
        return;
    };
    // The catalogue catches panics of the Fluent crates and refuses or ignores the message;
    // libFuzzer's hook would abort on them first, so these (and only these) are silenced.
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let from_fluent = info
                .location()
                .is_some_and(|l| l.file().contains("fluent-"));
            if !from_fluent {
                previous(info);
            }
        }));
    });
    let (en, de, fr) = (Locale::new("en"), Locale::new("de"), Locale::new("fr"));
    let module = ModuleId("fuzz".into());
    let mut catalog = Catalog::new(en.clone());
    match catalog.add(&module, &en, ftl) {
        Err(errors) => {
            assert!(!errors.is_empty() && errors.len() <= 16);
            assert!(!catalog.has(&module, "a"));
        }
        Ok(()) => {
            assert!(ftl.len() <= MAX_FTL_BYTES);
            let args = if flags & 1 == 0 {
                Args::new()
            } else {
                Args::new()
                    .text("name", "x")
                    .number("n", 2.0)
                    .number("count", f64::NAN)
            };
            let ids = catalog.missing(&module, &fr);
            for id in &ids {
                assert!(catalog.has(&module, id), "{id}");
                for locale in [&en, &de, &fr] {
                    let text = catalog.tr(locale, &module, id, &args);
                    assert!(!text.is_empty() && text.len() <= MAX_OUTPUT);
                }
            }
            // The same file as the German one: nothing is missing, and it replaces the file.
            catalog.add(&module, &de, ftl).unwrap();
            assert!(catalog.missing(&module, &de).is_empty());
        }
    }
    catalog.remove_module(&module);
    assert_eq!(catalog.tr(&en, &module, "id", &Args::new()), "id");
}
