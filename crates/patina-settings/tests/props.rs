// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of the settings (a small deterministic generator, no extra crate): every valid value
//! survives set, write and read; the written file reads back to the same store and the same text;
//! reset gives the default; hostile files never panic and never lose what is valid.

use patina_ids::{ModuleId, ViewId};
use patina_settings::*;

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
    fn flag(&mut self) -> bool {
        self.below(2) == 0
    }
}

const GLYPHS: [&str; 22] = [
    "a", "Z", "0", " ", "\"", "\\", "#", "=", "[", "]", ",", "'", "ä", "€", "💥", "\u{feff}",
    "\u{2028}", "\u{200b}", "\t", "\u{7f}", "\n", "\r",
];

fn random_text(r: &mut Rng, multiline: bool, strict: bool) -> String {
    let mut s = String::new();
    for _ in 0..r.below(12) {
        let g = GLYPHS[r.below(GLYPHS.len())];
        // the kinds refuse control characters (a tab is allowed in text, a line break in multiline)
        let ok = g.chars().all(|c| {
            !c.is_control() || (!strict && c == '\t') || (multiline && matches!(c, '\n' | '\r'))
        });
        if ok {
            s.push_str(g);
        }
    }
    s
}

fn kinds() -> Vec<Kind> {
    vec![
        Kind::Bool,
        Kind::Int {
            min: i64::MIN,
            max: i64::MAX,
            step: 1,
        },
        Kind::Int {
            min: -5,
            max: 5,
            step: 1,
        },
        Kind::Float {
            min: -1e300,
            max: 1e300,
            step: 0.5,
        },
        Kind::Float {
            min: 0.0,
            max: 1.0,
            step: 0.1,
        },
        Kind::Text {
            secret: false,
            multiline: false,
        },
        Kind::Text {
            secret: false,
            multiline: true,
        },
        Kind::Choice(vec![
            Choice::new("a", "m-a"),
            Choice::new("b c", "m-b"),
            Choice::new("ü\"q", "m-c"),
        ]),
        Kind::List(Box::new(Kind::Int {
            min: 0,
            max: 100,
            step: 1,
        })),
        Kind::List(Box::new(Kind::List(Box::new(Kind::Text {
            secret: false,
            multiline: false,
        })))),
        Kind::Color,
        Kind::Chord,
        Kind::Path,
        Kind::Custom(ViewId("x.view".into())),
    ]
}

fn plain(r: &mut Rng, depth: usize) -> Value {
    match r.below(if depth >= 3 { 4 } else { 5 }) {
        0 => Value::Bool(r.flag()),
        1 => Value::Int(r.next() as i64),
        2 => Value::Float(finite(r)),
        3 => Value::Text(random_text(r, true, false)),
        _ => Value::List((0..r.below(4)).map(|_| plain(r, depth + 1)).collect()),
    }
}

fn finite(r: &mut Rng) -> f64 {
    loop {
        let f = f64::from_bits(r.next());
        if f.is_finite() {
            return f;
        }
    }
}

/// A value that the kind accepts.
fn valid(kind: &Kind, r: &mut Rng) -> Value {
    match kind {
        Kind::Bool => Value::Bool(r.flag()),
        Kind::Int { min, max, .. } => match r.below(4) {
            0 => Value::Int(*min),
            1 => Value::Int(*max),
            _ => {
                let span = (*max as i128 - *min as i128 + 1) as u128;
                Value::Int((*min as i128 + (r.next() as u128 % span) as i128) as i64)
            }
        },
        Kind::Float { min, max, .. } => match r.below(5) {
            0 => Value::Float(*min),
            1 => Value::Float(*max),
            2 => Value::Float(finite(r).clamp(*min, *max)),
            _ => Value::Float(min + (max - min) * (r.below(1_000_000) as f64 / 1e6)),
        },
        Kind::Text { multiline, .. } => Value::Text(random_text(r, *multiline, false)),
        Kind::Choice(cs) => Value::Text(cs[r.below(cs.len())].value.clone()),
        Kind::List(inner) => Value::List((0..r.below(5)).map(|_| valid(inner, r)).collect()),
        Kind::Color => {
            Value::Text(["#aabbcc", "#AABBCC11", "accent", "bg_2"][r.below(4)].to_owned())
        }
        Kind::Chord => Value::Text(
            ["", "ctrl+shift+t", "Alt+left", "super+x", "ctrl+,"][r.below(5)].to_owned(),
        ),
        Kind::Path => Value::Text(random_text(r, false, true)),
        Kind::Button(_) => Value::Text(String::new()),
        Kind::Tree => Value::Text(random_text(r, true, false)),
        Kind::Custom(_) => plain(r, 0),
    }
}

