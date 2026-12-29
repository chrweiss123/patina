// SPDX-License-Identifier: GPL-3.0-or-later
//! The layout tree of plugin API 5 (`src/plugin/layout.rs`): an answer with a `layout`, then
//! (after a NUL byte, which JSON never holds) an answer with an `update` applied to it.

use std::collections::HashSet;

use crate::plugin::layout::{
    self, Change, Choice, Kind, Layout, Length, MultiValue, Node, Patch, Size,
};
use crate::plugin::ui;

/// What is accepted keeps the limits the view relies on (nodes, items, rows, nesting, spans,
/// options), every id is valid and unique (outside list items, and within each list item),
/// shown texts carry no hidden characters (labels are one line), values name options, list
/// indexes are right; an update that is refused leaves the tree as it was, one that is applied
/// keeps all of this.
pub fn plugin_layout(data: &[u8]) {
    let (first, second) = match data.iter().position(|&byte| byte == 0) {
        Some(at) => (&data[..at], Some(&data[at + 1..])),
        None => (data, None),
    };
    let Ok(answer) = ui::parse_answer(first, 5) else {
        return;
    };
    assert!(answer.tree.is_none() || answer.layout.is_none());
    let mut tree = match answer.layout {
        Some(Change::Full(tree)) => *tree,
        Some(Change::Update(patches)) => {
            check_patches(&patches);
            return;
        }
        None => return,
    };
    check_tree(&tree);
    let Some(second) = second else {
        return;
    };
    let Ok(answer) = ui::parse_answer(second, 5) else {
        return;
    };
    match answer.layout {
        Some(Change::Update(patches)) => {
            check_patches(&patches);
            let before = tree.clone();
            match layout::apply(&mut tree, patches) {
                Ok(()) => check_tree(&tree),
                Err(_) => assert!(tree == before, "a refused update changed the tree"),
            }
        }
        Some(Change::Full(new)) => check_tree(&new),
        None => {}
    }
}

