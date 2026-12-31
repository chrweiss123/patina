// SPDX-License-Identifier: GPL-3.0-or-later
//! Command arguments against a model (a small deterministic generator, no extra crate): every
//! bound holds when a value is added and when a list is read from JSON, and `check` says yes
//! exactly when the textbook rules do.

use patina_commands::*;
use patina_ids::{HostKey, MsgRef};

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

const NAMES: [&str; 8] = ["a", "b", "host", "n", "mode", "A", "x y", ""];

fn value(r: &mut Rng) -> ArgValue {
    match r.below(4) {
        0 => ArgValue::Text("t".repeat([0, 3, 10, 70_000][r.below(4)])),
        1 => ArgValue::Number(
            [0.0, 1.0, 2.5, -1.0, 1e300, f64::NAN, f64::INFINITY, -0.0][r.below(8)],
        ),
        2 => ArgValue::Bool(r.flag()),
        _ => ArgValue::Host(HostKey(
            ["ssh.web", "Bad Key", "", "a..b"][r.below(4)].to_owned(),
        )),
    }
}

fn specs(r: &mut Rng) -> Vec<ArgSpec> {
    let mut v = vec![
        ArgSpec::new("a", MsgRef::new("t"), ArgKind::Text { max_len: 10 }),
        ArgSpec::new(
            "n",
            MsgRef::new("t"),
            ArgKind::Number {
                min: -1.0,
                max: 2.5,
                integer: r.flag(),
            },
        )
        .optional(),
        ArgSpec::new("host", MsgRef::new("t"), ArgKind::Host).optional(),
        ArgSpec::new(
            "mode",
            MsgRef::new("t"),
            ArgKind::Choice(vec!["t".into(), "tt".into()]),
        )
        .optional(),
        ArgSpec::new("b", MsgRef::new("t"), ArgKind::Bool).optional(),
    ];
    v.retain(|_| r.below(5) != 0);
    v
}

/// The rules written the long way.
fn model_ok(args: &Args, specs: &[ArgSpec]) -> bool {
    for (name, v) in args.iter() {
        let Some(s) = specs.iter().find(|s| s.name == name) else {
            return false;
        };
        let ok = match (&s.kind, v) {
            (ArgKind::Text { max_len }, ArgValue::Text(t)) => {
                t.len() <= (*max_len).min(MAX_TEXT_LEN)
            }
            (ArgKind::Number { min, max, integer }, ArgValue::Number(n)) => {
                n.is_finite() && n >= min && n <= max && (!integer || n.fract() == 0.0)
            }
            (ArgKind::Bool, ArgValue::Bool(_)) => true,
            (ArgKind::Host, ArgValue::Host(_)) => true,
            (ArgKind::Choice(c), ArgValue::Text(t)) => c.contains(t),
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    specs
        .iter()
        .all(|s| !s.required || args.get(&s.name).is_some())
}

#[test]
fn push_holds_its_bounds_and_check_equals_the_model() {
    let mut r = Rng(1);
    let (mut yes, mut no) = (0, 0);
    for n in 0..6000 {
        let mut args = Args::new();
        let mut total_text = 0usize;
        for _ in 0..r.below(20) {
            let name = NAMES[r.below(NAMES.len())];
            let v = value(&mut r);
            let before = args.clone();
            match args.push(name, v.clone()) {
                Ok(()) => {
                    assert!(args.len() <= MAX_ARGS, "#{n}");
                    assert!(!name.is_empty() && name.len() <= MAX_NAME_LEN, "#{n}");
                    assert!(
                        name.bytes().all(|b| b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || b == b'_'
                            || b == b'-'),
                        "#{n}: {name:?}"
                    );
                    if let ArgValue::Number(x) = v {
                        assert!(x.is_finite());
                    }
                    if let ArgValue::Text(t) = &v {
                        assert!(t.len() <= MAX_TEXT_LEN);
                        total_text += t.len();
                        assert!(total_text <= MAX_TOTAL_TEXT);
                    }
                    if let ArgValue::Host(h) = &v {
                        assert!(patina_ids::valid_id(h.as_str()));
                    }
                    assert_eq!(args.get(name), Some(&v), "#{n}");
                }
                Err(_) => assert_eq!(args, before, "#{n}: a refused value changes nothing"),
            }
        }
        // JSON: what is written reads back; the same bounds apply on the way in
        let json = serde_json::to_string(&args).unwrap();
        assert_eq!(
            serde_json::from_str::<Args>(&json).as_ref().ok(),
            Some(&args),
            "#{n}"
        );
        let sp = specs(&mut r);
        assert_eq!(
            args.check(&sp).is_ok(),
            model_ok(&args, &sp),
            "#{n} {args:?} {sp:?}"
        );
        if args.check(&sp).is_ok() {
            yes += 1;
        } else {
            no += 1;
        }
    }
    assert!(yes > 100 && no > 100, "{yes} {no}");
}

#[test]
fn hostile_json_argument_lists_are_refused() {
    let many = (0..MAX_ARGS + 1)
        .map(|i| format!(r#"["a{i}",{{"type":"bool","value":true}}]"#))
        .collect::<Vec<_>>()
        .join(",");
    for bad in [
        format!("[{many}]"),
        r#"[["a",{"type":"bool","value":true}],["a",{"type":"bool","value":false}]]"#.to_owned(),
        r#"[["A b",{"type":"bool","value":true}]]"#.to_owned(),
        r#"[["a",{"type":"host","value":"Bad Key"}]]"#.to_owned(),
        r#"[["a",{"type":"nope","value":1}]]"#.to_owned(),
        r#"[["a",{"type":"number","value":1e999}]]"#.to_owned(),
        format!(
            r#"[["a",{{"type":"text","value":"{}"}}]]"#,
            "x".repeat(MAX_TEXT_LEN + 1)
        ),
        format!(
            r#"[{}]"#,
            (0..8)
                .map(|i| format!(
                    r#"["t{i}",{{"type":"text","value":"{}"}}]"#,
                    "x".repeat(MAX_TEXT_LEN)
                ))
                .collect::<Vec<_>>()
                .join(",")
        ),
    ] {
        assert!(
            serde_json::from_str::<Args>(&bad).is_err(),
            "{}",
            &bad[..bad.len().min(100)]
        );
    }
}