fn schema(r: &mut Rng) -> Schema {
    let kinds = kinds();
    let mut a = Section::new("alpha", "alpha", "alpha-title", 1);
    let mut b = Section::new("beta", "beta", "beta-title", 2);
    for (i, k) in kinds.iter().enumerate() {
        let (sec, key) = if i % 2 == 0 {
            (&mut a, format!("alpha.k{i}"))
        } else {
            (&mut b, format!("beta.deep.k{i}"))
        };
        let d = valid(k, r);
        let d = k.validate(&d).expect("the generator makes valid values");
        *sec = sec
            .clone()
            .item(Item::new(&key, &format!("t{i}"), k.clone(), d));
    }
    Schema::builder().section(a).section(b).build().unwrap()
}

fn snapshot(schema: &Schema, s: &Store) -> Vec<(String, Value)> {
    schema
        .items()
        .map(|i| (i.key.clone(), s.get(&i.key).clone()))
        .collect()
}

#[test]
fn every_valid_value_survives_set_write_and_read() {
    let mut r = Rng(1);
    for n in 0..400 {
        let schema = schema(&mut r);
        let mut store = Store::new(&schema);
        let keys: Vec<(String, Kind)> = schema
            .items()
            .map(|i| (i.key.clone(), i.kind.clone()))
            .collect();
        for (key, kind) in &keys {
            if r.below(3) == 0 {
                continue;
            }
            let v = valid(kind, &mut r);
            let normal = kind
                .validate(&v)
                .unwrap_or_else(|e| panic!("#{n} {key}: {v:?}: {e}"));
            // validating again changes nothing
            assert_eq!(kind.validate(&normal), Ok(normal.clone()), "#{n} {key}");
            store.set(&schema, key, v).unwrap();
            assert_eq!(store.get(key), &normal, "#{n} {key}");
        }
        let before = snapshot(&schema, &store);
        let text = store.to_toml();
        let (again, issues) = Store::from_toml(&schema, &text);
        assert!(issues.is_empty(), "#{n}: {issues:?}\n{text}");
        assert_eq!(snapshot(&schema, &again), before, "#{n}\n{text}");
        // the file is a fixed point
        assert_eq!(again.to_toml(), text, "#{n}");
        // reset gives the default back, for each key, and the file shrinks to nothing at the end
        let mut s = store.clone();
        for (key, _) in &keys {
            s.reset(key);
            assert!(s.is_default(key));
            assert_eq!(s.get(key), &schema.item(key).unwrap().default);
        }
        assert_eq!(s.to_toml(), "");
        let changed = s.take_changes();
        assert!(changed.windows(2).all(|w| w[0] < w[1]));
    }
}

#[test]
fn values_the_kind_refuses_change_nothing() {
    let mut r = Rng(2);
    for _ in 0..300 {
        let schema = schema(&mut r);
        let mut store = Store::new(&schema);
        for item in schema.items().cloned().collect::<Vec<_>>() {
            let good = valid(&item.kind, &mut r);
            store.set(&schema, &item.key, good).unwrap();
            let snap = snapshot(&schema, &store);
            let bad = match &item.kind {
                Kind::Bool => Value::Int(1),
                Kind::Int { .. } | Kind::Float { .. } => Value::Text("x".into()),
                Kind::List(_) => Value::Bool(true),
                Kind::Custom(_) => Value::Float(f64::NAN),
                Kind::Choice(_) => Value::Text("not a choice \u{0}".into()),
                _ => Value::List(vec![]),
            };
            assert!(store.set(&schema, &item.key, bad).is_err());
            assert_eq!(snapshot(&schema, &store), snap);
        }
        let f = schema
            .items()
            .find(|i| matches!(i.kind, Kind::Float { max, .. } if max < 2.0))
            .unwrap()
            .key
            .clone();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.5, -0.1] {
            assert!(store.set(&schema, &f, Value::Float(bad)).is_err());
        }
        assert!(store.set(&schema, "nope.x", Value::Bool(true)).is_err());
    }
}

