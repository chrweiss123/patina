// SPDX-License-Identifier: GPL-3.0-or-later
use serde_json::{json, Value};

use super::*;
use crate::plugin::ui::{parse_answer, Color};

fn layout(value: Value) -> Layout {
    match parse_layout(&value) {
        Ok(layout) => layout,
        Err(error) => panic!("{}", detail(error)),
    }
}

/// The problem and place of a refused tree.
fn refused(value: Value) -> String {
    detail(parse_layout(&value).expect_err("refused"))
}

fn refused_update(value: Value) -> String {
    detail(parse_update(&value).expect_err("refused"))
}

fn update(value: Value) -> Vec<Patch> {
    match parse_update(&value) {
        Ok(patches) => patches,
        Err(error) => panic!("{}", detail(error)),
    }
}

fn column(children: Vec<Value>) -> Value {
    json!({"type": "column", "children": children})
}

fn spacers(count: usize) -> Vec<Value> {
    vec![json!({"type": "spacer"}); count]
}

fn kind_of(node: &Node) -> &Kind {
    &node.kind
}

fn children_of(node: &Node) -> &[Node] {
    match &node.kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => &stack.children,
        Kind::Grid { children, .. } | Kind::Section { children, .. } => children,
        _ => &[],
    }
}

fn list_of(layout: &Layout, id: &str) -> List {
    match &layout.find(id).expect("the list").kind {
        Kind::List(list) => list.clone(),
        _ => panic!("no list"),
    }
}

fn keys(list: &List) -> Vec<&str> {
    list.items.iter().map(|item| item.key.as_str()).collect()
}

/// Every node type with its keys, as the contract lists them.
fn every_node() -> Value {
    json!({"type": "column", "id": "root", "spacing": 4, "padding": [2, 6], "align": "center",
        "frame": "card", "children": [
        {"type": "row", "wrap": true, "align": "end", "width": {"fill": 3}, "children": [
            {"type": "spacer", "width": "fill"},
            {"type": "separator"},
            {"type": "badge", "text": "3 open", "color": "orange", "id": "open"},
            {"type": "chip", "id": "f-crit", "label": "critical", "color": "danger",
             "active": true, "removable": true},
            {"type": "chip", "id": "add", "label": "add", "dashed": true},
            {"type": "tile", "label": "Critical", "value": 3, "color": "purple", "active": true,
             "dim": false, "id": "crit"},
            {"type": "icon", "name": "bell", "color": "warning", "size": "large"},
            {"type": "button", "id": "refresh", "icon": "plus", "style": "primary",
             "variant": "ghost", "color": "info", "disabled": true},
            {"type": "button", "id": "ack", "label": "Ack all"}
        ]},
        {"type": "grid", "columns": 3, "min_column_width": 120, "spacing": 2, "frame": "inset",
         "children": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]},
        {"type": "scroll", "height": 200, "child": {"type": "text", "text": "line 1\nline 2",
            "bold": true, "wrap": "ellipsis", "max_lines": 2, "align": "end"}},
        {"type": "section", "id": "s", "title": "Filters", "collapsible": true, "open": false,
         "toggle_events": true, "children": [
            {"type": "text", "spans": [{"text": "db-1 ", "bold": true, "mono": true},
                                       {"text": "down", "color": "danger", "small": true}],
             "dim": true},
            {"type": "since", "at": 1_767_000_000, "prefix": "since", "small": true,
             "color": "dim"},
            {"type": "input", "id": "q", "value": "db", "placeholder": "Search", "icon": "search",
             "debounce_ms": 500},
            {"type": "select", "id": "team", "value": "ops", "placeholder": "Team",
             "options": [{"value": "ops", "label": "Ops day"}, {"value": "net", "color": "info"}]},
            {"type": "multi", "id": "sev", "value": ["crit"],
             "options": [{"value": "crit"}, {"value": "major"}]},
            {"type": "multi", "id": "tri", "tristate": true, "value": {"crit": "on", "minor": "off"},
             "options": [{"value": "crit"}, {"value": "minor"}, {"value": "info"}]},
            {"type": "segment", "id": "view", "value": "list",
             "options": [{"value": "list"}, {"value": "grid", "color": "accent"}]}
        ]},
        {"type": "table", "id": "t", "width": "fill", "columns": [{"id": "host"}],
         "rows": [{"key": "r1", "cells": ["db-1"]}]},
        {"type": "form", "id": "f", "height": "content", "fields": [{"id": "name", "type": "text"}]},
        {"type": "list", "id": "alarms", "item_height": 48, "spacing": 4, "empty": "No alarms.",
         "toggle_events": true, "max_height": 900, "items": [
            {"key": "a-1", "open": true, "color": "danger",
             "node": {"type": "row", "children": [{"type": "text", "id": "t", "text": "a"},
                                                   {"type": "button", "id": "ack", "label": "Ack"}]},
             "expand": {"type": "column", "children": [{"type": "input", "id": "note"}]}},
            {"key": 2, "node": {"type": "text", "id": "t", "text": "b"}}
        ]}
    ]})
}

#[test]
fn every_node_type_parses_with_its_keys_and_defaults() {
    let tree = layout(every_node());
    let root = &tree.root;
    assert_eq!(root.id.as_deref(), Some("root"));
    let Kind::Column(stack) = kind_of(root) else {
        panic!("a column")
    };
    assert_eq!(stack.spacing, 4.0);
    assert_eq!(
        stack.padding,
        Padding {
            vertical: 2.0,
            horizontal: 6.0
        }
    );
    assert_eq!((stack.align, stack.frame), (Align::Center, Frame::Card));
    let [row, grid, scroll, section, table, form, list] = &stack.children[..] else {
        panic!("seven children")
    };
    let Kind::Row { stack: inner, wrap } = kind_of(row) else {
        panic!("a row")
    };
    assert!(*wrap);
    assert_eq!(inner.align, Align::End);
    assert_eq!(inner.spacing, DEFAULT_SPACING);
    assert_eq!(row.size.width, Length::Fill(3));
    assert_eq!(row.size.height, Length::Auto);
    assert_eq!(inner.children[0].size.width, Length::Fill(1));
    assert!(matches!(inner.children[1].kind, Kind::Separator));
    assert_eq!(
        inner.children[2].kind,
        Kind::Badge {
            text: "3 open".into(),
            color: Color::Orange
        }
    );
    assert_eq!(
        inner.children[3].kind,
        Kind::Chip {
            label: "critical".into(),
            color: Color::Danger,
            active: true,
            dashed: false,
            removable: true
        }
    );
    assert_eq!(
        inner.children[5].kind,
        Kind::Tile {
            label: "Critical".into(),
            value: "3".into(),
            color: Color::Purple,
            active: true,
            dim: false
        }
    );
    assert_eq!(
        inner.children[6].kind,
        Kind::Icon {
            name: "bell",
            color: Color::Warning,
            size: IconSize::Large
        }
    );
    let Kind::Button {
        label,
        icon,
        style,
        look,
    } = &inner.children[7].kind
    else {
        panic!("a button")
    };
    assert_eq!(
        (label, icon, style),
        (&None, &Some("plus"), &ui::ButtonStyle::Primary)
    );
    assert_eq!(
        *look,
        ui::Look {
            color: Some(Color::Info),
            variant: ui::Variant::Ghost,
            disabled: true
        }
    );
    assert_eq!(
        grid.kind,
        Kind::Grid {
            children: children_of(grid).to_vec(),
            columns: 3,
            min_column_width: Some(120.0),
            spacing: 2.0,
            frame: Frame::Inset
        }
    );
    let Kind::Scroll(child) = &scroll.kind else {
        panic!("a scroll")
    };
    assert_eq!(scroll.size.height, Length::Fixed(200.0));
    let Kind::Text(text) = &child.kind else {
        panic!("a text")
    };
    assert_eq!(text.spans.len(), 1);
    assert_eq!(text.spans[0].text, "line 1\nline 2");
    assert!(text.spans[0].style.bold);
    assert_eq!(
        (text.wrap, text.max_lines, text.align),
        (Wrap::Ellipsis, Some(2), Align::End)
    );
    let Kind::Section {
        title,
        collapsible,
        open,
        toggle_events,
        children,
    } = &section.kind
    else {
        panic!("a section")
    };
    assert_eq!(title.as_deref(), Some("Filters"));
    assert!(*collapsible && !*open && *toggle_events);
    let Kind::Text(spans) = &children[0].kind else {
        panic!("spans")
    };
    // The node's style is the base of its spans.
    assert_eq!(
        spans.spans[0].style,
        Style {
            bold: true,
            dim: true,
            mono: true,
            ..Style::default()
        }
    );
    assert_eq!(
        spans.spans[1].style,
        Style {
            dim: true,
            small: true,
            color: Color::Danger,
            ..Style::default()
        }
    );
    assert_eq!(
        children[1].kind,
        Kind::Since {
            at: 1_767_000_000,
            prefix: Some("since".into()),
            style: Style {
                small: true,
                color: Color::Dim,
                ..Style::default()
            }
        }
    );
    assert_eq!(
        children[2].kind,
        Kind::Input {
            value: "db".into(),
            placeholder: Some("Search".into()),
            icon: Some("search"),
            debounce_ms: 500
        }
    );
    let Kind::Select { options, value, .. } = &children[3].kind else {
        panic!("a select")
    };
    assert_eq!(value.as_deref(), Some("ops"));
    assert_eq!(options[0].label, "Ops day");
    assert_eq!(
        options[1],
        Choice {
            value: "net".into(),
            label: "net".into(),
            color: Some(Color::Info)
        }
    );
    let Kind::Multi { value, .. } = &children[4].kind else {
        panic!("a multi")
    };
    assert_eq!(*value, MultiValue::Set(vec!["crit".into()]));
    let Kind::Multi { value, .. } = &children[5].kind else {
        panic!("a multi")
    };
    assert_eq!(
        *value,
        MultiValue::Tri(BTreeMap::from([
            ("crit".into(), true),
            ("minor".into(), false)
        ]))
    );
    assert!(matches!(&children[6].kind, Kind::Segment { value: Some(v), .. } if v == "list"));
    assert!(matches!(&table.kind, Kind::Table(t) if t.id == "t" && t.rows.len() == 1));
    assert_eq!(table.id.as_deref(), Some("t"));
    assert!(matches!(&form.kind, Kind::Form(f) if f.id == "f"));
    assert_eq!(form.size.height, Length::Content);
    let Kind::List(list) = &list.kind else {
        panic!("a list")
    };
    assert_eq!((list.item_height, list.spacing), (48.0, 4.0));
    assert_eq!(list.empty.as_deref(), Some("No alarms."));
    assert!(list.toggle_events);
    assert_eq!(keys(list), ["a-1", "2"]);
    assert_eq!(
        list.index,
        HashMap::from([("a-1".into(), 0), ("2".into(), 1)])
    );
    assert_eq!(list.items[0].open, Some(true));
    assert_eq!(list.items[0].color, Some(Color::Danger));
    assert!(list.items[0].expand.is_some());
    assert_eq!((list.items[1].open, list.items[1].color), (None, None));
}

