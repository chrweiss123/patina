// SPDX-License-Identifier: GPL-3.0-or-later
//! A saved file is untrusted: every rule of `validate` has a case, and nothing may panic or
//! use unbounded memory.

use patina_layout::*;
use serde_json::{json, Value};

fn base() -> Value {
    json!({
        "format": 1,
        "pages": [{"id": 1, "root": {"type": "leaf", "id": 1, "kind": "terminal"}, "focus": 1}],
        "active": 0,
        "left": {"visible": false, "width": 280.0, "views": [], "active": 0},
        "right": {"visible": true, "width": 300.0, "views": ["files.tree"], "active": 0},
    })
}
fn leaf(id: u64) -> Value {
    json!({"type": "leaf", "id": id, "kind": "terminal"})
}
fn split(parts: Vec<(f64, Value)>) -> Value {
    json!({"type": "split", "axis": "vertical",
           "parts": parts.into_iter().map(|(w, n)| json!({"weight": w, "node": n})).collect::<Vec<_>>()})
}
fn load(v: &Value) -> Result<Window, LayoutError> {
    Window::from_json(&v.to_string())
}
fn with_root(root: Value, focus: u64) -> Value {
    let mut v = base();
    v["pages"][0]["root"] = root;
    v["pages"][0]["focus"] = json!(focus);
    v
}

#[test]
fn the_minimal_file_loads() {
    let w = load(&base()).unwrap();
    assert_eq!(
        (w.pages.len(), w.right.views.len(), w.next_pane),
        (1, 1, 2),
        "counters are raised"
    );
}

#[test]
fn format_is_required_and_checked() {
    let mut v = base();
    v["format"] = json!(2);
    assert_eq!(load(&v), Err(LayoutError::Format(2)));
    v.as_object_mut().unwrap().remove("format");
    assert!(matches!(load(&v), Err(LayoutError::Json(_))));
    for s in ["", "[]", "null", "{", "{\"format\":1}", "\u{0}"] {
        assert!(Window::from_json(s).is_err(), "{s:?}");
    }
}

#[test]
fn unknown_fields_and_wrong_types_are_refused() {
    let mut v = base();
    v["extra"] = json!(1);
    assert!(load(&v).is_err());
    let mut v = base();
    v["pages"][0]["root"]["colour"] = json!("red");
    assert!(load(&v).is_err());
    let mut v = base();
    v["pages"][0]["root"]["type"] = json!("nothing");
    assert!(load(&v).is_err());
    let mut v = base();
    v["active"] = json!(-1);
    assert!(load(&v).is_err());
}

#[test]
fn rules_of_validate() {
    let bad = |v: Value| assert!(load(&v).is_err(), "{v}");
    // ids unique
    bad(with_root(split(vec![(1.0, leaf(1)), (1.0, leaf(1))]), 1));
    let mut v = base();
    let page = v["pages"][0].clone();
    v["pages"] = json!([page.clone(), page]);
    bad(v);
    // weights
    for w in [0.0, -1.0, 2.0e6] {
        bad(with_root(split(vec![(w, leaf(1)), (1.0, leaf(2))]), 1));
    }
    // too large for f32 (finite as f64), and too large for any number
    bad(with_root(
        split(vec![(1.0e300, leaf(1)), (1.0, leaf(2))]),
        1,
    ));
    let text = with_root(split(vec![(7.0, leaf(1)), (1.0, leaf(2))]), 1)
        .to_string()
        .replacen("7.0", "1e999", 1);
    assert!(Window::from_json(&text).is_err());
    // a split of one part, an empty stack, stack active out of range
    bad(with_root(split(vec![(1.0, leaf(1))]), 1));
    bad(with_root(
        json!({"type": "stack", "items": [], "active": 0}),
        1,
    ));
    bad(with_root(
        json!({"type": "stack", "items": [leaf(1)], "active": 1}),
        1,
    ));
    // focus and zoom must be on the page
    bad(with_root(leaf(1), 9));
    let mut v = base();
    v["pages"][0]["zoom"] = json!(9);
    bad(v);
    // window active, no pages
    let mut v = base();
    v["active"] = json!(1);
    bad(v);
    let mut v = base();
    v["pages"] = json!([]);
    bad(v);
    // docks: width, active, duplicate view across docks, invalid id
    let mut v = base();
    v["left"]["width"] = json!(5.0);
    bad(v);
    let mut v = base();
    v["left"]["active"] = json!(3);
    bad(v);
    let mut v = base();
    v["left"]["views"] = json!(["files.tree"]);
    bad(v);
    let mut v = base();
    v["left"]["views"] = json!(["Files Tree"]);
    bad(v);
    // kind must be an id
    bad(with_root(
        json!({"type": "leaf", "id": 1, "kind": "ter minal"}),
        1,
    ));
    // an id that cannot be counted past
    bad(with_root(
        json!({"type": "leaf", "id": u64::MAX, "kind": "terminal"}),
        u64::MAX,
    ));
    // counters below an id
    let mut v = base();
    v["next_pane"] = json!(1);
    assert!(load(&v).is_ok(), "raised, not refused");
    // title
    let mut v = base();
    v["pages"][0]["title"] = json!("a\u{7}b");
    bad(v);
    let mut v = base();
    v["pages"][0]["title"] = json!("x".repeat(MAX_TITLE_BYTES + 1));
    bad(v);
}

