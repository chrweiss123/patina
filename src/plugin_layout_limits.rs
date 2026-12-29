// SPDX-License-Identifier: GPL-3.0-or-later
//! The ranges of the API 5 layout keys at both edges, read through the answer parser as a
//! plugin's answer is: the edges are taken, one past each edge is refused with the place of
//! the key (the tests of `plugin::layout` cover one side of most ranges, these both). And the
//! example's real sidebar (`testdata/plugins/alarm-list-layout*.json`) parses well within the
//! limits.

use serde_json::{json, Value};

use crate::plugin::layout::{self, Change, Kind};
use crate::plugin::ui;

/// Reads `node` as the layout of an API 5 answer.
fn read(node: &Value) -> Result<layout::Layout, String> {
    let answer = json!({ "layout": node });
    match ui::parse_answer(answer.to_string().as_bytes(), 5) {
        Ok(ui::Answer {
            layout: Some(Change::Full(layout)),
            ..
        }) => Ok(*layout),
        Ok(_) => Err("no layout".to_owned()),
        Err(error) => Err(error.message()),
    }
}

/// `make(value)` is taken for every value of `good` and refused, naming `key`, for every value
/// of `bad`.
fn edges(what: &str, key: &str, make: impl Fn(Value) -> Value, good: &[Value], bad: &[Value]) {
    for value in good {
        let node = make(value.clone());
        if let Err(error) = read(&node) {
            panic!("{what} = {value}: refused: {error}\n{node}");
        }
    }
    for value in bad {
        let node = make(value.clone());
        match read(&node) {
            Ok(_) => panic!("{what} = {value}: taken\n{node}"),
            Err(error) => assert!(error.contains(key), "{what} = {value}: {error}"),
        }
    }
}

#[test]
fn every_range_takes_both_edges_and_refuses_one_past_them() {
    let row = |key: &'static str| move |value| json!({"type": "row", key: value, "children": []});
    edges(
        "spacing",
        "spacing",
        row("spacing"),
        &[json!(0), json!(64)],
        &[json!(-1), json!(65), json!("8")],
    );
    edges(
        "padding",
        "padding",
        row("padding"),
        &[json!(0), json!(64), json!([0, 64]), json!([64, 0])],
        &[json!(65), json!([65, 0]), json!([0, -1]), json!([1, 2, 3])],
    );
    let grid = |key: &'static str| move |value| json!({"type": "grid", key: value, "children": []});
    edges(
        "grid columns",
        "columns",
        grid("columns"),
        &[json!(1), json!(12)],
        &[json!(0), json!(13)],
    );
    edges(
        "min_column_width",
        "min_column_width",
        grid("min_column_width"),
        &[json!(40), json!(1200)],
        &[json!(39), json!(1201)],
    );
    let spacer = |key: &'static str| move |value| json!({"type": "spacer", key: value});
    for key in ["width", "height"] {
        edges(
            key,
            key,
            spacer(key),
            &[
                json!(0),
                json!(4096),
                json!("fill"),
                json!("content"),
                json!({"fill": 1}),
                json!({"fill": 12}),
            ],
            &[
                json!(-1),
                json!(4097),
                json!("auto"),
                json!({"fill": 0}),
                json!({"fill": 13}),
            ],
        );
    }
    for key in ["min_width", "max_width", "min_height", "max_height"] {
        edges(
            key,
            key,
            spacer(key),
            &[json!(0), json!(4096)],
            &[json!(-1), json!(4097), json!("fill")],
        );
    }
    edges(
        "min_width against max_width",
        "max_width",
        |max| json!({"type": "spacer", "min_width": 100, "max_width": max}),
        &[json!(100), json!(101)],
        &[json!(99)],
    );
    edges(
        "max_lines",
        "max_lines",
        |value| json!({"type": "text", "text": "a", "max_lines": value}),
        &[json!(1), json!(100)],
        &[json!(0), json!(101)],
    );
    edges(
        "debounce_ms",
        "debounce_ms",
        |value| json!({"type": "input", "id": "i", "debounce_ms": value}),
        &[json!(0), json!(5000)],
        &[json!(-1), json!(5001)],
    );
    edges(
        "item_height",
        "item_height",
        |value| json!({"type": "list", "id": "l", "item_height": value, "items": []}),
        &[json!(24), json!(400)],
        &[json!(23), json!(401)],
    );
    let options = |count: usize| -> Value {
        (0..count)
            .map(|i| json!({"value": format!("v{i}")}))
            .collect()
    };
    edges(
        "segment options",
        "options",
        |value| json!({"type": "segment", "id": "s", "options": value}),
        &[options(2), options(12)],
        &[options(1), options(13)],
    );
    edges(
        "select options",
        "options",
        |value| json!({"type": "select", "id": "s", "options": value}),
        &[options(1), options(layout::MAX_OPTIONS)],
        &[options(0), options(layout::MAX_OPTIONS + 1)],
    );
    edges(
        "id",
        "id",
        |value| json!({"type": "button", "id": value, "label": "x"}),
        &[json!("a"), json!("a".repeat(64)), json!("A-z_0.9:x")],
        &[json!(""), json!("a".repeat(65)), json!("a b"), json!("ä")],
    );
    edges(
        "list key",
        "key",
        |value| json!({"type": "list", "id": "l", "items": [{"key": value, "node": {"type": "spacer"}}]}),
        &[json!("k"), json!("k".repeat(512))],
        &[json!(""), json!("k".repeat(513))],
    );
}

#[test]
fn an_api_4_answer_with_out_of_range_layout_keys_reads_as_before() {
    // Old plugins never see the layout rules: the same answer is a v4 answer without a tree.
    let answer = json!({"layout": {"type": "row", "spacing": 999}, "update": "x"});
    for api in [3, 4] {
        let read = ui::parse_answer(answer.to_string().as_bytes(), api).unwrap();
        assert!(read.layout.is_none() && read.tree.is_none(), "API {api}");
    }
}

#[test]
fn the_example_sidebar_parses_well_within_the_limits() {
    for text in [
        include_str!("../testdata/plugins/alarm-list-layout.json"),
        include_str!("../testdata/plugins/alarm-list-layout-open.json"),
    ] {
        let value: Value = serde_json::from_str(text).unwrap();
        let layout = read(&value["layout"]).unwrap();
        let list = crate::plugin_layout_view::find_list(&layout, "alarms").expect("the list");
        assert_eq!(list.items.len(), 40);
        assert!(list.items.iter().all(|item| item.expand.is_some()));
        // The ids outside the list are unique and found; inside items they repeat per item.
        for id in [
            "head",
            "refresh",
            "settings",
            "tiles",
            "toolbar",
            "search",
            "set",
            "chips",
            "add-filter",
            "group",
            "alarms",
        ] {
            assert!(layout.find(id).is_some(), "{id}");
        }
        assert!(matches!(
            layout.find("alarms").map(|node| &node.kind),
            Some(Kind::List(_))
        ));
        assert!(layout.find("connect").is_none(), "item ids are per item");
    }
    // The open item says so.
    let value: Value = serde_json::from_str(include_str!(
        "../testdata/plugins/alarm-list-layout-open.json"
    ))
    .unwrap();
    let layout = read(&value["layout"]).unwrap();
    let list = crate::plugin_layout_view::find_list(&layout, "alarms").unwrap();
    assert_eq!(list.items[0].open, Some(true));
    assert!(list.items[1..].iter().all(|item| item.open.is_none()));
}