#[test]
fn defaults_of_the_contract() {
    let tree = layout(json!({"type": "column", "children": [
        {"type": "row"}, {"type": "grid"}, {"type": "section"},
        {"type": "list", "id": "l"}, {"type": "input", "id": "i"}, {"type": "text", "text": ""},
        {"type": "select", "id": "s", "options": [{"value": "a"}]}
    ]}));
    let Kind::Column(stack) = &tree.root.kind else {
        panic!()
    };
    assert_eq!(stack.align, Align::Start);
    assert_eq!(stack.padding, Padding::default());
    let Kind::Row { stack: row, wrap } = &stack.children[0].kind else {
        panic!()
    };
    assert_eq!(
        (row.align, *wrap, row.frame),
        (Align::Center, false, Frame::None)
    );
    assert!(matches!(
        stack.children[1].kind,
        Kind::Grid {
            columns: 2,
            min_column_width: None,
            ..
        }
    ));
    assert!(matches!(
        stack.children[2].kind,
        Kind::Section {
            open: true,
            collapsible: false,
            toggle_events: false,
            ..
        }
    ));
    let Kind::List(list) = &stack.children[3].kind else {
        panic!()
    };
    assert_eq!(
        (list.item_height, list.spacing),
        (DEFAULT_ITEM_HEIGHT, DEFAULT_LIST_SPACING)
    );
    assert!(matches!(
        &stack.children[4].kind,
        Kind::Input { debounce_ms: DEFAULT_DEBOUNCE_MS, value, .. } if value.is_empty()
    ));
    assert!(matches!(&stack.children[5].kind, Kind::Text(text)
        if text.wrap == Wrap::Word && text.max_lines.is_none() && text.align == Align::Start));
    assert!(matches!(
        &stack.children[6].kind,
        Kind::Select { value: None, .. }
    ));
    for node in &stack.children {
        assert_eq!(node.size, Size::default());
    }
}

#[test]
fn every_rule_refuses_with_its_place() {
    let cases: Vec<(Value, &str)> = vec![
        (json!([]), "an object was expected (at layout)"),
        (json!({}), "the node has no type (at layout.type)"),
        (
            json!({"type": "box"}),
            "an unknown element type (at layout.type)",
        ),
        (
            column(vec![json!({"type": "text"})]),
            "a required text is missing (at layout.children[0].text)",
        ),
        (
            json!({"type": "column", "children": {}}),
            "a list of nodes was expected (at layout.children)",
        ),
        (
            column(vec![
                json!({"type": "text", "text": "x"}),
                json!({"type": "text", "text": "x"}),
                json!({"type": "text", "spans": [{"text": "a", "color": "pink"}]}),
            ]),
            "an unknown colour (at layout.children[2].spans[0].color)",
        ),
        (
            json!({"type": "text", "text": "a", "spans": [{"text": "b"}]}),
            "a text has either text or spans (at layout.spans)",
        ),
        (
            json!({"type": "text", "spans": []}),
            "a text has 1 to 64 spans (at layout.spans)",
        ),
        (
            json!({"type": "text", "text": "a", "small": true, "large": true}),
            "small and large exclude each other (at layout.large)",
        ),
        (
            json!({"type": "text", "text": "a", "wrap": "char"}),
            "an unknown wrap (at layout.wrap)",
        ),
        (
            json!({"type": "text", "text": "a", "max_lines": 0}),
            "a line count is 1 to 100 (at layout.max_lines)",
        ),
        (
            json!({"type": "text", "text": "a", "max_lines": 101}),
            "a line count is 1 to 100 (at layout.max_lines)",
        ),
        (
            json!({"type": "text", "text": "a", "bold": "yes"}),
            "true or false was expected (at layout.bold)",
        ),
        (
            json!({"type": "text", "text": "x".repeat(ui::MAX_TEXT + 1)}),
            "a text is longer than 8192 characters (at layout.text)",
        ),
        (
            json!({"type": "spacer", "width": "wide"}),
            "a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels (at layout.width)",
        ),
        (
            json!({"type": "spacer", "height": {"fill": 13}}),
            "a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels (at layout.height)",
        ),
        (
            json!({"type": "spacer", "width": 4097}),
            "a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels (at layout.width)",
        ),
        (
            json!({"type": "spacer", "width": -1}),
            "a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels (at layout.width)",
        ),
        (
            json!({"type": "spacer", "min_width": "fill"}),
            "a size is 0 to 4096 pixels (at layout.min_width)",
        ),
        (
            json!({"type": "spacer", "min_height": 30, "max_height": 20}),
            "the minimum is larger than the maximum (at layout.max_height)",
        ),
        (
            json!({"type": "row", "spacing": 65}),
            "a spacing is 0 to 64 pixels (at layout.spacing)",
        ),
        (
            json!({"type": "row", "padding": [1, 2, 3]}),
            "a padding is a number or a pair of numbers from 0 to 64 (at layout.padding)",
        ),
        (
            json!({"type": "row", "padding": 65}),
            "a padding is a number or a pair of numbers from 0 to 64 (at layout.padding)",
        ),
        (
            json!({"type": "row", "align": "left"}),
            "an unknown alignment (at layout.align)",
        ),
        (
            json!({"type": "row", "frame": "box"}),
            "an unknown frame (at layout.frame)",
        ),
        (
            json!({"type": "grid", "columns": 13}),
            "a grid has 1 to 12 columns (at layout.columns)",
        ),
        (
            json!({"type": "grid", "columns": 0}),
            "a grid has 1 to 12 columns (at layout.columns)",
        ),
        (
            json!({"type": "grid", "min_column_width": 39}),
            "a minimum column width is 40 to 1200 pixels (at layout.min_column_width)",
        ),
        (
            json!({"type": "scroll"}),
            "a scroll needs one child node (at layout.child)",
        ),
        (
            json!({"type": "section", "collapsible": true}),
            "the element needs an id (at layout.id)",
        ),
        (
            json!({"type": "button", "id": "b"}),
            "a button needs a label or an icon (at layout.label)",
        ),
        (
            json!({"type": "button", "label": "Go"}),
            "the element needs an id (at layout.id)",
        ),
        (
            json!({"type": "button", "id": "b", "label": "Go", "variant": "flat"}),
            "an unknown variant (at layout.variant)",
        ),
        (
            json!({"type": "chip", "label": "x"}),
            "the element needs an id (at layout.id)",
        ),
        (
            json!({"type": "icon", "name": "user"}),
            "an icon Patina does not have (at layout.name)",
        ),
        (
            json!({"type": "icon"}),
            "a required text is missing (at layout.name)",
        ),
        (
            json!({"type": "icon", "name": "bell", "size": "huge"}),
            "an unknown size (at layout.size)",
        ),
        (
            json!({"type": "since", "at": "now"}),
            "a time is unix seconds at most 100 years from now (at layout.at)",
        ),
        (
            json!({"type": "since", "at": i64::MAX}),
            "a time is unix seconds at most 100 years from now (at layout.at)",
        ),
        (
            json!({"type": "input", "id": "i", "debounce_ms": 5001}),
            "a pause is 0 to 5000 milliseconds (at layout.debounce_ms)",
        ),
        (
            json!({"type": "input", "id": "a b"}),
            "an id has 1 to 64 letters, digits or -_.: (at layout.id)",
        ),
        (
            json!({"type": "select", "id": "s"}),
            "a select or multi has 1 to 1000 options (at layout.options)",
        ),
        (
            json!({"type": "select", "id": "s", "options": [{"value": ""}]}),
            "an option value has 1 to 512 bytes (at layout.options[0].value)",
        ),
        (
            json!({"type": "select", "id": "s", "options": [{"value": "x".repeat(513)}]}),
            "an option value has 1 to 512 bytes (at layout.options[0].value)",
        ),
        (
            json!({"type": "select", "id": "s", "options": [{"value": "a"}, {"value": "a"}]}),
            "two options have the same value (at layout.options[1].value)",
        ),
        (
            json!({"type": "select", "id": "s", "options": [{"value": "a"}], "value": "b"}),
            "no option has this value (at layout.value)",
        ),
        (
            json!({"type": "segment", "id": "s", "options": [{"value": "a"}]}),
            "a segment has 2 to 12 options (at layout.options)",
        ),
        (
            json!({"type": "multi", "id": "m", "options": [{"value": "a"}], "value": "a"}),
            "a value is a list of option values (at layout.value)",
        ),
        (
            json!({"type": "multi", "id": "m", "options": [{"value": "a"}, {"value": "b"}],
                   "value": ["a", "a"]}),
            "a value is named twice (at layout.value[1])",
        ),
        (
            json!({"type": "multi", "id": "m", "options": [{"value": "a"}], "value": ["c"]}),
            "no option has this value (at layout.value[0])",
        ),
        (
            json!({"type": "multi", "id": "m", "tristate": true, "options": [{"value": "a"}],
                   "value": ["a"]}),
            "a tri-state value maps option values to on or off (at layout.value)",
        ),
        (
            json!({"type": "multi", "id": "m", "tristate": true, "options": [{"value": "a"}],
                   "value": {"a": "maybe"}}),
            "a tri-state value maps option values to on or off (at layout.value)",
        ),
        (
            json!({"type": "list", "id": "l", "item_height": 23}),
            "an item height is 24 to 400 pixels (at layout.item_height)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"node": {"type": "spacer"}}]}),
            "a list item needs a key of 1 to 512 bytes (at layout.items[0].key)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"key": "a"}]}),
            "a list item needs a node (at layout.items[0].node)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [
                {"key": "a", "node": {"type": "spacer"}}, {"key": "a", "node": {"type": "spacer"}}]}),
            "two items have the same key (at layout.items[1].key)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"key": "a", "node": {"type": "column",
                "children": [{"type": "list", "id": "inner"}]}}]}),
            "no list, table or form inside a list item (at layout.items[0].node.children[0].type)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"key": "a", "node": {"type": "spacer"},
                "expand": {"type": "table", "id": "t", "columns": [{"id": "c"}]}}]}),
            "no list, table or form inside a list item (at layout.items[0].expand.type)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"key": "a",
                "node": {"type": "form", "id": "f", "fields": []}}]}),
            "no list, table or form inside a list item (at layout.items[0].node.type)",
        ),
        (
            json!({"type": "list", "id": "l", "items": [{"key": "a",
                "node": {"type": "text", "id": "x", "text": "a"},
                "expand": {"type": "text", "id": "x", "text": "b"}}]}),
            "two nodes of one list item have the same id (at layout.items[0].expand.id)",
        ),
        (
            column(vec![
                json!({"type": "text", "id": "x", "text": "a"}),
                json!({"type": "table", "id": "x", "columns": [{"id": "c"}]}),
            ]),
            "two elements have the same id (at layout.children[1].id)",
        ),
        (
            json!({"type": "table", "id": "t", "columns": []}),
            "a table has 1 to 32 columns (at layout.columns)",
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(refused(value.clone()), expected, "{value}");
    }
    // A form's own check names the form's place.
    let problem = refused(column(vec![json!({"type": "form", "id": "f", "fields": [
        {"id": "a", "type": "nonsense"}]})]));
    assert!(problem.ends_with("(at layout.children[0])"), "{problem}");
}

