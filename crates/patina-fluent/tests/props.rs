// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the catalogue (a small deterministic generator, no extra crate): whatever text a
//! plugin hands in, nothing panics, a refused file changes nothing, an answer is never empty and
//! never larger than the limit, modules never see each other's texts, the chain falls back.

use patina_fluent::*;
use patina_ids::ModuleId;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

fn m(s: &str) -> ModuleId {
    ModuleId(s.to_owned())
}

const PIECES: [&str; 36] = [
    "a = A\n",
    "b = { a } and { b }\n",
    "c = { $n ->\n  [one] one\n *[other] { $n } others\n}\n",
    "d = { NUMBER($n, minimumFractionDigits: 2) }\n",
    "e = { DATETIME($n) }\n",
    "-t = Term\nf = { -t }\n",
    "g = { $x } { $y }\n",
    "h = { \"quoted\" } { 1 } { -1.5 }\n",
    "i = x\n    .tip = tooltip\n",
    "j =\n    multi\n    line\n",
    "k = { k }\n",
    "l = { -l }\n-l = { l }\n",
    "m = { NOSUCH(1) }\n",
    "n = { $n ->\n  *[x] { $n ->\n     *[y] z\n  }\n}\n",
    "# comment\n",
    "## group\n",
    "bad line\n",
    "= no id\n",
    "o = {\n",
    "p = { \"unterminated }\n",
    "q = \u{202e}rtl\u{202c} ä € 💥\n",
    "r = { $x ->\n  [a] 1\n}\n",
    "s = { a.b }\n",
    "t = { -t.attr }\n",
    "u = {{{{{{{{ a }}}}}}}}\n",
    "v = \\u00e4 \\\\ \\\"\n",
    "w = { NUMBER(\"x\") }\n",
    "x = { $n -> \n [1] a\n [1] b\n *[other] c\n}\n",
    "y = { a ->\n *[a] b\n}\n",
    "z = { \"\" }\n",
    "aa = {\"{\"} {\"}\"}\n",
    "ab = { $n ->\n [0] zero\n *[other] other\n}\n",
    "ac = {\u{0}}\n",
    "ad = { 1e999 }\n",
    "ae = { NUMBER($n, style: \"percent\") }\n",
    "af = { $n ->\n *[other] { $n } { $n }\n}\n",
];

fn args(r: &mut Rng) -> Args {
    let mut a = Args::new();
    for name in ["n", "x", "y"] {
        match r.below(4) {
            0 => {}
            1 => a = a.text(name, *r.pick(&["", "text", "1", "é💥", "{ a }", "\u{0}"])),
            2 => {
                a = a.number(
                    name,
                    *r.pick(&[
                        0.0,
                        1.0,
                        -1.0,
                        2.5,
                        f64::NAN,
                        f64::INFINITY,
                        f64::MAX,
                        1e-320,
                    ]),
                )
            }
            _ => a = a.text(name, "x".repeat(r.below(200_000))),
        }
    }
    a
}

#[test]
fn nothing_a_plugin_writes_breaks_the_catalogue() {
    let mut r = Rng(1);
    let module = m("plug");
    let mut accepted = 0;
    for n in 0..1500 {
        let mut cat = Catalog::new(Locale::new("en"));
        cat.add(&module, &Locale::new("en"), "ok = fine\n").unwrap();
        let ftl: String = (0..1 + r.below(8)).map(|_| *r.pick(&PIECES)).collect();
        let before: Vec<String> = ["ok", "a", "b"]
            .iter()
            .map(|id| cat.tr(&Locale::new("de"), &module, id, &Args::new()))
            .collect();
        let res = cat.add(&module, &Locale::new("de"), &ftl);
        if res.is_err() {
            // a refused file changes nothing
            let after: Vec<String> = ["ok", "a", "b"]
                .iter()
                .map(|id| cat.tr(&Locale::new("de"), &module, id, &Args::new()))
                .collect();
            assert_eq!(before, after, "#{n}\n{ftl}");
            continue;
        }
        accepted += 1;
        for id in [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "i.tip", "j", "k", "l", "m", "n", "q",
            "u", "ok", "nope", "a.b", "", ".", "..", "i.", ".tip", "é",
        ] {
            let out = cat.tr(&Locale::new("de-AT"), &module, id, &args(&mut r));
            assert!(
                out.len() <= MAX_OUTPUT.max(id.len()),
                "#{n} {id}: {}",
                out.len()
            );
            assert!(!out.is_empty() || id.is_empty(), "#{n} {id:?} empty\n{ftl}");
            // the fallback language answers where `de` has nothing, the id is the last resort
            if !cat.has(&module, id) {
                assert_eq!(out, id, "#{n} {id}");
            }
        }
        // `missing` agrees with `has`
        for id in cat.missing(&module, &Locale::new("de")) {
            assert!(cat.has(&module, &id));
        }
    }
    assert!(
        accepted > 200,
        "the generator reaches accepted files: {accepted}"
    );
}

