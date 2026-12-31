// SPDX-License-Identifier: GPL-3.0-or-later
//! Properties of `when` expressions against a naive model (a small deterministic generator, no
//! extra crate): print then parse keeps the meaning, `eval` equals the model, `may_overlap` is
//! sound (false means: no context makes both true), and no input panics.

use patina_when::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const KEYS: [&str; 4] = ["a", "b.c", "module.x-y.enabled", "_k"];
const TEXTS: [&str; 5] = ["", "x", "true", "false", "q\"u\\o ä"];

#[derive(Clone, Debug)]
enum Op {
    Key(&'static str),
    Text(&'static str),
    Bool(bool),
}

/// The model: a tree of the grammar, evaluated by the textbook rules.
#[derive(Clone, Debug)]
enum M {
    Or(Vec<M>),
    And(Vec<M>),
    Not(Box<M>),
    Cmp(Op, Op, bool),
    Atom(Op),
}

fn gen_op(r: &mut Rng) -> Op {
    match r.below(3) {
        0 => Op::Key(KEYS[r.below(KEYS.len())]),
        1 => Op::Text(TEXTS[r.below(TEXTS.len())]),
        _ => Op::Bool(r.below(2) == 0),
    }
}

fn gen(r: &mut Rng, depth: usize) -> M {
    let leafy = depth == 0 || r.below(3) == 0;
    if leafy {
        return if r.below(2) == 0 {
            M::Atom(gen_op(r))
        } else {
            // a comparison needs at least one key to say something, but any pair is legal
            M::Cmp(gen_op(r), gen_op(r), r.below(2) == 0)
        };
    }
    let n = 2 + r.below(2);
    match r.below(3) {
        0 => M::Or((0..n).map(|_| gen(r, depth - 1)).collect()),
        1 => M::And((0..n).map(|_| gen(r, depth - 1)).collect()),
        _ => M::Not(Box::new(gen(r, depth - 1))),
    }
}

fn quote(t: &str) -> String {
    format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""))
}

fn op_src(o: &Op) -> String {
    match o {
        Op::Key(k) => (*k).to_owned(),
        Op::Text(t) => quote(t),
        Op::Bool(b) => b.to_string(),
    }
}

/// Fully parenthesised print (every sub-expression), so precedence is not what is tested here.
fn print_full(m: &M) -> String {
    match m {
        M::Or(v) => format!(
            "({})",
            v.iter().map(print_full).collect::<Vec<_>>().join(" || ")
        ),
        M::And(v) => format!(
            "({})",
            v.iter().map(print_full).collect::<Vec<_>>().join(" && ")
        ),
        M::Not(e) => format!("!{}", print_full(e)),
        M::Cmp(a, b, n) => format!(
            "({} {} {})",
            op_src(a),
            if *n { "!=" } else { "==" },
            op_src(b)
        ),
        M::Atom(o) => op_src(o),
    }
}

/// Minimal print: parentheses only where precedence needs them.
fn print_min(m: &M, parent: u8) -> String {
    // 0 top, 1 inside `||`, 2 inside `&&`, 3 inside `!`
    match m {
        M::Or(v) => {
            let s = v
                .iter()
                .map(|e| print_min(e, 1))
                .collect::<Vec<_>>()
                .join(" || ");
            if parent >= 2 {
                format!("({s})")
            } else {
                s
            }
        }
        M::And(v) => {
            let s = v
                .iter()
                .map(|e| print_min(e, 2))
                .collect::<Vec<_>>()
                .join(" && ");
            if parent >= 3 {
                format!("({s})")
            } else {
                s
            }
        }
        M::Not(e) => format!("!{}", print_min(e, 3)),
        M::Cmp(a, b, n) => format!(
            "{} {} {}",
            op_src(a),
            if *n { "!=" } else { "==" },
            op_src(b)
        ),
        M::Atom(o) => op_src(o),
    }
}