#[test]
fn texts_are_cleaned_and_labels_are_one_line() {
    let tree = layout(column(vec![
        json!({"type": "text", "text": "a\u{202e}b\nc\u{7}d"}),
        json!({"type": "badge", "text": "x\ny"}),
        json!({"type": "select", "id": "s", "options": [{"value": "a\nb"}]}),
    ]));
    let children = children_of(&tree.root);
    assert!(matches!(&children[0].kind, Kind::Text(t) if t.spans[0].text == "ab\ncd"));
    // Spans keep their spaces (they are shown joined), lose what is hidden.
    let tree = layout(
        json!({"type": "text", "spans": [{"text": "db-1\t "}, {"text": "\u{200b}down\r\n  2"}]}),
    );
    assert!(matches!(&tree.root.kind, Kind::Text(t)
        if t.spans[0].text == "db-1  " && t.spans[1].text == "down\n  2"));
    assert!(matches!(&children[1].kind, Kind::Badge { text, .. } if text == "x y"));
    // An option value is kept as it is (it is sent back); its shown label is one clean line.
    assert!(matches!(&children[2].kind, Kind::Select { options, .. }
        if options[0].value == "a\nb" && options[0].label == "a b"));
}

#[test]
fn unknown_keys_are_ignored() {
    let tree = layout(json!({"type": "text", "text": "a", "glow": true, "future": {"x": 1}}));
    assert!(matches!(tree.root.kind, Kind::Text(_)));
}

#[test]
fn icons_are_patinas_own() {
    let mut sorted = ICONS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted, ICONS, "sorted, without doubles");
    for name in super::super::display::ICONS {
        assert!(ICONS.contains(&name), "{name}");
    }
    // The extras of the contract that Patina draws; the others are refused, never drawn as a
    // box.
    for name in [
        "refresh",
        "close",
        "plus",
        "chevron-down",
        "terminal",
        "copy",
    ] {
        assert!(ICONS.contains(&name), "{name}");
    }
    for name in ["filter", "chevron-right", "link", "user"] {
        assert!(!ICONS.contains(&name), "{name}");
    }
    assert_eq!(ICONS.len(), super::super::display::ICONS.len() + 6);
}

// ---------------------------------------------------------------------------
// Limits
// ---------------------------------------------------------------------------

#[test]
fn nodes_at_the_limit_and_one_over() {
    let fits = column(spacers(MAX_NODES - 1));
    assert!(parse_layout(&fits).is_ok());
    let over = column(spacers(MAX_NODES));
    assert_eq!(
        refused(over),
        format!(
            "the layout has more than 100000 nodes (at layout.children[{}])",
            MAX_NODES - 1
        )
    );
    // Spans count as nodes.
    let mut children = spacers(MAX_NODES - 66);
    children.push(json!({"type": "text", "spans": vec![json!({"text": "s"}); 64]}));
    assert!(parse_layout(&column(children.clone())).is_ok());
    children.push(json!({"type": "spacer"}));
    assert!(refused(column(children)).starts_with("the layout has more than 100000 nodes"));
}

#[test]
fn items_over_the_limit_are_refused_before_they_are_read() {
    let item = json!({"key": "k", "node": {"type": "spacer"}});
    let over = json!({"type": "list", "id": "l", "items": vec![item; MAX_ITEMS + 1]});
    assert_eq!(
        refused(over),
        "the layout has more than 100000 list items (at layout.items)"
    );
    // All lists together.
    let half = |id: &str, count: usize| {
        let items: Vec<Value> = (0..count)
            .map(|key| json!({"key": key, "node": {"type": "spacer"}}))
            .collect();
        json!({"type": "list", "id": id, "items": items})
    };
    let two = column(vec![half("a", 50_000), half("b", 50_001)]);
    assert_eq!(
        refused(two),
        "the layout has more than 100000 list items (at layout.children[1].items)"
    );
    assert!(parse_layout(&column(vec![half("a", 40_000), half("b", 40_000)])).is_ok());
}

fn nested(levels: usize) -> Value {
    let mut node = json!({"type": "spacer"});
    for _ in 1..levels {
        node = column(vec![node]);
    }
    node
}