#[test]
fn weights_outside_the_limits_are_put_right_on_load() {
    let w = load(&with_root(
        split(vec![(1.0e-30, leaf(1)), (1.0, leaf(2))]),
        1,
    ))
    .unwrap();
    let Node::Split { parts, .. } = &w.pages[0].root else {
        panic!()
    };
    assert!(
        parts[0].weight >= MIN_SHARE - 1e-6
            && (parts[0].weight + parts[1].weight - 1.0).abs() < 1e-5
    );
    // a collapsed file is also put into the normal form: a stack of one is its item
    let w = load(&with_root(
        json!({"type": "stack", "items": [leaf(1)], "active": 0}),
        1,
    ))
    .unwrap();
    assert!(matches!(w.pages[0].root, Node::Leaf(_)));
}

#[test]
fn depth_limit() {
    // a chain of alternating splits `depth` nodes deep, each split with two parts
    fn chain(depth: usize, id: &mut u64) -> Value {
        if depth <= 1 {
            *id += 1;
            return leaf(*id);
        }
        let a = chain(depth - 1, id);
        *id += 1;
        let b = leaf(*id);
        let axis = if depth.is_multiple_of(2) {
            "vertical"
        } else {
            "horizontal"
        };
        json!({"type": "split", "axis": axis, "parts": [{"weight": 1.0, "node": a}, {"weight": 1.0, "node": b}]})
    }
    let ok = {
        let mut id = 0;
        chain(MAX_DEPTH, &mut id)
    };
    let w = load(&with_root(ok, 1)).expect("the deepest allowed tree loads");
    assert_eq!(w.pages[0].root.depth(), MAX_DEPTH);
    assert_eq!(Window::from_json(&w.to_json()).unwrap(), w, "and saves");
    for d in [MAX_DEPTH + 1, 60, 200] {
        let mut id = 0;
        assert!(load(&with_root(chain(d, &mut id), 1)).is_err(), "depth {d}");
    }
}

#[test]
fn bombs_are_refused_without_a_crash() {
    // nesting far beyond what the reader accepts
    for n in [1_000, 1_000_000] {
        let s = "[".repeat(n);
        assert!(Window::from_json(&s).is_err());
        let s = format!("{}1{}", "{\"a\":".repeat(n), "}".repeat(n));
        assert!(Window::from_json(&s).is_err());
    }
    // too large as text
    let big = " ".repeat(MAX_JSON_BYTES + 1);
    assert_eq!(
        Window::from_json(&big),
        Err(LayoutError::TooLarge("the layout file"))
    );
    // too many nodes: one split of 4096 leaves is 4097 nodes
    let parts: Vec<(f64, Value)> = (1..=MAX_NODES as u64).map(|i| (1.0, leaf(i))).collect();
    assert!(matches!(
        load(&with_root(split(parts), 1)),
        Err(LayoutError::TooMany("nodes"))
    ));
    // the limit itself is fine
    let parts: Vec<(f64, Value)> = (1..MAX_NODES as u64).map(|i| (1.0, leaf(i))).collect();
    let w = load(&with_root(split(parts), 1)).unwrap();
    assert_eq!(w.panes().count(), MAX_NODES - 1);
    // a state over its limit, and many states over the total
    let mut v = with_root(leaf(1), 1);
    v["pages"][0]["root"]["state"] = json!("x".repeat(MAX_STATE_BYTES + 1));
    assert_eq!(load(&v), Err(LayoutError::TooLarge("a pane state")));
    let state = json!("x".repeat(MAX_STATE_BYTES - 16));
    let parts: Vec<(f64, Value)> = (1..=70u64)
        .map(|i| {
            (
                1.0,
                json!({"type": "leaf", "id": i, "kind": "terminal", "state": state}),
            )
        })
        .collect();
    assert_eq!(
        load(&with_root(split(parts), 1)),
        Err(LayoutError::TooLarge("the pane states"))
    );
    // too many pages
    let mut v = base();
    let pages: Vec<Value> = (1..=(MAX_PAGES as u64 + 1))
        .map(|i| json!({"id": i, "root": leaf(i), "focus": i}))
        .collect();
    v["pages"] = json!(pages);
    assert!(matches!(load(&v), Err(LayoutError::TooMany("pages"))));
}

#[test]
fn operations_stop_at_the_limits() {
    let mut w = Window::new(Leaf::new(PaneId(1), PaneKind::terminal()));
    let mut last = PaneId(1);
    let mut axis = Axis::Vertical;
    let mut err = None;
    for _ in 0..MAX_DEPTH + 2 {
        let l = w.new_leaf(PaneKind::terminal());
        let id = l.id;
        match w.split(last, axis, l, true) {
            Ok(()) => last = id,
            Err(e) => {
                err = Some(e);
                break;
            }
        }
        axis = if axis == Axis::Vertical {
            Axis::Horizontal
        } else {
            Axis::Vertical
        };
    }
    assert_eq!(err, Some(LayoutError::TooDeep));
    assert_eq!(w.pages[0].root.depth(), MAX_DEPTH);
    w.validate().unwrap();
    assert_eq!(
        Window::from_json(&w.to_json()).unwrap(),
        w,
        "what the operations build can be saved"
    );
}