#[test]
fn hostile_files_never_panic_and_keep_what_is_valid() {
    let mut r = Rng(3);
    let pieces = [
        "[alpha]\n",
        "[beta.deep]\n",
        "[[x]]\n",
        "alpha.k0 = true\n",
        "k0 = \"x\"\n",
        "k1 = 5\n",
        "k1 = 99999999999999999999\n",
        "= 1\n",
        "a..b = 1\n",
        "\"q\" = 1\n",
        "k3 = nan\n",
        "k3 = 1e999\n",
        "k5 = \"\\ud800\"\n",
        "k5 = \"\\u00e4\"\n",
        "k5 = 'lit'\n",
        "k8 = [1, 2,\n 3]\n",
        "k8 = [[[[[[1]]]]]]\n",
        "# c\n",
        "\u{feff}",
        "\r\n",
        "x = ",
        "[",
        "]",
        "\"",
        "\\",
        "k5 = \"unterminated\n",
        "k13 = [1, \"a\", [true]]\n",
        "k2 = -5\n",
        "[alpha]\nk1 = 1\n[alpha]\n",
        "zz.unknown = [1]\n",
        "\0",
        "k12 = \"/tmp/\\u0001\"\n",
    ];
    for n in 0..4000 {
        let schema = schema(&mut r);
        let text: String = (0..r.below(12))
            .map(|_| pieces[r.below(pieces.len())])
            .collect();
        let (store, issues) = Store::from_toml(&schema, &text);
        assert!(issues.len() <= MAX_ISSUES + 1);
        // whatever came out is a valid store: each value passes its kind, the output re-reads
        for item in schema.items() {
            assert_eq!(
                item.kind.validate(store.get(&item.key)),
                Ok(store.get(&item.key).clone()),
                "#{n} {}\n{text:?}",
                item.key
            );
        }
        let out = store.to_toml();
        let (again, issues2) = Store::from_toml(&schema, &out);
        assert!(
            issues2
                .iter()
                .all(|i| matches!(i.kind, IssueKind::UnknownKey)),
            "#{n}: {issues2:?}\n{text:?}\n--\n{out}"
        );
        assert_eq!(snapshot(&schema, &again), snapshot(&schema, &store), "#{n}");
        assert_eq!(
            again.to_toml(),
            out,
            "#{n}: unknown keys are kept as they were"
        );
    }
    // raw random bytes as text
    let mut r = Rng(4);
    for _ in 0..3000 {
        let s = schema(&mut r);
        let bytes: Vec<u8> = (0..r.below(80)).map(|_| r.next() as u8).collect();
        let text = String::from_utf8_lossy(&bytes);
        let _ = Store::from_toml(&s, &text);
    }
}

#[test]
fn switching_modules_keeps_the_values_of_the_ones_that_are_off() {
    let mut r = Rng(5);
    for n in 0..200 {
        let full = schema(&mut r);
        let mut store = Store::new(&full);
        for item in full.items().cloned().collect::<Vec<_>>() {
            let v = valid(&item.kind, &mut r);
            store.set(&full, &item.key, v).unwrap();
        }
        let want = snapshot(&full, &store);
        // beta off: its values stay as unknown and are written back
        let mut smaller = full.clone();
        smaller.remove_owner(&ModuleId("beta".into()));
        let issues = store.sync(&smaller);
        assert!(issues.is_empty(), "#{n} {issues:?}");
        let text = store.to_toml();
        for (k, v) in &want {
            if k.starts_with("alpha.") {
                assert_eq!(store.get(k), v, "#{n}");
            }
        }
        // beta on again: everything is back
        let issues = store.sync(&full);
        assert!(issues.is_empty(), "#{n} {issues:?}");
        assert_eq!(snapshot(&full, &store), want, "#{n}");
        // and the file written meanwhile holds all of it
        let (from_file, issues) = Store::from_toml(&full, &text);
        assert!(
            issues
                .iter()
                .all(|i| matches!(i.kind, IssueKind::UnknownKey)),
            "{issues:?}"
        );
        assert_eq!(
            snapshot(&full, &from_file),
            want,
            "#{n}: written with beta off"
        );
    }
}