#[test]
fn nesting_at_the_limit_and_one_over() {
    assert!(parse_layout(&nested(MAX_DEPTH)).is_ok());
    assert!(refused(nested(MAX_DEPTH + 1)).starts_with("the layout nests deeper than 24 levels"));
    // List item nodes are one level below their list.
    let item =
        json!({"type": "list", "id": "l", "items": [{"key": "a", "node": nested(MAX_DEPTH - 1)}]});
    assert!(parse_layout(&item).is_ok());
    let item =
        json!({"type": "list", "id": "l", "items": [{"key": "a", "node": nested(MAX_DEPTH)}]});
    assert!(refused(item).starts_with("the layout nests deeper than 24 levels"));
}

#[test]
fn spans_and_options_at_the_limit_and_one_over() {
    let spans = |count: usize| json!({"type": "text", "spans": vec![json!({"text": "s"}); count]});
    assert!(parse_layout(&spans(MAX_SPANS)).is_ok());
    assert_eq!(
        refused(spans(MAX_SPANS + 1)),
        "a text has 1 to 64 spans (at layout.spans)"
    );
    let options = |kind: &str, count: usize| {
        let options: Vec<Value> = (0..count).map(|value| json!({"value": value})).collect();
        json!({"type": kind, "id": "o", "options": options})
    };
    for kind in ["select", "multi"] {
        assert!(parse_layout(&options(kind, MAX_OPTIONS)).is_ok());
        assert_eq!(
            refused(options(kind, MAX_OPTIONS + 1)),
            "a select or multi has 1 to 1000 options (at layout.options)"
        );
    }
    assert!(parse_layout(&options("segment", 2)).is_ok());
    assert!(parse_layout(&options("segment", 12)).is_ok());
    for count in [1, 13] {
        assert_eq!(
            refused(options("segment", count)),
            "a segment has 2 to 12 options (at layout.options)"
        );
    }
}

#[test]
fn updates_at_the_limit_and_one_over() {
    let op = json!({"list": "l", "remove": ["x"]});
    assert_eq!(
        update(json!(vec![op.clone(); MAX_UPDATES])).len(),
        MAX_UPDATES
    );
    assert_eq!(
        refused_update(json!(vec![op; MAX_UPDATES + 1])),
        "an update has at most 1000 operations (at update)"
    );
    let mut tree = layout(json!({"type": "list", "id": "l"}));
    let many = vec![
        Patch::List {
            id: "l".into(),
            upsert: Vec::new(),
            remove: Vec::new(),
            order: None
        };
        MAX_UPDATES + 1
    ];
    assert_eq!(
        apply(&mut tree, many),
        Err("an update has at most 1000 operations (at update)".into())
    );
}

#[test]
fn sizes_take_every_form() {
    let tree = layout(
        json!({"type": "spacer", "width": 120.5, "height": "content",
        "min_width": 0, "max_width": 4096, "min_height": 10, "max_height": 10}),
    );
    assert_eq!(
        tree.root.size,
        Size {
            width: Length::Fixed(120.5),
            height: Length::Content,
            min_width: Some(0.0),
            max_width: Some(4096.0),
            min_height: Some(10.0),
            max_height: Some(10.0),
        }
    );
    let tree = layout(json!({"type": "row", "padding": 12}));
    assert!(matches!(&tree.root.kind, Kind::Row { stack, .. }
        if stack.padding == Padding { vertical: 12.0, horizontal: 12.0 }));
}

#[test]
fn since_lies_within_a_hundred_years() {
    let now = now();
    let at = |at: i64| json!({"type": "since", "at": at});
    assert!(parse_layout(&at(now - 3_155_000_000)).is_ok());
    assert!(parse_layout(&at(now + 3_155_000_000)).is_ok());
    assert!(parse_layout(&at(now - 3_156_000_000)).is_err());
    assert!(parse_layout(&at(now + 3_156_000_000)).is_err());
}

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