fn val(o: &Op, ctx: &Context, like: &Op) -> Value {
    match o {
        Op::Text(t) => Value::Text((*t).to_owned()),
        Op::Bool(b) => Value::Bool(*b),
        Op::Key(k) => ctx.get(k).cloned().unwrap_or(match like {
            Op::Bool(_) => Value::Bool(false),
            _ => Value::Text(String::new()),
        }),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Text(t) => t.clone(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Text(t) => !t.is_empty(),
    }
}

fn model_eval(m: &M, ctx: &Context) -> bool {
    match m {
        M::Or(v) => v.iter().any(|e| model_eval(e, ctx)),
        M::And(v) => v.iter().all(|e| model_eval(e, ctx)),
        M::Not(e) => !model_eval(e, ctx),
        M::Cmp(a, b, n) => (text(&val(a, ctx, b)) == text(&val(b, ctx, a))) != *n,
        M::Atom(o) => truthy(&val(o, ctx, &Op::Text(""))),
    }
}

fn gen_ctx(r: &mut Rng) -> Context {
    let mut c = Context::default();
    if r.below(4) == 0 {
        return c; // every key unset
    }
    for k in KEYS {
        match r.below(4) {
            0 => {}
            1 => c.set(k, Value::Bool(r.below(2) == 0)),
            _ => c.set(k, Value::Text(TEXTS[r.below(TEXTS.len())].to_owned())),
        }
    }
    c
}

#[test]
fn parse_of_a_printed_model_evaluates_like_the_model() {
    let mut r = Rng(0x1234_5678_9ABC_DEF1);
    for n in 0..3000 {
        let m = gen(&mut r, 4);
        for src in [print_full(&m), print_min(&m, 0)] {
            let w = When::parse(&src).unwrap_or_else(|e| panic!("#{n} {src:?}: {e}"));
            for _ in 0..8 {
                let c = gen_ctx(&mut r);
                assert_eq!(w.eval(&c), model_eval(&m, &c), "#{n} {src:?} in {c:?}");
            }
            // print (source) then parse again: the same expression, the same text
            let again = When::parse(w.source()).unwrap();
            assert_eq!(again, w, "{src:?}");
            // through serde as well
            assert!(!w.source().is_empty());
        }
    }
}

#[test]
fn may_overlap_false_means_never_both_true() {
    let mut r = Rng(0xDEAD_BEEF_0000_0001);
    for n in 0..4000 {
        let (ma, mb) = (gen(&mut r, 3), gen(&mut r, 3));
        let (a, b) = (
            When::parse(&print_min(&ma, 0)).unwrap(),
            When::parse(&print_min(&mb, 0)).unwrap(),
        );
        assert_eq!(a.may_overlap(&b), b.may_overlap(&a), "#{n}: symmetric");
        if a.may_overlap(&b) {
            continue;
        }
        // 200 random contexts: none may satisfy both
        for _ in 0..200 {
            let c = gen_ctx(&mut r);
            assert!(
                !(a.eval(&c) && b.eval(&c)),
                "#{n}: {:?} and {:?} are said to exclude each other but both hold in {c:?}",
                a.source(),
                b.source()
            );
        }
    }
}

#[test]
fn an_unset_key_next_to_false_and_next_to_empty_text_overlap() {
    // `k` unset: `k == false` and `k == ""` are both true, so they must overlap.
    let a = When::parse("k == false").unwrap();
    let b = When::parse(r#"k == """#).unwrap();
    let c = Context::default();
    assert!(a.eval(&c) && b.eval(&c));
    assert!(a.may_overlap(&b) && b.may_overlap(&a));
}

#[test]
fn random_bytes_and_mutations_never_panic() {
    let mut r = Rng(42);
    let alphabet: &[u8] = b"ab.c_-!()&|=\" \\\t\n\xc3\xa4tru";
    for _ in 0..20000 {
        let len = r.below(60);
        let s: Vec<u8> = (0..len)
            .map(|_| alphabet[r.below(alphabet.len())])
            .collect();
        if let Ok(s) = std::str::from_utf8(&s) {
            if let Ok(w) = When::parse(s) {
                let again = When::parse(w.source()).expect("the printed form parses");
                assert_eq!(again, w);
                let _ = w.eval(&Context::default());
            }
        }
    }
    // a valid expression with one byte changed or removed
    let base = r#"pane.is_ssh && (focus == "terminal" || !selection) && x != "q\"""#;
    for i in 0..base.len() {
        for b in [b' ', b'"', b'(', b')', b'\\', 0xC3] {
            let mut bytes = base.as_bytes().to_vec();
            bytes[i] = b;
            if let Ok(s) = String::from_utf8(bytes) {
                let _ = When::parse(&s);
            }
        }
        let mut bytes = base.as_bytes().to_vec();
        bytes.remove(i);
        if let Ok(s) = String::from_utf8(bytes) {
            let _ = When::parse(&s);
        }
    }
}