// ---- search ----

struct Words;
impl Titles for Words {
    fn text(&self, _owner: &patina_ids::ModuleId, id: &patina_ids::MsgRef) -> String {
        // the message id stands for its text: "title-Größe-ä" shows as "Größe ä"
        id.as_str().replace('-', " ")
    }
}

#[test]
fn search_finds_what_contains_every_word_and_ignores_case_and_accents() {
    let mut r = Rng(6);
    let words = [
        "Größe", "grosse", "Schrift", "schrift", "Café", "cafe", "Ärger", "arger", "font", "Size",
        "ZOOM", "x",
    ];
    let owner = ModuleId("m".into());
    for n in 0..300 {
        let mut sec = Section::new("s", "m", "Section-Größe", 1);
        for i in 0..1 + r.below(12) {
            let title = format!(
                "{}-{}",
                words[r.below(words.len())],
                words[r.below(words.len())]
            );
            sec = sec.item(Item::new(
                &format!("m.k{i}"),
                &title,
                Kind::Bool,
                Value::Bool(false),
            ));
        }
        let schema = Schema::builder().section(sec).build().unwrap();
        for _ in 0..10 {
            let q: Vec<&str> = (0..r.below(3))
                .map(|_| words[r.below(words.len())])
                .collect();
            let q = q.join(" ");
            let hits = search(&schema, &Words, &q);
            assert!(hits.len() <= MAX_HITS, "#{n}");
            assert!(
                hits.windows(2).all(|w| w[0].score >= w[1].score),
                "#{n}: sorted"
            );
            // case and accents do not matter
            let plain = q.to_uppercase().replace('ä', "a").replace('Ä', "A");
            assert_eq!(
                search(&schema, &Words, &plain),
                hits,
                "#{n}: {q:?} vs {plain:?}"
            );
            let folded: Vec<String> = fold(&q).split_whitespace().map(str::to_owned).collect();
            for item in schema.items() {
                let title = fold(&Words.text(&owner, &item.title));
                let fields = [title.clone(), fold(&item.key), fold("Section Größe")];
                let found = hits.iter().any(|h| h.key == item.key);
                // a hit has every word in some field
                if found {
                    assert!(
                        folded
                            .iter()
                            .all(|w| fields.iter().any(|f| f.contains(w.as_str()))),
                        "#{n}: {q:?} found {}",
                        item.key
                    );
                }
                // every item whose title holds all the words is found
                if !folded.is_empty() && folded.iter().all(|w| title.contains(w.as_str())) {
                    assert!(found, "#{n}: {q:?} misses {}", item.key);
                }
            }
        }
    }
    assert!(search(&Schema::default(), &Words, "x").is_empty());
    assert!(search(&Schema::default(), &Words, "   ").is_empty());
}

#[test]
fn fold_is_stable_and_never_panics() {
    let mut r = Rng(7);
    let pool = [
        "a", "Ä", "ß", "É", "İ", "ǅ", "\u{301}", "\u{0}", "💥", "ŉ", "Σ", "ς", " ", "Ⅷ", "ﬃ",
    ];
    for _ in 0..20000 {
        let s: String = (0..r.below(12))
            .map(|_| pool[r.below(pool.len())])
            .collect();
        let f = fold(&s);
        assert_eq!(fold(&f), f, "{s:?}");
        let _ = Store::search(&Schema::default(), &Words, &s);
    }
}