#[test]
fn ids_are_unique_outside_list_items_and_per_item_inside() {
    // The same id in two items, and an item id equal to one outside: fine (events carry the
    // list and the key).
    let tree = layout(column(vec![
        json!({"type": "button", "id": "ack", "label": "Ack all"}),
        json!({"type": "list", "id": "l", "items": [
            {"key": "a", "node": {"type": "button", "id": "ack", "label": "Ack"}},
            {"key": "b", "node": {"type": "button", "id": "ack", "label": "Ack"},
             "expand": {"type": "input", "id": "note"}}
        ]}),
    ]));
    assert_eq!(
        tree.find("ack").map(|node| node.id.clone()),
        Some(Some("ack".into()))
    );
    // Not found inside list items.
    assert!(tree.find("note").is_none());
    assert_eq!(
        refused(column(vec![
            json!({"type": "button", "id": "ack", "label": "A"}),
            json!({"type": "section", "children": [{"type": "chip", "id": "ack", "label": "B"}]}),
        ])),
        "two elements have the same id (at layout.children[1].children[0].id)"
    );
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

fn alarm(key: &str, text: &str) -> Value {
    json!({"key": key, "node": {"type": "row", "children": [
        {"type": "text", "id": "msg", "text": text},
        {"type": "button", "id": "ack", "label": "Ack"}]}})
}

fn base() -> Layout {
    layout(column(vec![
        json!({"type": "text", "id": "title", "text": "Alarms"}),
        json!({"type": "tile", "id": "count", "label": "Open", "value": 3}),
        json!({"type": "list", "id": "alarms", "items": [
            alarm("a", "db-1 down"),
            {"key": "b", "open": true, "node": {"type": "text", "text": "b"},
             "expand": {"type": "text", "text": "details"}},
            alarm("c", "disk full")
        ]}),
    ]))
}

fn text_of_node(node: &Node) -> String {
    match &node.kind {
        Kind::Text(text) => text.spans.iter().map(|span| span.text.as_str()).collect(),
        Kind::Row { stack, .. } => text_of_node(&stack.children[0]),
        _ => String::new(),
    }
}

#[test]
fn replace_swaps_the_node_with_that_id() {
    let mut tree = base();
    let patches = update(json!([{"replace": {"type": "text", "id": "title", "text": "3 alarms"}}]));
    apply(&mut tree, patches).unwrap();
    assert_eq!(text_of_node(tree.find("title").unwrap()), "3 alarms");
    // Another type is fine.
    let patches = update(json!([{"replace": {"type": "badge", "id": "count", "text": "4"}}]));
    apply(&mut tree, patches).unwrap();
    assert!(matches!(
        tree.find("count").unwrap().kind,
        Kind::Badge { .. }
    ));
}

#[test]
fn upsert_replaces_in_place_and_appends_new_keys() {
    let mut tree = base();
    let patches = update(json!([{"list": "alarms", "upsert": [
        {"key": "b", "node": {"type": "text", "text": "b again"}},
        alarm("d", "new"),
        {"key": "a", "open": false, "node": {"type": "text", "text": "a again"}}
    ]}]));
    apply(&mut tree, patches).unwrap();
    let list = list_of(&tree, "alarms");
    assert_eq!(keys(&list), ["a", "b", "c", "d"]);
    assert_eq!(text_of_node(&list.item("b").unwrap().node), "b again");
    // `b` keeps its open state (the new item does not set one); `a` sets its own.
    assert_eq!(list.item("b").unwrap().open, Some(true));
    assert_eq!(list.item("a").unwrap().open, Some(false));
    assert_eq!(list.item("b").unwrap().expand, None);
    assert_eq!(list.index.len(), 4);
    assert_eq!(list.index["d"], 3);
}

#[test]
fn remove_then_upsert_then_order() {
    let mut tree = base();
    let patches = update(json!([{"list": "alarms",
        "remove": ["a", "zzz"],
        "upsert": [alarm("a", "back"), alarm("e", "new")],
        "order": ["e", "c", "a", "b"]}]));
    apply(&mut tree, patches).unwrap();
    let list = list_of(&tree, "alarms");
    assert_eq!(keys(&list), ["e", "c", "a", "b"]);
    for (at, item) in list.items.iter().enumerate() {
        assert_eq!(list.index[&item.key], at);
    }
    assert_eq!(text_of_node(&list.item("a").unwrap().node), "back");
}

#[test]
fn a_failing_update_leaves_the_tree_as_it_was() {
    let before = base();
    let refusals: Vec<(Value, &str)> = vec![
        (
            json!([{"list": "alarms", "order": ["a", "b"]}]),
            "order names every key of the list exactly once (at update[0].order)",
        ),
        (
            json!([{"list": "alarms", "order": ["a", "b", "x"]}]),
            "order names every key of the list exactly once (at update[0].order)",
        ),
        (
            json!([{"replace": {"type": "text", "id": "title", "text": "ok"}},
                   {"replace": {"type": "text", "id": "nope", "text": "x"}}]),
            "no node outside list items has this id (at update[1].replace.id)",
        ),
        (
            json!([{"replace": {"type": "text", "id": "msg", "text": "inside an item"}}]),
            "no node outside list items has this id (at update[0].replace.id)",
        ),
        (
            json!([{"list": "count", "remove": ["a"]}]),
            "no list has this id (at update[0].list)",
        ),
        (
            json!([{"list": "nope", "remove": ["a"]}]),
            "no list has this id (at update[0].list)",
        ),
        // Checked again on the result: two nodes with one id.
        (
            json!([{"replace": {"type": "row", "id": "title", "children": [
                {"type": "tile", "id": "count", "value": 1}]}}]),
            "two elements have the same id (at update)",
        ),
        // Too deep a tree is refused at the operation that would build it.
        (
            json!([{"replace": {"type": "column", "id": "title",
                "children": [nested(MAX_DEPTH - 1)]}}]),
            "the layout nests deeper than 24 levels (at update[0].replace)",
        ),
        (
            json!([{"replace": {"type": "list", "id": "count"}},
                   {"list": "count", "upsert": [{"key": "x", "node": {"type": "spacer"}}]},
                   {"list": "alarms", "order": ["c"]}]),
            "order names every key of the list exactly once (at update[2].order)",
        ),
    ];
    for (value, expected) in refusals {
        let mut tree = before.clone();
        assert_eq!(
            apply(&mut tree, update(value.clone())),
            Err(expected.into()),
            "{value}"
        );
        assert_eq!(tree, before, "{value}");
    }
}

#[test]
fn update_ops_are_checked_when_read() {
    let cases: Vec<(Value, &str)> = vec![
        (json!({}), "a list was expected (at update)"),
        (
            json!([{"replace": {"type": "text", "text": "x"}}]),
            "the element needs an id (at update[0].replace.id)",
        ),
        (
            json!([{"replace": {"type": "text", "id": "a", "text": "x"}, "list": "l"}]),
            "an operation is either replace or list (at update[0])",
        ),
        (
            json!([{}]),
            "an operation is either replace or list (at update[0])",
        ),
        (
            json!([{"list": 5}]),
            "an id has 1 to 64 letters, digits or -_.: (at update[0].list)",
        ),
        (
            json!([{"list": "l", "upsert": [alarm("a", "x"), alarm("a", "y")]}]),
            "two items have the same key (at update[0].upsert[1].key)",
        ),
        (
            json!([{"list": "l", "order": ["a", "a"]}]),
            "order names every key of the list exactly once (at update[0].order[1])",
        ),
        (
            json!([{"list": "l", "remove": [""]}]),
            "a list item needs a key of 1 to 512 bytes (at update[0].remove[0])",
        ),
        (
            json!([{"list": "l", "upsert": [{"key": "a", "node": {"type": "spacer"}},
                {"key": "b", "node": {"type": "text", "spans": [{"text": "x", "color": "pink"}]}}]}]),
            "an unknown colour (at update[0].upsert[1].node.spans[0].color)",
        ),
        (
            json!([{"list": "l", "upsert": [{"key": "a", "node": {"type": "list", "id": "x"}}]}]),
            "no list, table or form inside a list item (at update[0].upsert[0].node.type)",
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(refused_update(value.clone()), expected, "{value}");
    }
    // Each operation has its own ids: two replaces may name ids the tree has once each.
    assert!(parse_update(&json!([
        {"replace": {"type": "row", "id": "a", "children": [{"type": "text", "id": "x", "text": ""}]}},
        {"replace": {"type": "row", "id": "b", "children": [{"type": "text", "id": "x", "text": ""}]}}
    ]))
    .is_ok());
}

#[test]
fn ids_are_checked_across_the_updated_tree() {
    let mut tree = base();
    // The upserted item's ids are its own: `ack` and `msg` repeat across items.
    apply(
        &mut tree,
        update(json!([{"list": "alarms", "upsert": [alarm("x", "y")]}])),
    )
    .unwrap();
    // Swapping two ids in one update is fine when the result is unique.
    apply(
        &mut tree,
        update(json!([
            {"replace": {"type": "text", "id": "title", "text": "a"}},
            {"replace": {"type": "column", "id": "count", "children": [
                {"type": "text", "id": "sub", "text": "b"}]}}
        ])),
    )
    .unwrap();
    assert!(tree.find("sub").is_some());
}

#[test]
fn limits_hold_after_an_update() {
    // A tree near the node limit: an upsert that grows it past the limit is refused.
    let items: Vec<Value> = (0..MAX_NODES / 2 - 1)
        .map(|key| json!({"key": key, "node": {"type": "spacer"}}))
        .collect();
    let mut tree = layout(json!({"type": "list", "id": "l", "items": items}));
    let before = tree.clone();
    let more: Vec<Value> = (MAX_NODES / 2..=MAX_NODES)
        .map(|key| json!({"key": key, "node": {"type": "spacer"}}))
        .collect();
    assert_eq!(
        apply(&mut tree, update(json!([{"list": "l", "upsert": more}]))),
        Err("the layout has more than 100000 nodes (at update)".into())
    );
    assert_eq!(tree, before);
}

#[test]
fn the_texts_of_a_tree_stay_within_16_mib_after_updates() {
    let big = "x".repeat(ui::MAX_TEXT);
    let items = |from: usize| -> Vec<Value> {
        (from..from + 1000)
            .map(|key| json!({"key": key, "node": {"type": "text", "text": big}}))
            .collect()
    };
    let mut tree = layout(json!({"type": "list", "id": "l"}));
    // Each update fits in an answer; together they would not.
    let mut refused_at = None;
    for round in 0..4 {
        if let Err(error) = apply(
            &mut tree,
            update(json!([{"list": "l", "upsert": items(round * 1000)}])),
        ) {
            assert_eq!(error, format!("{} (at update)", too_heavy()));
            refused_at = Some(round);
            break;
        }
    }
    assert_eq!(refused_at, Some(2));
    assert_eq!(list_of(&tree, "l").items.len(), 2000);
}

// ---------------------------------------------------------------------------
// Answers (ui.rs) and the API gate
// ---------------------------------------------------------------------------

fn answer(value: Value, api: u32) -> Result<ui::Answer, String> {
    parse_answer(value.to_string().as_bytes(), api).map_err(detail)
}

#[test]
fn older_plugins_never_read_layout_or_update() {
    for api in [3, 4] {
        let value = json!({"panel": [{"type": "text", "text": "hi"}],
            "layout": {"type": "nonsense"}, "update": 7});
        let read = answer(value, api).unwrap();
        assert_eq!(read.tree.map(|tree| tree.elements.len()), Some(1));
        assert!(read.layout.is_none());
        let read = answer(json!({"layout": {"type": "text", "text": "x"}}), api).unwrap();
        assert!(read.tree.is_none() && read.layout.is_none());
    }
}

#[test]
fn api_5_answers_carry_one_of_panel_layout_and_update() {
    let read = answer(json!({"panel": [{"type": "text", "text": "hi"}]}), 5).unwrap();
    assert!(read.tree.is_some() && read.layout.is_none());
    let read = answer(json!({"layout": {"type": "text", "text": "hi"}}), 5).unwrap();
    assert!(read.tree.is_none());
    assert!(matches!(read.layout, Some(Change::Full(_))));
    let read = answer(
        json!({"update": [{"list": "l", "remove": ["a"]}],
        "actions": [{"notice": {"text": "ok"}}]}),
        5,
    )
    .unwrap();
    assert!(matches!(read.layout, Some(Change::Update(ref patches)) if patches.len() == 1));
    assert_eq!(read.actions.len(), 1);
    for both in [
        json!({"panel": [], "layout": {"type": "spacer"}}),
        json!({"layout": {"type": "spacer"}, "update": []}),
        json!({"panel": [], "update": []}),
    ] {
        assert_eq!(
            answer(both, 5).err().as_deref(),
            Some("an answer has only one of panel, layout and update (at answer)")
        );
    }
    // `null` counts as left out.
    assert!(answer(json!({"panel": [], "layout": null}), 5).is_ok());
    // A refused layout refuses the answer, with its place.
    assert_eq!(
        answer(json!({"layout": {"type": "row", "spacing": 99}}), 5)
            .err()
            .as_deref(),
        Some("a spacing is 0 to 64 pixels (at layout.spacing)")
    );
    // What the view says about an update while no layout is shown.
    assert_eq!(
        detail(update_without_layout()),
        "update without a layout (at update)"
    );
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[test]
fn events_read_as_the_contract_says() {
    let item = Some(ItemRef {
        list: "alarms".into(),
        key: "a-17".into(),
    });
    let click = LayoutEvent::Click {
        id: "ack".into(),
        item: None,
    };
    assert_eq!(click.to_json(), json!({"event": "click", "id": "ack"}));
    let in_item = LayoutEvent::Click {
        id: "ack".into(),
        item: item.clone(),
    };
    assert_eq!(
        in_item.to_json(),
        json!({"event": "click", "id": "ack", "list": "alarms", "key": "a-17"})
    );
    let remove = LayoutEvent::Remove {
        id: "f-crit".into(),
        item: None,
    };
    assert_eq!(remove.to_json(), json!({"event": "remove", "id": "f-crit"}));
    let change = |value: Value, item: Option<ItemRef>| LayoutEvent::Change {
        id: "q".into(),
        item,
        value,
    };
    assert_eq!(
        change(json!("db"), None).to_json(),
        json!({"event": "change", "id": "q", "value": "db"})
    );
    assert_eq!(
        change(json!({"crit": "on"}), item.clone()).to_json(),
        json!({"event": "change", "id": "q", "value": {"crit": "on"}, "list": "alarms", "key": "a-17"})
    );
    let toggle = |open: bool, item: Option<ItemRef>| LayoutEvent::Toggle {
        id: "alarms".into(),
        item,
        open,
    };
    assert_eq!(
        toggle(true, item.clone()).to_json(),
        json!({"event": "toggle", "id": "alarms", "open": true, "list": "alarms", "key": "a-17"})
    );
    // Started by the user: clicks and removes only.
    assert!(click.user_started() && remove.user_started());
    assert!(!change(json!(""), None).user_started() && !toggle(false, None).user_started());
    // A newer change of the same input (and item) replaces a waiting one; clicks never.
    assert!(change(json!("b"), None).replaces(&change(json!("a"), None)));
    assert!(!change(json!("b"), item.clone()).replaces(&change(json!("a"), None)));
    assert!(toggle(false, item.clone()).replaces(&toggle(true, item.clone())));
    assert!(!toggle(false, None).replaces(&toggle(true, item.clone())));
    assert!(!toggle(false, None).replaces(&change(json!("a"), None)));
    assert!(!click.replaces(&click.clone()));
    // Through ui::Event as the panel sends it.
    let event = ui::Event::Layout(in_item.clone());
    assert_eq!(event.to_json(), in_item.to_json());
    assert!(event.user_started());
}

// ---------------------------------------------------------------------------
// A realistic tree, the SDK, the translations
// ---------------------------------------------------------------------------

/// An alarm sidebar: a toolbar, filter chips, tiles and a list of 600 alarms, each a row with a
/// badge, two text lines, an age and a button, unfolding to details and actions.
pub(super) fn alarm_sidebar(alarms: usize) -> Value {
    let severities = ["critical", "major", "minor", "warning"];
    let colors = ["danger", "orange", "yellow", "info"];
    let items: Vec<Value> = (0..alarms)
        .map(|n| {
            let s = n % 4;
            json!({"key": format!("alarm-{n}"), "color": colors[s], "node": {"type": "row", "children": [
                {"type": "badge", "text": severities[s], "color": colors[s]},
                {"type": "column", "spacing": 2, "width": "fill", "children": [
                    {"type": "text", "wrap": "ellipsis", "spans": [
                        {"text": format!("db-{}.example.com ", n % 40), "bold": true, "mono": true},
                        {"text": "interface eth0 down", "dim": true}]},
                    {"type": "since", "at": 1_767_000_000 - n as i64 * 60, "small": true, "dim": true}
                ]},
                {"type": "button", "id": "ack", "icon": "check", "variant": "ghost"}
            ]}, "expand": {"type": "column", "children": [
                {"type": "text", "text": "Link down since the last poll.\nTicket: OPS-1234", "small": true},
                {"type": "row", "children": [
                    {"type": "button", "id": "ssh", "label": "Open SSH", "icon": "terminal"},
                    {"type": "button", "id": "copy", "label": "Copy", "icon": "copy", "variant": "soft"}
                ]}
            ]}})
        })
        .collect();
    json!({"type": "column", "spacing": 8, "children": [
        {"type": "row", "children": [
            {"type": "input", "id": "q", "placeholder": "Filter", "icon": "search", "width": "fill"},
            {"type": "button", "id": "reload", "icon": "plus", "variant": "ghost"}
        ]},
        {"type": "row", "wrap": true, "children": [
            {"type": "chip", "id": "f-crit", "label": "critical", "color": "danger", "active": true, "removable": true},
            {"type": "chip", "id": "f-add", "label": "add filter", "dashed": true}
        ]},
        {"type": "grid", "columns": 4, "children": [
            {"type": "tile", "id": "t-crit", "label": "Critical", "value": "150", "color": "danger"},
            {"type": "tile", "id": "t-major", "label": "Major", "value": "150", "color": "orange"},
            {"type": "tile", "id": "t-minor", "label": "Minor", "value": "150", "color": "yellow"},
            {"type": "tile", "id": "t-warn", "label": "Warning", "value": "150", "color": "info"}
        ]},
        {"type": "list", "id": "alarms", "item_height": 56, "empty": "No alarms.", "items": items}
    ]})
}

/// 600 alarms: about 430 KiB of JSON and 13 nodes per alarm, far below the limits.
#[test]
fn a_600_alarm_sidebar_parses_well_under_the_limits() {
    let value = alarm_sidebar(600);
    let json = value.to_string();
    eprintln!("600-alarm sidebar: {} bytes of JSON", json.len());
    assert!(json.len() < ui::MAX_ANSWER / 16, "{}", json.len());
    let read = answer(json!({ "layout": value }), 5).unwrap();
    let Some(Change::Full(tree)) = read.layout else {
        panic!("a layout")
    };
    let list = list_of(&tree, "alarms");
    assert_eq!(list.items.len(), 600);
    let mut census = Census::default();
    census_of(&tree.root, 0, None, &mut census).unwrap();
    assert!(census.nodes < MAX_NODES / 10, "{}", census.nodes);
}

#[test]
fn the_sdk_knows_the_limits_of_layouts() {
    use crate::plugin::api::sdk_limits as sdk;
    assert_eq!(sdk::MAX_LAYOUT_NODES, MAX_NODES);
    assert_eq!(sdk::MAX_LAYOUT_ITEMS, MAX_ITEMS);
    assert_eq!(sdk::MAX_LAYOUT_DEPTH, MAX_DEPTH);
    assert_eq!(sdk::MAX_LAYOUT_SPANS, MAX_SPANS);
    assert_eq!(sdk::MAX_LAYOUT_OPTIONS, MAX_OPTIONS);
    assert_eq!(
        (sdk::MIN_SEGMENT_OPTIONS, sdk::MAX_SEGMENT_OPTIONS),
        (*SEGMENT_OPTIONS.start(), *SEGMENT_OPTIONS.end())
    );
    assert_eq!(sdk::MAX_LAYOUT_UPDATES, MAX_UPDATES);
    assert_eq!(sdk::MAX_GRID_COLUMNS, *GRID_COLUMNS.end());
    assert_eq!(sdk::MAX_LAYOUT_PIXELS, MAX_PIXELS as u32);
    assert_eq!(sdk::MAX_LAYOUT_SPACING, MAX_SPACING as u32);
    assert_eq!(sdk::MAX_TEXT_LINES, MAX_LINES);
    assert_eq!(sdk::MAX_DEBOUNCE_MS, MAX_DEBOUNCE_MS);
    assert_eq!(
        (sdk::MIN_ITEM_HEIGHT, sdk::MAX_ITEM_HEIGHT),
        (*ITEM_HEIGHT.start(), *ITEM_HEIGHT.end())
    );
    assert_eq!(
        (sdk::MIN_COLUMN_WIDTH, sdk::MAX_COLUMN_WIDTH),
        (*MIN_COLUMN_WIDTH.start(), *MIN_COLUMN_WIDTH.end())
    );
    assert_eq!(sdk::MAX_LAYOUT_TEXT_BYTES, MAX_TEXT_BYTES);
    assert_eq!(sdk::LAYOUT_PART_WEIGHT, PART_WEIGHT);
    assert_eq!(sdk::MAX_LAYOUT_KEY, ui::MAX_KEY);
    assert_eq!(sdk::MAX_LAYOUT_ID, ui::MAX_ID);
}

#[test]
fn every_message_has_a_german_text() {
    crate::i18n::tests::assert_translated(include_str!("../layout.rs"));
    assert!(crate::i18n::tests::has_german(
        "an answer has only one of panel, layout and update"
    ));
}

/// The fuzz seed is a good layout and a good update to it (so the fuzzer starts from answers
/// that get through, not from refusals).
#[test]
fn the_fuzz_seeds_are_good_answers() {
    let seed: &[u8] = include_bytes!("../../../fuzz/corpus/plugin_layout/alarm-sidebar");
    let at = seed
        .iter()
        .position(|&byte| byte == 0)
        .expect("two answers");
    let first = parse_answer(&seed[..at], 5).map_err(detail).unwrap();
    let Some(Change::Full(mut tree)) = first.layout else {
        panic!("a layout")
    };
    let second = parse_answer(&seed[at + 1..], 5).map_err(detail).unwrap();
    let Some(Change::Update(patches)) = second.layout else {
        panic!("an update")
    };
    apply(&mut tree, patches).unwrap();
    assert_eq!(keys(&list_of(&tree, "alarms"))[..2], ["alarm-9", "alarm-0"]);
    let seed: &[u8] = include_bytes!("../../../fuzz/corpus/plugin_layout/every-node");
    let at = seed
        .iter()
        .position(|&byte| byte == 0)
        .expect("two answers");
    assert!(matches!(
        parse_answer(&seed[..at], 5).map_err(detail).unwrap().layout,
        Some(Change::Full(_))
    ));
}

/// A table or form node's id is the table's or form's own (the view finds them by it).
#[test]
fn tables_and_forms_go_by_the_node_id() {
    let tree = layout(column(vec![
        json!({"type": "table", "id": "t", "columns": [{"id": "c"}]}),
        json!({"type": "form", "id": "f", "fields": []}),
    ]));
    let children = children_of(&tree.root);
    assert!(
        matches!(&children[0].kind, Kind::Table(t) if children[0].id.as_deref() == Some(t.id.as_str()))
    );
    assert!(
        matches!(&children[1].kind, Kind::Form(f) if children[1].id.as_deref() == Some(f.id.as_str()))
    );
    // A node built by hand with another id is refused when the tree is checked.
    let mut tree = layout(json!({"type": "column", "id": "root"}));
    let Kind::Table(table) = children[0].kind.clone() else {
        panic!()
    };
    let wrong = Node {
        id: Some("root".into()),
        size: Size::default(),
        kind: Kind::Table(table),
    };
    assert_eq!(
        apply(&mut tree, vec![Patch::Replace(wrong)]),
        Err("the element needs an id (at update)".into())
    );
}

// ---------------------------------------------------------------------------
// What an update may cost (it runs on the GUI thread) and what a tree may keep
// ---------------------------------------------------------------------------

fn list_passes() -> usize {
    LIST_PASSES.with(std::cell::Cell::get)
}

/// A list of `count` items with keys of 150 bytes (the review's case: well within the limits).
fn long_list(count: usize) -> (Layout, Vec<String>) {
    let keys: Vec<String> = (0..count).map(|key| format!("{key:0>150}")).collect();
    let items: Vec<Value> = keys
        .iter()
        .map(|key| json!({"key": key, "node": {"type": "spacer"}}))
        .collect();
    (
        layout(json!({"type": "list", "id": "l", "items": items})),
        keys,
    )
}

#[test]
fn list_ops_cost_the_size_of_the_op_not_of_the_list() {
    let count = 99_990;
    let (mut tree, names) = long_list(count);
    // 1000 ops that remove a key the list does not have: no pass through the list at all.
    // The pass counts are the check; the CPU time (not the clock, which a loaded machine
    // stretches) only catches a cost that grows past reason.
    let nothing = update(Value::Array(
        (0..MAX_UPDATES)
            .map(|_| json!({"list": "l", "remove": ["nope"]}))
            .collect(),
    ));
    let (passes, started) = (list_passes(), crate::cpu_time::CpuInstant::now());
    apply(&mut tree, nothing).unwrap();
    assert_eq!(list_passes() - passes, 0);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    // 1000 ops that remove a key and add it again: the list is compacted once, at the end.
    let first = &names[0];
    let churn = update(Value::Array(
        (0..MAX_UPDATES)
            .map(|_| json!({"list": "l", "remove": [first], "upsert": [{"key": first, "node": {"type": "spacer"}}]}))
            .collect(),
    ));
    let (passes, started) = (list_passes(), crate::cpu_time::CpuInstant::now());
    apply(&mut tree, churn).unwrap();
    assert_eq!(list_passes() - passes, 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    let list = list_of(&tree, "l");
    assert_eq!(list.items.len(), count);
    assert_eq!(keys(&list).last(), Some(&first.as_str()));
    assert_eq!(list.item(first).map(|item| &item.key), Some(first));
    // An order costs one pass (its own size).
    let mut reversed = names.clone();
    reversed.reverse();
    let passes = list_passes();
    apply(&mut tree, update(json!([{"list": "l", "order": reversed}]))).unwrap();
    assert_eq!(list_passes() - passes, 1);
    assert_eq!(list_of(&tree, "l").items[0].key, names[count - 1]);
}

#[test]
fn the_orders_of_an_update_name_at_most_as_many_keys_as_a_tree_holds() {
    let order = |from: usize, count: usize| -> Value {
        json!({"list": "l", "order": (from..from + count).collect::<Vec<usize>>()})
    };
    assert_eq!(update(json!([order(0, 60_000), order(0, 40_000)])).len(), 2);
    assert_eq!(
        refused_update(json!([order(0, 60_000), order(0, 40_001)])),
        "the orders of an update name more than 100000 keys (at update[1].order)"
    );
}

#[test]
fn removed_items_stay_out_through_later_ops_of_the_same_update() {
    let mut tree = base();
    apply(
        &mut tree,
        update(json!([
            {"list": "alarms", "remove": ["a", "nope"]},
            // `a` is new again: appended; `b` keeps its open state.
            {"list": "alarms", "upsert": [alarm("a", "back"), {"key": "b", "node": {"type": "text", "text": "b2"}}]},
            {"list": "alarms", "remove": ["c"]},
        ])),
    )
    .unwrap();
    let list = list_of(&tree, "alarms");
    assert_eq!(keys(&list), ["b", "a"]);
    assert_eq!(list.item("b").unwrap().open, Some(true));
    assert_eq!(text_of_node(&list.item("a").unwrap().node), "back");
    // An order counts only the items that are left.
    let before = tree.clone();
    assert_eq!(
        apply(
            &mut tree,
            update(json!([
                {"list": "alarms", "remove": ["a"]},
                {"list": "alarms", "order": ["a", "b"]}
            ]))
        ),
        Err("order names every key of the list exactly once (at update[1].order)".into())
    );
    assert_eq!(tree, before);
    apply(
        &mut tree,
        update(json!([
            {"list": "alarms", "remove": ["b"], "upsert": [alarm("c", "c"), alarm("b", "b")]},
            {"list": "alarms", "order": ["b", "a", "c"]}
        ])),
    )
    .unwrap();
    assert_eq!(keys(&list_of(&tree, "alarms")), ["b", "a", "c"]);
}

#[test]
fn an_id_may_stand_twice_while_the_ops_run() {
    let tree = layout(column(vec![
        json!({"type": "column", "id": "a", "children": [{"type": "text", "id": "x", "text": "in a"}]}),
        json!({"type": "column", "id": "b"}),
    ]));
    // `x` moves from `a` to `b`: for one op it stands twice; a replace takes the first one
    // in tree order (as a walk through the tree would).
    let mut moved = tree.clone();
    apply(
        &mut moved,
        update(json!([
            {"replace": {"type": "column", "id": "b", "children": [{"type": "text", "id": "x", "text": "in b"}]}},
            {"replace": {"type": "text", "id": "x", "text": "first"}},
            {"replace": {"type": "column", "id": "a"}},
        ])),
    )
    .unwrap();
    assert_eq!(text_of_node(moved.find("x").unwrap()), "in b");
    assert!(children_of(moved.find("a").unwrap()).is_empty());
    // What stands twice at the end is refused.
    let mut twice = tree.clone();
    assert_eq!(
        apply(
            &mut twice,
            update(
                json!([{"replace": {"type": "column", "id": "b", "children": [{"type": "text", "id": "x", "text": "x"}]}}])
            )
        ),
        Err("two elements have the same id (at update)".into())
    );
    assert_eq!(twice, tree);
    // A node gone with its parent is not found any more.
    let mut gone = tree.clone();
    assert_eq!(
        apply(
            &mut gone,
            update(json!([
                {"replace": {"type": "column", "id": "a"}},
                {"replace": {"type": "text", "id": "x", "text": "x"}}
            ]))
        ),
        Err("no node outside list items has this id (at update[1].replace.id)".into())
    );
    // The root can be replaced, and the new nodes are found by later ops.
    let mut root = layout(json!({"type": "column", "id": "r"}));
    apply(
        &mut root,
        update(json!([
            {"replace": {"type": "row", "id": "r", "children": [{"type": "scroll", "child": {"type": "list", "id": "l"}}]}},
            {"list": "l", "upsert": [alarm("k", "k")]},
        ])),
    )
    .unwrap();
    assert_eq!(keys(&list_of(&root, "l")), ["k"]);
}

fn chain(k: usize) -> Value {
    let mut inner = json!({"type": "column", "id": format!("a{}", k + 1)});
    for _ in 0..22 {
        inner = json!({"type": "column", "children": [inner]});
    }
    json!({"type": "column", "id": format!("a{k}"), "children": [inner]})
}

#[test]
fn replaces_into_replaces_never_build_a_deep_tree() {
    // Each op replaces the deepest node of the one before with a chain of 24 levels. The
    // second op is refused at once, so nothing deep is built (or dropped): this holds on a
    // small thread stack too.
    let mut tree = layout(json!({"type": "column", "id": "a0"}));
    let patches = update(Value::Array(
        (0..MAX_UPDATES)
            .map(|k| json!({"replace": chain(k)}))
            .collect(),
    ));
    let before = tree.clone();
    let result = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let result = apply(&mut tree, patches);
            (result, tree)
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(
        result.0,
        Err("the layout nests deeper than 24 levels (at update[1].replace)".into())
    );
    assert_eq!(result.1, before);
    // The first op alone fits exactly.
    let mut tree = before;
    apply(&mut tree, update(json!([{"replace": chain(0)}]))).unwrap();
    // A list item may not nest past the limit either.
    let mut deep = json!({"type": "list", "id": "l"});
    for _ in 0..22 {
        deep = json!({"type": "column", "children": [deep]});
    }
    let mut tree = layout(deep);
    let mut item = json!({"type": "spacer"});
    apply(
        &mut tree,
        update(json!([{"list": "l", "upsert": [{"key": "k", "node": item}]}])),
    )
    .unwrap();
    item = json!({"type": "column", "children": [item]});
    assert_eq!(
        apply(
            &mut tree,
            update(json!([{"list": "l", "upsert": [{"key": "j", "node": item}]}]))
        ),
        Err("the layout nests deeper than 24 levels (at update[0].upsert[0])".into())
    );
}

/// A form of `fields` labels.
fn labels(id: &str, fields: usize) -> String {
    format!(
        r#"{{"type":"form","id":"{id}","fields":[{}]}}"#,
        vec![r#"{"type":"label"}"#; fields].join(",")
    )
}

#[test]
fn tables_and_forms_weigh_their_parts() {
    let form = |fields: usize| -> usize {
        match &layout(serde_json::from_str(&labels("f", fields)).unwrap())
            .root
            .kind
        {
            Kind::Form(form) => form_weight(form),
            _ => panic!("no form"),
        }
    };
    assert_eq!(form(4) - form(3), PART_WEIGHT);
    let table = |rows: usize| -> usize {
        let rows: Vec<Value> = (0..rows)
            .map(|row| json!({"key": format!("r{row}"), "cells": ["", ""]}))
            .collect();
        let tree = layout(json!({"type": "table", "id": "t",
            "columns": [{"id": "a"}, {"id": "b"}], "rows": rows}));
        match &tree.root.kind {
            Kind::Table(table) => table_weight(table),
            _ => panic!("no table"),
        }
    };
    // A row and its two cells, besides the key and the filter text.
    assert!(table(11) - table(10) >= 3 * PART_WEIGHT);
    assert!(table(0) >= 2 * PART_WEIGHT);
}

#[test]
fn forms_over_the_weight_are_refused_while_they_are_read() {
    // 530 forms of 500 labels: 265,000 fields, one node each form. Before, they weighed about
    // 2 KB; now 64 bytes a field: over 16 MiB at the 525th.
    let forms: Vec<String> = (0..530)
        .map(|form| labels(&format!("f{form}"), 500))
        .collect();
    let tree = format!(r#"{{"type":"column","children":[{}]}}"#, forms.join(","));
    let problem = refused(serde_json::from_str(&tree).unwrap());
    assert_eq!(
        problem,
        format!("{} (at layout.children[524])", too_heavy())
    );
    // The same in an update.
    let ops = format!(
        r#"[{{"replace":{{"type":"column","id":"slot","children":[{}]}}}}]"#,
        forms.join(",")
    );
    assert_eq!(
        refused_update(serde_json::from_str(&ops).unwrap()),
        format!("{} (at update[0].replace.children[524])", too_heavy())
    );
}

#[test]
fn tables_cannot_pile_up_through_updates() {
    // Each update adds a table of 3000 rows of 32 empty cells (about 6.4 MB of weight, 100 KB
    // of nodes before): two fit, the third is refused, the tree stays as it was.
    let table = |round: usize| -> Value {
        let columns: Vec<Value> = (0..32)
            .map(|column| json!({"id": format!("c{column}")}))
            .collect();
        let rows: Vec<Value> = (0..3000)
            .map(|row| json!({"key": format!("r{row}"), "cells": vec![""; 32]}))
            .collect();
        json!({"type": "column", "id": format!("slot{round}"), "children": [
            {"type": "table", "id": format!("t{round}"), "columns": columns, "rows": rows},
            {"type": "column", "id": format!("slot{}", round + 1)}]})
    };
    let mut tree = layout(json!({"type": "column", "id": "slot0"}));
    apply(&mut tree, update(json!([{"replace": table(0)}]))).unwrap();
    apply(&mut tree, update(json!([{"replace": table(1)}]))).unwrap();
    let before = tree.clone();
    assert_eq!(
        apply(&mut tree, update(json!([{"replace": table(2)}]))),
        Err(format!("{} (at update)", too_heavy()))
    );
    assert_eq!(tree, before);
}

#[test]
fn multi_values_are_checked_against_a_set() {
    let options: Vec<Value> = (0..MAX_OPTIONS)
        .map(|option| json!({"value": format!("{option:0>500}")}))
        .collect();
    let values: Vec<String> = (0..MAX_OPTIONS)
        .map(|option| format!("{option:0>500}"))
        .collect();
    let tree = layout(json!({"type": "multi", "id": "m", "options": options, "value": values}));
    assert!(
        matches!(&tree.root.kind, Kind::Multi { value: MultiValue::Set(set), .. } if set.len() == MAX_OPTIONS)
    );
    let mut twice = values.clone();
    twice[MAX_OPTIONS - 1] = twice[0].clone();
    assert_eq!(
        refused(json!({"type": "multi", "id": "m", "options": options, "value": twice})),
        "a value is named twice (at layout.value[999])"
    );
}

/// The worst updates within the limits, timed (`cargo test --release --bin patina layout --
/// --ignored --nocapture`): `apply` runs on the GUI thread.
#[test]
#[ignore = "a timing, run by hand in release"]
fn apply_worst_cases_timed() {
    let time = |name: &str, tree: &mut Layout, patches: Vec<Patch>| {
        let started = std::time::Instant::now();
        let result = apply(tree, patches);
        eprintln!(
            "apply: {name}: {:?} ({:?})",
            started.elapsed(),
            result.err()
        );
    };
    // The largest list, 1000 ops on it.
    let (mut tree, names) = long_list(MAX_ITEMS - 10);
    let nothing = (0..MAX_UPDATES).map(|_| json!({"list": "l", "remove": ["nope"]}));
    time(
        "1000 x remove nothing, 99,990 items",
        &mut tree,
        update(Value::Array(nothing.collect())),
    );
    let churn: Vec<Value> = (0..MAX_UPDATES)
        .map(|op| {
            let some: Vec<&String> = names[op * 90..op * 90 + 90].iter().collect();
            let items: Vec<Value> = some
                .iter()
                .map(|key| json!({"key": key, "node": {"type": "spacer", "width": "fill"}}))
                .collect();
            json!({"list": "l", "remove": some, "upsert": items})
        })
        .collect();
    time(
        "1000 x (remove 90 + upsert 90), 99,990 items",
        &mut tree,
        update(Value::Array(churn)),
    );
    let mut reversed = names.clone();
    reversed.reverse();
    let order = json!([{"list": "l", "order": reversed}]);
    time(
        "an order of 99,990 keys (all one update may name)",
        &mut tree,
        update(order),
    );
    // A tree of 99,990 nodes with ids: 1000 replaces of single nodes, then the whole subtree.
    let nodes = |prefix: &str| -> Vec<Value> {
        (0..99_990)
            .map(|node| json!({"type": "spacer", "id": format!("{prefix}{node}")}))
            .collect()
    };
    let mut tree = layout(json!({"type": "column", "children": [
        {"type": "column", "id": "big", "children": nodes("n")}]}));
    let leaves = (0..MAX_UPDATES)
        .map(|op| json!({"replace": {"type": "separator", "id": format!("n{}", 99_989 - op)}}));
    time(
        "1000 x replace a leaf, 99,990 nodes",
        &mut tree,
        update(Value::Array(leaves.collect())),
    );
    let whole = json!([{"replace": {"type": "column", "id": "big", "children": nodes("m")}}]);
    time(
        "replace a subtree of 99,990 nodes by one as big",
        &mut tree,
        update(whole),
    );
    // A table and forms at the weight limit, replaced.
    let columns: Vec<Value> = (0..32)
        .map(|column| json!({"id": format!("c{column}")}))
        .collect();
    let rows: Vec<Value> = (0..7_000)
        .map(|row| json!({"key": format!("r{row}"), "cells": vec!["x"; 32]}))
        .collect();
    let mut tree =
        layout(json!({"type": "column", "children": [{"type": "column", "id": "slot"}]}));
    let table = json!([{"replace": {"type": "column", "id": "slot", "children": [
        {"type": "table", "id": "t", "columns": columns, "rows": rows}]}}]);
    time(
        "a table of 7000 x 32 cells into the tree",
        &mut tree,
        update(table),
    );
    let small = json!([{"replace": {"type": "column", "id": "slot"}}]);
    time("the table out again", &mut tree, update(small));
}