fn check_patches(patches: &[Patch]) {
    assert!(patches.len() <= layout::MAX_UPDATES);
    for patch in patches {
        match patch {
            Patch::Replace(node) => {
                assert!(node.id.is_some());
                let mut census = Census::default();
                node_ok(node, 0, None, &mut census);
            }
            Patch::List {
                id,
                upsert,
                remove,
                order,
            } => {
                assert!(ui::valid_id(id));
                let mut keys = HashSet::new();
                for item in upsert {
                    assert!(keys.insert(item.key.as_str()), "two items with one key");
                    let mut census = Census::default();
                    let mut ids = HashSet::new();
                    key_ok(&item.key);
                    node_ok(&item.node, 1, Some(&mut ids), &mut census);
                    if let Some(expand) = &item.expand {
                        node_ok(expand, 1, Some(&mut ids), &mut census);
                    }
                }
                remove.iter().for_each(|key| key_ok(key));
                if let Some(order) = order {
                    let mut seen = HashSet::new();
                    for key in order {
                        key_ok(key);
                        assert!(seen.insert(key.as_str()), "a key twice in an order");
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct Census<'a> {
    nodes: usize,
    items: usize,
    rows: usize,
    ids: HashSet<&'a str>,
}

fn check_tree(tree: &Layout) {
    let mut census = Census::default();
    node_ok(&tree.root, 0, None, &mut census);
    assert!(census.nodes <= layout::MAX_NODES, "{} nodes", census.nodes);
    assert!(census.items <= layout::MAX_ITEMS, "{} items", census.items);
    assert!(census.rows <= ui::MAX_ROWS, "{} rows", census.rows);
}

/// A text shown on one line: no line break, nothing hidden, not too long.
fn line_ok(text: &str) {
    assert!(
        !text
            .chars()
            .any(|c| c == '\n' || crate::cleantext::is_hidden(c)),
        "{text:?}"
    );
    assert!(text.chars().count() <= ui::MAX_TEXT);
}

/// A text with line breaks (a text node, a span): nothing else hidden.
fn lines_ok(text: &str) {
    assert!(
        !text
            .chars()
            .any(|c| c != '\n' && crate::cleantext::is_hidden(c)),
        "{text:?}"
    );
    assert!(text.chars().count() <= ui::MAX_TEXT);
}

fn key_ok(key: &str) {
    assert!(!key.is_empty() && key.len() <= ui::MAX_KEY);
}

fn size_ok(size: &Size) {
    let pixels = |value: f32| (0.0..=layout::MAX_PIXELS).contains(&value);
    for length in [size.width, size.height] {
        match length {
            Length::Fill(share) => assert!((1..=12).contains(&share)),
            Length::Fixed(value) => assert!(pixels(value)),
            Length::Auto | Length::Content => {}
        }
    }
    for bound in [
        size.min_width,
        size.max_width,
        size.min_height,
        size.max_height,
    ]
    .into_iter()
    .flatten()
    {
        assert!(pixels(bound));
    }
    if let (Some(min), Some(max)) = (size.min_width, size.max_width) {
        assert!(min <= max);
    }
    if let (Some(min), Some(max)) = (size.min_height, size.max_height) {
        assert!(min <= max);
    }
}

fn options_ok(options: &[Choice], census: &mut Census<'_>) {
    census.nodes += options.len();
    assert!(!options.is_empty() && options.len() <= layout::MAX_OPTIONS);
    let mut values = HashSet::new();
    for option in options {
        key_ok(&option.value);
        line_ok(&option.label);
        assert!(
            values.insert(option.value.as_str()),
            "two options, one value"
        );
    }
}

fn named(options: &[Choice], value: &str) -> bool {
    options.iter().any(|option| option.value == value)
}

fn node_ok<'a>(
    node: &'a Node,
    depth: usize,
    mut item: Option<&mut HashSet<&'a str>>,
    census: &mut Census<'a>,
) {
    census.nodes += 1;
    assert!(depth < layout::MAX_DEPTH, "too deep");
    size_ok(&node.size);
    if let Some(id) = &node.id {
        assert!(ui::valid_id(id), "{id:?}");
        let fresh = match item.as_deref_mut() {
            Some(ids) => ids.insert(id),
            None => census.ids.insert(id),
        };
        assert!(fresh, "two nodes with the id {id:?}");
    }
    let spacing = |value: f32| assert!((0.0..=layout::MAX_SPACING).contains(&value));
    let mut children: &'a [Node] = &[];
    match &node.kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => {
            spacing(stack.spacing);
            spacing(stack.padding.vertical);
            spacing(stack.padding.horizontal);
            children = &stack.children;
        }
        Kind::Grid {
            children: own,
            columns,
            min_column_width,
            spacing: gap,
            ..
        } => {
            assert!(layout::GRID_COLUMNS.contains(columns));
            if let Some(width) = min_column_width {
                assert!((40.0..=1200.0).contains(width));
            }
            spacing(*gap);
            children = own;
        }
        Kind::Section {
            title,
            children: own,
            collapsible,
            ..
        } => {
            title.as_deref().map(line_ok);
            assert!(!collapsible || node.id.is_some());
            children = own;
        }
        Kind::Scroll(child) => children = std::slice::from_ref(child.as_ref()),
        Kind::Spacer | Kind::Separator => {}
        Kind::Text(text) => {
            census.nodes += text.spans.len();
            assert!(!text.spans.is_empty() && text.spans.len() <= layout::MAX_SPANS);
            text.spans.iter().for_each(|span| lines_ok(&span.text));
            assert!(
                !(text
                    .spans
                    .iter()
                    .any(|span| span.style.small && span.style.large))
            );
            if let Some(lines) = text.max_lines {
                assert!((1..=layout::MAX_LINES).contains(&lines));
            }
        }
        Kind::Badge { text, .. } => line_ok(text),
        Kind::Chip { label, .. } => {
            assert!(node.id.is_some());
            line_ok(label);
        }
        Kind::Tile { label, value, .. } => {
            line_ok(label);
            line_ok(value);
        }
        Kind::Icon { name, .. } => assert!(layout::ICONS.contains(name)),
        Kind::Button { label, icon, .. } => {
            assert!(node.id.is_some());
            assert!(label.is_some() || icon.is_some());
            label.as_deref().map(line_ok);
            if let Some(icon) = icon {
                assert!(layout::ICONS.contains(icon));
            }
        }
        Kind::Since { prefix, .. } => {
            prefix.as_deref().map(line_ok);
        }
        Kind::Input {
            value,
            placeholder,
            icon,
            debounce_ms,
        } => {
            assert!(node.id.is_some());
            line_ok(value);
            placeholder.as_deref().map(line_ok);
            if let Some(icon) = icon {
                assert!(layout::ICONS.contains(icon));
            }
            assert!(*debounce_ms <= layout::MAX_DEBOUNCE_MS);
        }
        Kind::Select {
            options,
            value,
            placeholder,
        } => {
            assert!(node.id.is_some());
            options_ok(options, census);
            placeholder.as_deref().map(line_ok);
            if let Some(value) = value {
                assert!(named(options, value));
            }
        }
        Kind::Segment { options, value } => {
            assert!(node.id.is_some());
            assert!(layout::SEGMENT_OPTIONS.contains(&options.len()));
            options_ok(options, census);
            if let Some(value) = value {
                assert!(named(options, value));
            }
        }
        Kind::Multi { options, value } => {
            assert!(node.id.is_some());
            options_ok(options, census);
            match value {
                MultiValue::Set(values) => {
                    let mut seen = HashSet::new();
                    for value in values {
                        assert!(named(options, value) && seen.insert(value.as_str()));
                    }
                }
                MultiValue::Tri(states) => {
                    assert!(states.keys().all(|value| named(options, value)))
                }
            }
        }
        Kind::Table(table) => {
            assert!(item.is_none(), "a table in a list item");
            assert_eq!(node.id.as_deref(), Some(table.id.as_str()));
            census.rows += table.rows.len();
            for row in &table.rows {
                assert_eq!(row.cells.len(), table.columns.len());
                row.cells.iter().for_each(|cell| line_ok(&cell.text));
            }
        }
        Kind::Form(form) => {
            assert!(item.is_none(), "a form in a list item");
            assert_eq!(node.id.as_deref(), Some(form.id.as_str()));
        }
        Kind::List(list) => {
            assert!(item.is_none(), "a list in a list item");
            assert!(node.id.is_some());
            census.items += list.items.len();
            assert!(layout::ITEM_HEIGHT.contains(&(list.item_height as u16)));
            spacing(list.spacing);
            list.empty.as_deref().map(line_ok);
            assert_eq!(list.index.len(), list.items.len(), "two items, one key");
            for (at, entry) in list.items.iter().enumerate() {
                key_ok(&entry.key);
                assert_eq!(list.index.get(&entry.key), Some(&at));
                let mut ids = HashSet::new();
                node_ok(&entry.node, depth + 1, Some(&mut ids), census);
                if let Some(expand) = &entry.expand {
                    node_ok(expand, depth + 1, Some(&mut ids), census);
                }
            }
        }
    }
    for child in children {
        node_ok(child, depth + 1, item.as_deref_mut(), census);
    }
}