#[test]
fn expansion_bombs_and_nesting_stay_bounded() {
    let module = m("plug");
    let mut cat = Catalog::new(Locale::new("en"));
    // each message doubles the one before: 2^40 if it were followed
    let mut ftl = String::from("m0 = x\n");
    for i in 1..40 {
        ftl += &format!("m{i} = {{ m{} }}{{ m{} }}\n", i - 1, i - 1);
    }
    cat.add(&module, &Locale::new("en"), &ftl).unwrap();
    let out = cat.tr(&Locale::new("en"), &module, "m39", &Args::new());
    assert!(out.len() <= MAX_OUTPUT);
    // the limits of a file: bytes, entries, openers
    assert!(cat
        .add(
            &module,
            &Locale::new("fr"),
            &"a = b\n".repeat(MAX_ENTRIES + 1)
        )
        .is_err());
    assert!(cat
        .add(
            &module,
            &Locale::new("fr"),
            &format!("a = {}\n", "x".repeat(MAX_FTL_BYTES))
        )
        .is_err());
    let deep = format!(
        "a = {}x{}\n",
        "{".repeat(MAX_OPENERS + 1),
        "}".repeat(MAX_OPENERS + 1)
    );
    assert!(cat.add(&module, &Locale::new("fr"), &deep).is_err());
    let ok = format!("a = {}x{}\n", "{\"".repeat(1), "\"}".repeat(1));
    assert!(cat.add(&module, &Locale::new("fr"), &ok).is_ok());
    // the largest allowed nesting formats without a crash
    let mut nested = String::from("a = ");
    for _ in 0..MAX_OPENERS / 2 {
        nested += "{ $n ->\n *[other] ";
    }
    nested += "end";
    for _ in 0..MAX_OPENERS / 2 {
        nested += "\n}";
    }
    nested += "\n";
    if cat.add(&module, &Locale::new("it"), &nested).is_ok() {
        let _ = cat.tr(
            &Locale::new("it"),
            &module,
            "a",
            &Args::new().number("n", 1.0),
        );
    }
    // a huge argument is cut
    let big = Args::new().text("x", "ä".repeat(MAX_OUTPUT));
    cat.add(&module, &Locale::new("es"), "g = { $x }{ $x }\n")
        .unwrap();
    let out = cat.tr(&Locale::new("es"), &module, "g", &big);
    assert!(out.len() <= MAX_OUTPUT && !out.is_empty());
}

#[test]
fn modules_are_separate_and_removal_is_complete() {
    let mut r = Rng(2);
    let mut cat = Catalog::new(Locale::new("en"));
    let (a, b) = (m("alpha"), m("beta"));
    cat.add(&a, &Locale::new("en"), "x = in alpha\nonly-a = a\n")
        .unwrap();
    cat.add(&b, &Locale::new("en"), "x = in beta\n").unwrap();
    cat.add(&a, &Locale::new("de"), "x = in alpha de\n")
        .unwrap();
    for _ in 0..200 {
        let long = "x".repeat(50);
        let loc = Locale::new(*r.pick(&[
            "en",
            "de",
            "de-AT",
            "fr",
            "de-",
            "",
            long.as_str(),
            "DE",
            "en-US",
        ]));
        assert_eq!(cat.tr(&loc, &b, "only-a", &Args::new()), "only-a");
        let xb = cat.tr(&loc, &b, "x", &Args::new());
        assert_eq!(xb, "in beta");
        let xa = cat.tr(&loc, &a, "x", &Args::new());
        assert!(xa.starts_with("in alpha"), "{xa}");
    }
    assert_eq!(
        cat.tr(&Locale::new("de"), &a, "x", &Args::new()),
        "in alpha de"
    );
    assert_eq!(cat.tr(&Locale::new("de"), &a, "only-a", &Args::new()), "a");
    assert_eq!(
        cat.missing(&a, &Locale::new("de")),
        vec!["only-a".to_owned()]
    );
    cat.remove_module(&a);
    assert!(!cat.has(&a, "x") && !cat.has(&a, "only-a"));
    assert_eq!(cat.tr(&Locale::new("de"), &a, "x", &Args::new()), "x");
    assert_eq!(cat.tr(&Locale::new("de"), &b, "x", &Args::new()), "in beta");
}

#[test]
fn random_bytes_as_ftl_and_as_tags_never_panic() {
    let mut r = Rng(3);
    let mut cat = Catalog::new(Locale::new("en"));
    for _ in 0..4000 {
        let bytes: Vec<u8> = (0..r.below(120))
            .map(|_| *r.pick(b"a={}$-.\n #*[]\"\\\t ()\xc3\xa4"))
            .collect();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let tag: String = (0..r.below(12))
            .map(|_| *r.pick(&['e', 'n', '-', 'U', 'S', '_', '1', 'ä', ' ']))
            .collect();
        let _ = cat.add(&m("x"), &Locale(tag.clone()), &text);
        let _ = cat.tr(&Locale(tag), &m("x"), "a", &Args::new());
    }
}
