// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the plugin UI tree: patches and user state (`state.rs`), events and the view
//! (`view.rs`).

use patina_plugin_host::limits;
use patina_plugin_host::wit::patina::plugin::types as wit;
use wit::Kind as K;

use super::{view, Applied, Pick, Slot, UiMsg, UiState, ViewCtx, MAX_DRAWN_ITEMS, MAX_DRAWN_NODES};
use crate::i18n::{set_language, Lang};
use crate::present_view;

// ---- Builders ----

fn size() -> wit::NodeSize {
    wit::NodeSize {
        width: wit::Length::Auto,
        height: wit::Length::Auto,
        min_width: None,
        max_width: None,
        min_height: None,
        max_height: None,
    }
}

fn node(id: Option<&str>, kind: K, children: &[u32]) -> wit::Node {
    wit::Node {
        id: id.map(str::to_owned),
        size: size(),
        kind,
        children: children.to_vec(),
    }
}

fn stack() -> wit::Stack {
    wit::Stack {
        spacing: 4.0,
        padding: wit::Padding {
            vertical: 2.0,
            horizontal: 2.0,
        },
        align: wit::Align::Start,
        frame: wit::Frame::None,
    }
}

fn col(id: Option<&str>, children: &[u32]) -> wit::Node {
    node(id, K::Column(stack()), children)
}

fn span(text: &str) -> wit::Span {
    wit::Span {
        text: text.to_owned(),
        bold: false,
        dim: false,
        mono: false,
        small: false,
        large: false,
        strike: false,
        color: wit::Color::Default,
    }
}

fn text_kind(text: &str) -> K {
    K::Text(wit::TextNode {
        spans: vec![span(text)],
        wrap: wit::Wrap::Word,
        max_lines: None,
        align: wit::Align::Start,
    })
}

fn txt(id: Option<&str>, text: &str) -> wit::Node {
    node(id, text_kind(text), &[])
}

fn input(id: &str, value: &str) -> wit::Node {
    node(
        Some(id),
        K::Input(wit::Input {
            value: value.to_owned(),
            placeholder: Some("type".to_owned()),
            icon: None,
            debounce_ms: Some(250),
        }),
        &[],
    )
}

fn section(id: &str, open: bool, events: bool, children: &[u32]) -> wit::Node {
    node(
        Some(id),
        K::Section(wit::Section {
            title: Some("Details".to_owned()),
            collapsible: true,
            open,
            toggle_events: events,
        }),
        children,
    )
}

fn choices(values: &[&str]) -> Vec<wit::Choice> {
    values
        .iter()
        .map(|v| wit::Choice {
            value: (*v).to_owned(),
            label: v.to_uppercase(),
            color: None,
        })
        .collect()
}

fn select(id: &str, value: Option<&str>) -> wit::Node {
    node(
        Some(id),
        K::Select(wit::Select {
            options: choices(&["a", "b", "c"]),
            value: value.map(str::to_owned),
            placeholder: Some("pick".to_owned()),
        }),
        &[],
    )
}

fn multi(id: &str, value: wit::MultiValue) -> wit::Node {
    node(
        Some(id),
        K::Multi(wit::Multi {
            options: choices(&["a", "b", "c"]),
            value,
        }),
        &[],
    )
}

fn item(key: &str, node: u32, expand: Option<u32>, open: Option<bool>) -> wit::ListItem {
    wit::ListItem {
        key: key.to_owned(),
        node,
        expand,
        open,
        color: Some(wit::Color::Accent),
    }
}

fn list(id: &str, items: Vec<wit::ListItem>, events: bool) -> wit::Node {
    node(
        Some(id),
        K::KeyedList(wit::ListNode {
            items,
            item_height: Some(40),
            spacing: Some(6.0),
            empty: None,
            toggle_events: events,
        }),
        &[],
    )
}

fn tree(nodes: Vec<wit::Node>, root: u32) -> wit::Tree {
    wit::Tree { nodes, root }
}

fn full(nodes: Vec<wit::Node>) -> wit::TreeChange {
    wit::TreeChange::Full(tree(nodes, 0))
}

fn state_of(nodes: Vec<wit::Node>) -> UiState {
    let mut state = UiState::new();
    assert_eq!(state.apply(full(nodes)), Ok(Applied::Changed));
    state
}

/// The first span's text of a node.
fn text_of(state: &UiState, ix: usize) -> String {
    match &state.node(ix).expect("a node").kind {
        K::Text(t) => t.spans[0].text.clone(),
        other => panic!("not a text: {other:?}"),
    }
}

fn text_by_id(state: &UiState, id: &str) -> String {
    let node = state.find(id).expect("a node with the id");
    match &node.kind {
        K::Text(t) => t.spans[0].text.clone(),
        other => panic!("not a text: {other:?}"),
    }
}

/// The keys of list `id` in order, with the text of each item's node.
fn items_of(state: &UiState, id: &str) -> Vec<(String, String)> {
    state
        .find(id)
        .expect("the list")
        .items
        .iter()
        .map(|i| (i.key.clone(), text_of(state, i.node)))
        .collect()
}

fn slot(id: &str) -> Slot {
    Slot::new(id, None)
}

/// The "deep" text inside the expand of item `c` of `list_tree`.
fn deep() -> Slot {
    Slot::new("deep", Some(("l", "c")))
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

/// A tree with a list `l` of the items a, b and c; `c` has an `expand`.
fn list_tree(events: bool) -> Vec<wit::Node> {
    vec![
        col(None, &[1]),
        list(
            "l",
            vec![
                item("a", 2, None, None),
                item("b", 3, None, None),
                item("c", 4, Some(5), None),
            ],
            events,
        ),
        txt(None, "A"),
        txt(None, "B"),
        txt(None, "C"),
        col(None, &[6]),
        txt(Some("deep"), "C details"),
    ]
}

// ---- Full trees and user state ----

#[test]
fn a_full_tree_replaces_everything_and_keeps_what_the_user_did_in_surviving_nodes() {
    let nodes = |value: &str, with_section: bool| {
        let mut n = vec![col(None, &[1, 2]), input("q", value)];
        if with_section {
            n.push(section("sec", true, false, &[3]));
            n.push(txt(Some("t"), "inside"));
        } else {
            n.push(txt(None, "no section"));
        }
        n
    };
    let mut state = state_of(nodes("", true));
    assert!(state
        .update(&UiMsg::Input {
            slot: slot("q"),
            text: "draft".into(),
            debounce_ms: 250,
        })
        .is_some());
    state.update(&UiMsg::Section {
        slot: slot("sec"),
        open: false,
    });
    assert_eq!(state.typed(&slot("q"), ""), "draft");
    assert!(!state.section_open(&slot("sec"), true));
    assert_eq!(state.remembered(), 2);

    // The same ids again: nothing is forgotten.
    state.apply(full(nodes("", true))).unwrap();
    assert_eq!(state.typed(&slot("q"), ""), "draft");
    assert!(!state.section_open(&slot("sec"), true));

    // The section is gone: its state goes, the draft stays.
    state.apply(full(nodes("", false))).unwrap();
    assert_eq!(state.typed(&slot("q"), ""), "draft");
    assert_eq!(state.remembered(), 1);

    // The input is gone as well.
    state.apply(full(vec![txt(None, "empty")])).unwrap();
    assert_eq!(state.remembered(), 0);
}

#[test]
fn the_plugins_value_wins_when_it_changes() {
    let mut state = state_of(vec![
        col(None, &[1, 2]),
        input("q", "x"),
        select("s", Some("a")),
    ]);
    state.update(&UiMsg::Input {
        slot: slot("q"),
        text: "mine".into(),
        debounce_ms: 0,
    });
    state.update(&UiMsg::Pick {
        slot: slot("s"),
        value: "b".into(),
    });
    let kind = state.find("s").unwrap().kind.clone();
    assert_eq!(state.picked(&slot("s"), &kind), Pick::One(Some("b".into())));

    // The plugin sends the same values: the user's choices stay.
    state
        .apply(full(vec![
            col(None, &[1, 2]),
            input("q", "x"),
            select("s", Some("a")),
        ]))
        .unwrap();
    assert_eq!(state.typed(&slot("q"), "x"), "mine");
    assert_eq!(state.remembered(), 2);

    // The plugin sends other values: they win, the choices are dropped.
    state
        .apply(full(vec![
            col(None, &[1, 2]),
            input("q", "y"),
            select("s", Some("c")),
        ]))
        .unwrap();
    assert_eq!(state.typed(&slot("q"), "y"), "y");
    let kind = state.find("s").unwrap().kind.clone();
    assert_eq!(state.picked(&slot("s"), &kind), Pick::One(Some("c".into())));
    assert_eq!(state.remembered(), 0);
}

#[test]
fn a_draft_of_an_old_value_is_not_shown_for_a_new_one() {
    let mut state = state_of(vec![col(None, &[1]), input("q", "x")]);
    state.update(&UiMsg::Input {
        slot: slot("q"),
        text: "mine".into(),
        debounce_ms: 0,
    });
    assert_eq!(state.typed(&slot("q"), "x"), "mine");
    assert_eq!(state.typed(&slot("q"), "other"), "other");
}

#[test]
fn plugin_text_is_cleaned_but_ids_and_values_are_not() {
    let nodes = vec![
        col(None, &[1, 2]),
        txt(Some("t"), "a\u{202e}b\u{200b}c\u{7}d\ne\tf"),
        node(
            Some("s"),
            K::Select(wit::Select {
                options: vec![wit::Choice {
                    value: "v\u{200b}1".into(),
                    label: "la\u{202e}bel".into(),
                    color: None,
                }],
                value: None,
                placeholder: None,
            }),
            &[],
        ),
    ];
    let state = state_of(nodes);
    assert_eq!(text_by_id(&state, "t"), "abcd\ne f");
    let K::Select(s) = &state.find("s").unwrap().kind else {
        panic!("a select")
    };
    assert_eq!(s.options[0].label, "label");
    assert_eq!(s.options[0].value, "v\u{200b}1");
}

#[test]
fn sections_and_list_items_keep_their_open_state() {
    let mut state = state_of(list_tree(true));
    let c = state.item("l", "c").unwrap().clone();
    assert!(!state.item_open("l", &c));
    let toggle = UiMsg::ItemToggle {
        list: "l".into(),
        key: "c".into(),
        open: true,
    };
    state.update(&toggle);
    assert!(state.item_open("l", &c));
    // An item without expand never opens.
    let a = state.item("l", "a").unwrap().clone();
    state.update(&UiMsg::ItemToggle {
        list: "l".into(),
        key: "a".into(),
        open: true,
    });
    assert!(!state.item_open("l", &a));
    // Another tree with the item: still open; without it: forgotten.
    state.apply(full(list_tree(true))).unwrap();
    assert!(state.item_open("l", &state.item("l", "c").unwrap().clone()));
    let mut nodes = list_tree(true);
    let K::KeyedList(l) = &mut nodes[1].kind else {
        panic!()
    };
    l.items.pop();
    nodes.truncate(4);
    state.apply(full(nodes)).unwrap();
    assert_eq!(state.remembered(), 0);
}

// ---- Patches ----

#[test]
fn a_replace_patch_swaps_the_node_with_the_same_id() {
    let mut state = state_of(vec![
        col(None, &[1, 2]),
        txt(Some("one"), "old one"),
        txt(Some("two"), "old two"),
    ]);
    let before = state.node_count();
    let patch = wit::Patch::Replace(tree(
        vec![col(Some("one"), &[1]), txt(Some("inner"), "new")],
        0,
    ));
    assert_eq!(
        state.apply(wit::TreeChange::Update(vec![patch])),
        Ok(Applied::Changed)
    );
    assert_eq!(state.node_count(), before + 1);
    assert_eq!(text_by_id(&state, "inner"), "new");
    assert_eq!(text_by_id(&state, "two"), "old two");
    assert!(matches!(state.find("one").unwrap().kind, K::Column(_)));

    // Replacing the root works too.
    let patch = wit::Patch::Replace(tree(vec![txt(Some("one"), "x")], 0));
    // "one" is no longer the root: it is replaced where it is.
    state.apply(wit::TreeChange::Update(vec![patch])).unwrap();
    assert_eq!(text_by_id(&state, "one"), "x");
    assert!(state.find("inner").is_none());
    assert_eq!(state.node_count(), before);

    let mut root = state_of(vec![col(Some("r"), &[1]), txt(None, "x")]);
    let patch = wit::Patch::Replace(tree(vec![txt(Some("r"), "root now text")], 0));
    root.apply(wit::TreeChange::Update(vec![patch])).unwrap();
    assert_eq!(text_of(&root, root.root().unwrap()), "root now text");
    assert_eq!(root.node_count(), 1);
}

#[test]
fn bad_replace_patches_are_refused_and_change_nothing() {
    let mut state = state_of(vec![
        col(None, &[1, 2]),
        txt(Some("one"), "old one"),
        txt(Some("two"), "old two"),
    ]);
    let refused = |state: &mut UiState, patch: wit::Patch| {
        let before = state.node_count();
        assert!(state.apply(wit::TreeChange::Update(vec![patch])).is_err());
        assert_eq!(state.node_count(), before);
        assert_eq!(text_by_id(state, "one"), "old one");
        assert_eq!(text_by_id(state, "two"), "old two");
    };
    // No such id; a root without an id; an id that is used elsewhere.
    refused(
        &mut state,
        wit::Patch::Replace(tree(vec![txt(Some("nope"), "x")], 0)),
    );
    refused(
        &mut state,
        wit::Patch::Replace(tree(vec![txt(None, "x")], 0)),
    );
    refused(
        &mut state,
        wit::Patch::Replace(tree(vec![col(Some("one"), &[1]), txt(Some("two"), "x")], 0)),
    );
    // A tree that is no tree.
    refused(
        &mut state,
        wit::Patch::Replace(tree(vec![col(Some("one"), &[7])], 0)),
    );
}

#[test]
fn a_list_update_removes_then_upserts_then_reorders() {
    let mut state = state_of(list_tree(false));
    assert_eq!(state.node_count(), 7);
    let patch = wit::ListPatch {
        id: "l".into(),
        pool: vec![txt(None, "D"), txt(None, "A2")],
        upsert: vec![item("d", 0, None, None), item("a", 1, None, None)],
        remove: vec!["b".into(), "nothing".into()],
        order: Some(vec!["c".into(), "a".into(), "d".into()]),
    };
    assert_eq!(
        state.apply(wit::TreeChange::Update(vec![wit::Patch::ListUpdate(patch)])),
        Ok(Applied::Changed)
    );
    assert_eq!(
        items_of(&state, "l"),
        pairs(&[("c", "C"), ("a", "A2"), ("d", "D")])
    );
    // A and B went, A2 and D came; C's expand is still there.
    assert_eq!(state.node_count(), 7);
    assert!(state.find_slot(&deep()).is_some());

    // Without an order: a known key stays in place, a new one is appended; a key that is
    // removed and upserted again is new.
    let patch = wit::ListPatch {
        id: "l".into(),
        pool: vec![txt(None, "A3"), txt(None, "C2"), txt(None, "E")],
        upsert: vec![
            item("e", 2, None, None),
            item("a", 0, None, None),
            item("c", 1, None, None),
        ],
        remove: vec!["c".into()],
        order: None,
    };
    state
        .apply(wit::TreeChange::Update(vec![wit::Patch::ListUpdate(patch)]))
        .unwrap();
    assert_eq!(
        items_of(&state, "l"),
        pairs(&[("a", "A3"), ("d", "D"), ("e", "E"), ("c", "C2")])
    );
    // C's expand node was freed with the item.
    assert!(state.find_slot(&deep()).is_none());
    assert_eq!(state.node_count(), 7 - 2 + 1);
}

#[test]
fn an_upsert_with_an_open_flag_gives_the_plugin_the_word() {
    let mut state = state_of(list_tree(false));
    state.update(&UiMsg::ItemToggle {
        list: "l".into(),
        key: "c".into(),
        open: true,
    });
    // An upsert without `open` keeps the user's choice ...
    let upsert = |open: Option<bool>| {
        wit::TreeChange::Update(vec![wit::Patch::ListUpdate(wit::ListPatch {
            id: "l".into(),
            pool: vec![txt(None, "C"), col(None, &[2]), txt(None, "again")],
            upsert: vec![item("c", 0, Some(1), open)],
            remove: vec![],
            order: None,
        })])
    };
    state.apply(upsert(None)).unwrap();
    let c = state.item("l", "c").unwrap().clone();
    assert!(state.item_open("l", &c));
    // ... one with `open` resets it.
    state.apply(upsert(Some(false))).unwrap();
    let c = state.item("l", "c").unwrap().clone();
    assert!(!state.item_open("l", &c));
    assert_eq!(state.remembered(), 0);
}

#[test]
fn a_failing_update_leaves_the_tree_as_it_was() {
    let mut state = state_of(list_tree(false));
    let items = items_of(&state, "l");
    let count = state.node_count();
    let ok = wit::Patch::ListUpdate(wit::ListPatch {
        id: "l".into(),
        pool: vec![txt(None, "Z")],
        upsert: vec![item("z", 0, None, None)],
        remove: vec!["a".into()],
        order: None,
    });
    let unknown = wit::Patch::ListUpdate(wit::ListPatch {
        id: "nope".into(),
        pool: vec![],
        upsert: vec![],
        remove: vec![],
        order: None,
    });
    // The first patch works, the second does not: neither counts.
    let err = state
        .apply(wit::TreeChange::Update(vec![ok.clone(), unknown]))
        .unwrap_err();
    assert!(err.starts_with("update[1]"), "{err}");
    assert_eq!(items_of(&state, "l"), items);
    assert_eq!(state.node_count(), count);

    let bad = |patch: wit::ListPatch| {
        let mut s = state_of(list_tree(false));
        let err = s
            .apply(wit::TreeChange::Update(vec![wit::Patch::ListUpdate(patch)]))
            .unwrap_err();
        assert_eq!(items_of(&s, "l"), items);
        assert_eq!(s.node_count(), count);
        err
    };
    let patch = |pool: Vec<wit::Node>,
                 upsert: Vec<wit::ListItem>,
                 remove: Vec<&str>,
                 order: Option<Vec<&str>>| wit::ListPatch {
        id: "l".into(),
        pool,
        upsert,
        remove: remove.into_iter().map(String::from).collect(),
        order: order.map(|o| o.into_iter().map(String::from).collect()),
    };
    // An order that is not exactly the keys.
    assert!(bad(patch(vec![], vec![], vec![], Some(vec!["a", "b"]))).contains("order"));
    assert!(bad(patch(
        vec![],
        vec![],
        vec![],
        Some(vec!["a", "a", "b", "c"])
    ))
    .contains("order"));
    assert!(bad(patch(vec![], vec![], vec!["a"], Some(vec!["a", "b", "c"]))).contains("order"));
    // A pool node that is not used; one that is used twice; an index outside the pool.
    bad(patch(vec![txt(None, "x")], vec![], vec![], None));
    bad(patch(
        vec![txt(None, "x")],
        vec![item("n", 0, Some(0), None)],
        vec![],
        None,
    ));
    bad(patch(vec![], vec![item("n", 3, None, None)], vec![], None));
    // The same key twice; an empty key; a list in a list item.
    bad(patch(
        vec![txt(None, "x"), txt(None, "y")],
        vec![item("n", 0, None, None), item("n", 1, None, None)],
        vec![],
        None,
    ));
    bad(patch(
        vec![txt(None, "x")],
        vec![item("", 0, None, None)],
        vec![],
        None,
    ));
    bad(patch(
        vec![list("inner", vec![], false)],
        vec![item("n", 0, None, None)],
        vec![],
        None,
    ));
    // The id of something that is no list.
    let mut s = state_of(list_tree(false));
    let mut p = patch(vec![], vec![], vec![], None);
    p.id = "deep".into();
    assert!(s
        .apply(wit::TreeChange::Update(vec![wit::Patch::ListUpdate(p)]))
        .is_err());
}

#[test]
fn an_update_before_a_tree_and_an_unchanged_answer() {
    let mut state = UiState::new();
    assert!(state.is_empty());
    assert!(state.apply(wit::TreeChange::Update(vec![])).unwrap() == Applied::Unchanged);
    assert!(state
        .apply(wit::TreeChange::Update(vec![wit::Patch::Replace(tree(
            vec![txt(Some("x"), "y")],
            0
        ))]))
        .is_err());
    assert_eq!(
        state.apply(wit::TreeChange::Unchanged),
        Ok(Applied::Unchanged)
    );
    assert!(!Applied::Unchanged.changed());
    assert!(state.is_empty());
}

// ---- Bad trees ----

#[test]
fn bad_trees_are_refused_and_the_old_tree_stays() {
    let mut state = state_of(vec![col(None, &[1]), txt(Some("keep"), "kept")]);
    let mut refuse = |nodes: Vec<wit::Node>, root: u32, why: &str| {
        let err = state
            .apply(wit::TreeChange::Full(tree(nodes, root)))
            .unwrap_err();
        assert!(err.contains(why), "{err} should name {why:?}");
        assert_eq!(text_by_id(&state, "keep"), "kept");
        assert_eq!(state.node_count(), 2);
    };
    refuse(vec![], 0, "outside");
    refuse(vec![txt(None, "x")], 3, "outside");
    // A child outside the list; a shared child; a cycle; the root as a child.
    refuse(vec![col(None, &[5])], 0, "outside");
    refuse(vec![col(None, &[1, 1]), txt(None, "x")], 0, "two parents");
    refuse(vec![col(None, &[1]), col(None, &[0])], 0, "two parents");
    refuse(vec![col(None, &[1]), col(None, &[1])], 0, "two parents");
    // A node nobody uses.
    refuse(vec![txt(None, "x"), txt(None, "y")], 0, "not part");
    // The same id twice; an id that is too long; an empty id.
    refuse(
        vec![col(None, &[1, 2]), txt(Some("x"), "a"), txt(Some("x"), "b")],
        0,
        "twice",
    );
    refuse(vec![txt(Some(&"i".repeat(65)), "a")], 0, "id");
    refuse(vec![txt(Some(""), "a")], 0, "id");
    // A list in a list item; the same key twice; an empty key.
    refuse(
        vec![
            col(None, &[1]),
            list("l", vec![item("a", 2, None, None)], false),
            list("inner", vec![], false),
        ],
        0,
        "inside a list item",
    );
    refuse(
        vec![
            list(
                "l",
                vec![item("a", 1, None, None), item("a", 2, None, None)],
                false,
            ),
            txt(None, "x"),
            txt(None, "y"),
        ],
        0,
        "twice",
    );
    refuse(
        vec![
            list("l", vec![item("", 1, None, None)], false),
            txt(None, "x"),
        ],
        0,
        "key",
    );
    // The same node as the node and the expand of an item.
    refuse(
        vec![
            list("l", vec![item("a", 1, Some(1), None)], false),
            txt(None, "x"),
        ],
        0,
        "two parents",
    );
}

#[test]
fn the_limits_of_the_host_hold_here_too() {
    let mut state = UiState::new();
    // Too many nodes.
    let mut nodes = vec![col(
        None,
        &(1..=limits::MAX_NODES as u32).collect::<Vec<_>>(),
    )];
    nodes.extend((0..limits::MAX_NODES).map(|_| txt(None, "x")));
    let err = state.apply(full(nodes)).unwrap_err();
    assert!(err.contains("more than"), "{err}");
    assert!(state.is_empty());

    // 24 levels are allowed, 25 are not.
    let chain = |levels: usize| -> Vec<wit::Node> {
        (0..levels)
            .map(|i| {
                if i + 1 < levels {
                    col(None, &[i as u32 + 1])
                } else {
                    txt(None, "leaf")
                }
            })
            .collect()
    };
    assert!(state.apply(full(chain(limits::MAX_DEPTH))).is_ok());
    let err = state.apply(full(chain(limits::MAX_DEPTH + 1))).unwrap_err();
    assert!(err.contains("deeper"), "{err}");
    assert_eq!(state.node_count(), limits::MAX_DEPTH);

    // Too many items in all lists.
    let mut nodes = vec![col(None, &[1]), list("l", vec![], false)];
    let K::KeyedList(l) = &mut nodes[1].kind else {
        panic!()
    };
    l.items = (0..=limits::MAX_ITEMS)
        .map(|i| item(&i.to_string(), 2, None, None))
        .collect();
    nodes.push(txt(None, "x"));
    assert!(state.apply(full(nodes)).is_err());
    assert_eq!(state.node_count(), limits::MAX_DEPTH);

    // Too many operations in one update.
    let patches = (0..=limits::MAX_PATCHES)
        .map(|_| wit::Patch::Replace(tree(vec![txt(Some("x"), "y")], 0)))
        .collect();
    assert!(state.apply(wit::TreeChange::Update(patches)).is_err());
}

#[test]
fn replacing_cannot_grow_the_tree_past_the_limit() {
    // A tree of MAX_NODES nodes; a replacement that adds one would pass the limit.
    let mut nodes = vec![col(
        None,
        &(1..limits::MAX_NODES as u32).collect::<Vec<_>>(),
    )];
    nodes.extend((1..limits::MAX_NODES).map(|i| {
        if i == 1 {
            txt(Some("t"), "x")
        } else {
            txt(None, "x")
        }
    }));
    let mut state = state_of(nodes);
    assert_eq!(state.node_count(), limits::MAX_NODES);
    let grow = wit::Patch::Replace(tree(vec![col(Some("t"), &[1]), txt(None, "a")], 0));
    assert!(state.apply(wit::TreeChange::Update(vec![grow])).is_err());
    assert_eq!(state.node_count(), limits::MAX_NODES);
    let same = wit::Patch::Replace(tree(vec![txt(Some("t"), "same size")], 0));
    assert!(state.apply(wit::TreeChange::Update(vec![same])).is_ok());
}

#[test]
fn the_age_ticks_at_the_rate_of_the_newest_since() {
    let since = |at: i64| {
        node(
            None,
            K::Since(wit::Since {
                at,
                prefix: None,
                bold: false,
                dim: false,
                small: false,
                color: wit::Color::Default,
            }),
            &[],
        )
    };
    let state = state_of(vec![col(None, &[1, 2]), since(1000), since(900)]);
    assert_eq!(
        state.tick_every(1030),
        Some(std::time::Duration::from_secs(1))
    );
    assert_eq!(
        state.tick_every(1100),
        Some(std::time::Duration::from_secs(30))
    );
    assert_eq!(state_of(vec![txt(None, "x")]).tick_every(0), None);
}

// ---- Multi values ----

#[test]
fn a_multi_cycles_and_is_sent_as_json() {
    use super::state::{multi_cycle, multi_json, multi_state};
    let options = choices(&["a", "b", "c"]);
    let none = wit::MultiValue::Chosen(vec![]);
    let b = multi_cycle(&none, &options, "b");
    assert_eq!(b, wit::MultiValue::Chosen(vec!["b".into()]));
    let ab = multi_cycle(&b, &options, "a");
    // The order of the options, not of the clicks.
    assert_eq!(ab, wit::MultiValue::Chosen(vec!["a".into(), "b".into()]));
    assert_eq!(multi_cycle(&ab, &options, "a"), b);
    assert_eq!(multi_json(&ab), r#"["a","b"]"#);

    let tri = wit::MultiValue::Tri(vec![]);
    let on = multi_cycle(&tri, &options, "c");
    assert_eq!(on, wit::MultiValue::Tri(vec![("c".into(), true)]));
    let off = multi_cycle(&on, &options, "c");
    assert_eq!(off, wit::MultiValue::Tri(vec![("c".into(), false)]));
    assert_eq!(multi_state(&off, "c"), Some(false));
    assert_eq!(multi_cycle(&off, &options, "c"), tri);
    let both = multi_cycle(&on, &options, "a");
    assert_eq!(multi_json(&both), r#"{"a":"on","c":"on"}"#);
}

#[test]
fn a_multi_keeps_the_users_value_until_the_plugin_changes_it() {
    let mut state = state_of(vec![
        col(None, &[1]),
        multi("m", wit::MultiValue::Chosen(vec!["a".into()])),
    ]);
    let event = state.update(&UiMsg::Multi {
        slot: slot("m"),
        value: wit::MultiValue::Chosen(vec!["a".into(), "b".into()]),
    });
    let Some(wit::UiEvent::Change(c)) = event else {
        panic!("a change event")
    };
    assert_eq!(c.value, r#"["a","b"]"#);
    let kind = state.find("m").unwrap().kind.clone();
    assert_eq!(
        state.picked(&slot("m"), &kind),
        Pick::Many(wit::MultiValue::Chosen(vec!["a".into(), "b".into()]))
    );
    state
        .apply(full(vec![
            col(None, &[1]),
            multi("m", wit::MultiValue::Chosen(vec!["c".into()])),
        ]))
        .unwrap();
    let kind = state.find("m").unwrap().kind.clone();
    assert_eq!(
        state.picked(&slot("m"), &kind),
        Pick::Many(wit::MultiValue::Chosen(vec!["c".into()]))
    );
}

// ---- Events ----

fn button(id: &str) -> wit::Node {
    node(
        Some(id),
        K::Button(wit::Button {
            label: Some("Go".into()),
            icon: None,
            style: wit::ButtonStyle::Primary,
            look: wit::ButtonLook::Solid,
        }),
        &[],
    )
}

fn chip(id: &str) -> wit::Node {
    node(
        Some(id),
        K::Chip(wit::Chip {
            label: "tag".into(),
            color: wit::Color::Info,
            active: false,
            dashed: false,
            removable: true,
        }),
        &[],
    )
}

fn target(id: &str, item: Option<(&str, &str)>) -> wit::UiTarget {
    Slot::new(id, item).target()
}

#[test]
fn every_interaction_becomes_the_right_event() {
    let state = state_of(vec![
        col(None, &[1, 2, 3, 4, 5, 6]),
        button("go"),
        chip("tag"),
        input("q", ""),
        select("s", None),
        section("sec", true, true, &[]),
        list(
            "l",
            vec![item("k", 7, Some(8), None), item("plain", 9, None, None)],
            true,
        ),
        col(None, &[10]),
        txt(None, "details"),
        txt(None, "plain"),
        button("inner"),
    ]);
    assert_eq!(
        UiMsg::Click(slot("go")).to_event(&state),
        Some(wit::UiEvent::Click(target("go", None)))
    );
    assert_eq!(
        UiMsg::Remove(slot("tag")).to_event(&state),
        Some(wit::UiEvent::Remove(target("tag", None)))
    );
    assert_eq!(
        UiMsg::Input {
            slot: slot("q"),
            text: "abc".into(),
            debounce_ms: 250,
        }
        .to_event(&state),
        Some(wit::UiEvent::Change(wit::UiChange {
            target: target("q", None),
            value: "abc".into(),
        }))
    );
    assert_eq!(
        UiMsg::Pick {
            slot: slot("s"),
            value: "b".into(),
        }
        .to_event(&state),
        Some(wit::UiEvent::Change(wit::UiChange {
            target: target("s", None),
            value: "b".into(),
        }))
    );
    assert_eq!(
        UiMsg::Section {
            slot: slot("sec"),
            open: false,
        }
        .to_event(&state),
        Some(wit::UiEvent::Toggle(wit::UiToggle {
            target: target("sec", None),
            open: false,
        }))
    );
    // From list items: the item is named.
    let in_item = Slot::new("inner", Some(("l", "k")));
    assert_eq!(
        UiMsg::Click(in_item.clone()).to_event(&state),
        Some(wit::UiEvent::Click(target("inner", Some(("l", "k")))))
    );
    assert_eq!(
        UiMsg::Click(Slot::new("inner", Some(("l", "plain")))).to_event(&state),
        None,
        "the node is not in that item"
    );
    assert_eq!(UiMsg::Click(slot("inner")).to_event(&state), None);
    assert_eq!(
        UiMsg::ItemClick {
            list: "l".into(),
            key: "plain".into(),
        }
        .to_event(&state),
        Some(wit::UiEvent::Click(target("l", Some(("l", "plain")))))
    );
    assert_eq!(
        UiMsg::ItemToggle {
            list: "l".into(),
            key: "k".into(),
            open: true,
        }
        .to_event(&state),
        Some(wit::UiEvent::Toggle(wit::UiToggle {
            target: target("l", Some(("l", "k"))),
            open: true,
        }))
    );
    // A node that is gone, an item that is gone.
    assert_eq!(UiMsg::Click(slot("zzz")).to_event(&state), None);
    assert_eq!(
        UiMsg::ItemClick {
            list: "l".into(),
            key: "zzz".into(),
        }
        .to_event(&state),
        None
    );
}

#[test]
fn events_from_inside_a_list_item_carry_the_item() {
    let state = state_of(vec![
        col(None, &[1]),
        list("l", vec![item("k", 2, None, None)], false),
        col(None, &[3, 4]),
        button("act"),
        input("edit", ""),
    ]);
    let slot = Slot::new("act", Some(("l", "k")));
    assert_eq!(
        UiMsg::Click(slot.clone()).to_event(&state),
        Some(wit::UiEvent::Click(wit::UiTarget {
            id: "act".into(),
            item: Some(wit::ItemRef {
                list_id: "l".into(),
                key: "k".into(),
            }),
        }))
    );
    // The same id outside the item is not that node.
    assert_eq!(
        UiMsg::Click(super::Slot::new("act", None)).to_event(&state),
        None
    );
    let Some(wit::UiEvent::Change(c)) = (UiMsg::Input {
        slot: Slot::new("edit", Some(("l", "k"))),
        text: "t".into(),
        debounce_ms: 0,
    })
    .to_event(&state) else {
        panic!("a change")
    };
    assert_eq!(c.target.item.as_ref().map(|i| i.key.as_str()), Some("k"));
}

#[test]
fn local_toggles_send_nothing_but_are_remembered() {
    let mut state = state_of(vec![col(None, &[1]), section("sec", false, false, &[])]);
    let msg = UiMsg::Section {
        slot: slot("sec"),
        open: true,
    };
    assert_eq!(state.update(&msg), None);
    assert!(state.section_open(&slot("sec"), false));
    let mut lists = state_of(list_tree(false));
    let msg = UiMsg::ItemToggle {
        list: "l".into(),
        key: "c".into(),
        open: true,
    };
    assert_eq!(lists.update(&msg), None);
    let c = lists.item("l", "c").unwrap().clone();
    assert!(lists.item_open("l", &c));
}

#[test]
fn a_typed_text_is_cut_and_the_debounce_is_capped() {
    let state = state_of(vec![col(None, &[1]), input("q", "")]);
    let long = "é".repeat(limits::MAX_INPUT_VALUE);
    let msg = UiMsg::Input {
        slot: slot("q"),
        text: long,
        debounce_ms: 99_999,
    };
    let Some(wit::UiEvent::Change(c)) = msg.to_event(&state) else {
        panic!("a change")
    };
    assert!(c.value.len() <= limits::MAX_INPUT_VALUE);
    assert_eq!(msg.debounce_ms(), Some(5000));
    assert_eq!(UiMsg::Click(slot("q")).debounce_ms(), None);
}

// ---- The view ----

fn ctx() -> ViewCtx {
    ViewCtx::new(420.0, 700.0, 1_800_000_000)
}

/// A tree with every kind of the WIT file, in many styles.
fn everything() -> Vec<wit::Node> {
    use wit::Color as C;
    let colors = [
        C::Default,
        C::Dim,
        C::Accent,
        C::Success,
        C::Warning,
        C::Danger,
        C::Info,
        C::Yellow,
        C::Orange,
        C::Purple,
    ];
    let mut nodes: Vec<wit::Node> = Vec::new();
    let mut add = |n: wit::Node| -> u32 {
        nodes.push(n);
        nodes.len() as u32 - 1
    };
    let root = add(col(Some("root"), &[]));
    let mut kids: Vec<u32> = Vec::new();
    // Texts in every colour and style, with every wrap.
    let spans: Vec<wit::Span> = colors
        .iter()
        .enumerate()
        .map(|(i, c)| wit::Span {
            text: format!("span {i} "),
            bold: i % 2 == 0,
            dim: i % 3 == 0,
            mono: i % 4 == 0,
            small: i % 5 == 0,
            large: i == 7,
            strike: i % 6 == 0,
            color: *c,
        })
        .collect();
    for (wrap, lines, align) in [
        (wit::Wrap::Word, None, wit::Align::Start),
        (wit::Wrap::None, None, wit::Align::Center),
        (wit::Wrap::Ellipsis, None, wit::Align::End),
        (wit::Wrap::Word, Some(2), wit::Align::Start),
    ] {
        kids.push(add(node(
            None,
            K::Text(wit::TextNode {
                spans: spans.clone(),
                wrap,
                max_lines: lines,
                align,
            }),
            &[],
        )));
    }
    // Row of small things (wrapping), badges and chips in every colour.
    let mut small = Vec::new();
    for c in colors {
        small.push(add(node(
            None,
            K::Badge(wit::Badge {
                text: format!("{c:?}"),
                color: c,
            }),
            &[],
        )));
        small.push(add(node(
            Some(&format!("chip-{c:?}")),
            K::Chip(wit::Chip {
                label: "chip".into(),
                color: c,
                active: c == C::Accent,
                dashed: c == C::Dim,
                removable: c != C::Default,
            }),
            &[],
        )));
        small.push(add(node(
            Some(&format!("tile-{c:?}")),
            K::Tile(wit::Tile {
                label: "label".into(),
                value: "42".into(),
                color: c,
                active: c == C::Success,
                dim: c == C::Dim,
            }),
            &[],
        )));
    }
    for name in patina_plugin_host::check::ICONS.iter().copied() {
        for icon_size in [
            wit::IconSize::Small,
            wit::IconSize::Normal,
            wit::IconSize::Large,
        ] {
            small.push(add(node(
                None,
                K::Icon(wit::Icon {
                    name: name.into(),
                    color: C::Accent,
                    size: icon_size,
                }),
                &[],
            )));
        }
    }
    kids.push(add(node(
        None,
        K::Row(wit::Row {
            stack: stack(),
            wrap: true,
        }),
        &small,
    )));
    // Buttons: every style and look, with and without label and icon.
    let mut buttons = Vec::new();
    for style in [
        wit::ButtonStyle::Secondary,
        wit::ButtonStyle::Primary,
        wit::ButtonStyle::Danger,
    ] {
        for look in [
            wit::ButtonLook::Solid,
            wit::ButtonLook::Soft,
            wit::ButtonLook::Ghost,
        ] {
            buttons.push(add(node(
                Some(&format!("b-{style:?}-{look:?}")),
                K::Button(wit::Button {
                    label: Some("Go".into()),
                    icon: Some("check".into()),
                    style,
                    look,
                }),
                &[],
            )));
        }
    }
    buttons.push(add(node(
        Some("icon-only"),
        K::Button(wit::Button {
            label: None,
            icon: Some("gear".into()),
            style: wit::ButtonStyle::Secondary,
            look: wit::ButtonLook::Ghost,
        }),
        &[],
    )));
    kids.push(add(node(
        None,
        K::Row(wit::Row {
            stack: wit::Stack {
                frame: wit::Frame::Card,
                ..stack()
            },
            wrap: false,
        }),
        &buttons,
    )));
    // A grid with a minimum width, one without; frames.
    let cells: Vec<u32> = (0..5)
        .map(|i| add(txt(None, &format!("cell {i}"))))
        .collect();
    kids.push(add(node(
        None,
        K::Grid(wit::Grid {
            columns: 3,
            min_column_width: Some(80),
            spacing: 4.0,
            frame: wit::Frame::Inset,
        }),
        &cells,
    )));
    let cells: Vec<u32> = (0..4)
        .map(|i| add(txt(None, &format!("fixed {i}"))))
        .collect();
    kids.push(add(node(
        None,
        K::Grid(wit::Grid {
            columns: 2,
            min_column_width: None,
            spacing: 4.0,
            frame: wit::Frame::Card,
        }),
        &cells,
    )));
    // Section with spacer, separator and since; a scroll.
    let since = add(node(
        Some("age"),
        K::Since(wit::Since {
            at: 1_799_999_000,
            prefix: Some("updated ".into()),
            bold: true,
            dim: true,
            small: true,
            color: C::Warning,
        }),
        &[],
    ));
    let spacer = add(node(None, K::Spacer, &[]));
    let rule = add(node(None, K::Separator, &[]));
    let inner = add(txt(Some("in-section"), "in the section"));
    kids.push(add(section(
        "sec",
        true,
        true,
        &[since, spacer, rule, inner],
    )));
    let scrolled = add(txt(None, &"long ".repeat(200)));
    kids.push(add(node(Some("scr"), K::Scroll, &[scrolled])));
    // Inputs.
    kids.push(add(input("q", "typed")));
    kids.push(add(node(
        Some("q2"),
        K::Input(wit::Input {
            value: String::new(),
            placeholder: Some("search".into()),
            icon: Some("search".into()),
            debounce_ms: None,
        }),
        &[],
    )));
    kids.push(add(select("sel", Some("b"))));
    kids.push(add(select("sel2", None)));
    kids.push(add(multi("m1", wit::MultiValue::Chosen(vec!["a".into()]))));
    kids.push(add(multi(
        "m2",
        wit::MultiValue::Tri(vec![("a".into(), true), ("b".into(), false)]),
    )));
    kids.push(add(node(
        Some("seg"),
        K::Segment(wit::Segment {
            options: choices(&["a", "b", "c"]),
            value: Some("a".into()),
        }),
        &[],
    )));
    // A list with items of every shape and one without items.
    let (n1, n2, n3, x3) = (
        add(txt(None, "plain")),
        add(txt(None, "with details")),
        add(button("in-item")),
        add(txt(Some("detail"), "details")),
    );
    let details = add(col(None, &[x3]));
    kids.push(add(list(
        "items",
        vec![
            item("one", n1, None, None),
            item("two", n2, Some(details), Some(true)),
            wit::ListItem {
                color: None,
                ..item("three", n3, None, None)
            },
        ],
        true,
    )));
    kids.push(add(list("none", vec![], false)));
    // Sizes of every sort.
    for (w, h) in [
        (wit::Length::Fixed(120.0), wit::Length::Fixed(30.0)),
        (wit::Length::Fill(3), wit::Length::Content),
        (wit::Length::Content, wit::Length::Fill(2)),
        (wit::Length::Fixed(4096.0), wit::Length::Fixed(0.0)),
    ] {
        let mut n = txt(None, "sized");
        n.size = wit::NodeSize {
            width: w,
            height: h,
            min_width: Some(50.0),
            max_width: Some(200.0),
            min_height: Some(10.0),
            max_height: Some(300.0),
        };
        kids.push(add(n));
    }
    nodes[root as usize].children = kids;
    nodes
}

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        set_language(Lang::En);
        crate::colors::set_scheme(crate::colors::Scheme::PatinaDark);
    }
}

#[test]
fn the_everything_tree_is_valid_for_the_host_too() {
    let tree = tree(everything(), 0);
    patina_plugin_host::check::check_tree(&tree).expect("a tree the host accepts");
}

#[test]
fn the_view_builds_every_kind_in_both_languages_and_every_scheme() {
    let _reset = Reset;
    let mut state = state_of(everything());
    // Some user state too: an open section, a draft, a pick.
    state.update(&UiMsg::Section {
        slot: slot("sec"),
        open: false,
    });
    state.update(&UiMsg::Input {
        slot: slot("q"),
        text: "my draft".into(),
        debounce_ms: 0,
    });
    for lang in [Lang::En, Lang::De] {
        set_language(lang);
        for scheme in crate::schemes::BUILT_IN {
            crate::colors::set_scheme(scheme);
            for mode in [patina_tokens::Mode::Dark, patina_tokens::Mode::Light] {
                let ctx = ViewCtx {
                    tokens: crate::tokens_iced::for_mode(mode),
                    lang,
                    ..ctx()
                };
                let _: iced::Element<'_, UiMsg> = view(&state, &ctx);
            }
        }
    }
    // Nothing yet, and a view of odd sizes.
    let _: iced::Element<'_, UiMsg> = view(&UiState::new(), &ctx());
    for width in [0.0, f32::NAN, f32::INFINITY, -4.0, 1e9] {
        let _: iced::Element<'_, UiMsg> = view(&state, &ViewCtx::new(width, width, i64::MIN));
    }
}

/// Lays out and draws `element` in `size` on a renderer without a GPU: nothing may panic.
fn lay_out_and_draw(mut element: iced::Element<'_, UiMsg>, size: iced::Size) -> iced::Size {
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::{Headless, Style};
    use iced::advanced::widget::Tree;
    use iced::advanced::Renderer as _;
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let node =
        element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(iced::Size::ZERO, size));
    let layout = iced::advanced::Layout::new(&node);
    let bounds = iced::Rectangle::with_size(size);
    renderer.reset(bounds);
    let theme = iced::Theme::Dark;
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &Style {
            text_color: theme.palette().text,
        },
        layout,
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    node.size()
}

/// The width of every node of `element` that has children, laid out in `size`.
fn widths_with_children(mut element: iced::Element<'_, UiMsg>, size: iced::Size) -> Vec<f32> {
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::Tree;
    fn walk(layout: iced::advanced::Layout<'_>, out: &mut Vec<f32>) {
        if layout.children().next().is_some() {
            out.push(layout.bounds().width);
        }
        for child in layout.children() {
            walk(child, out);
        }
    }
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let node =
        element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(iced::Size::ZERO, size));
    let mut out = Vec::new();
    walk(iced::advanced::Layout::new(&node), &mut out);
    out
}

#[test]
fn a_badge_in_a_grid_cell_keeps_the_width_of_its_text() {
    let _reset = Reset;
    let badge = node(
        None,
        K::Badge(wit::Badge {
            text: "OK".into(),
            color: wit::Color::Success,
        }),
        &[],
    );
    let grid = node(
        None,
        K::Grid(wit::Grid {
            columns: 2,
            min_column_width: None,
            spacing: 0.0,
            frame: wit::Frame::None,
        }),
        &[2, 3],
    );
    let state = state_of(vec![col(None, &[1]), grid, badge, txt(None, "next")]);
    let widths = widths_with_children(view(&state, &ctx()), iced::Size::new(400.0, 300.0));
    // The badge is a node with a child (its text) that is far narrower than a column of 200.
    assert!(
        widths.iter().any(|w| (20.0..100.0).contains(w)),
        "no compact badge: {widths:?}"
    );
}

#[test]
fn the_everything_tree_lays_out_and_draws() {
    let _reset = Reset;
    let state = state_of(everything());
    for lang in [Lang::En, Lang::De] {
        set_language(lang);
        for width in [260.0, 420.0, 900.0] {
            let size = iced::Size::new(width, 700.0);
            let ctx = ViewCtx::new(width, 700.0, 1_800_000_000);
            let used = lay_out_and_draw(view(&state, &ctx), size);
            assert!(used.width.is_finite() && used.height.is_finite());
            assert!(used.width <= width + 0.5, "{} wide in {width}", used.width);
        }
    }
}

fn recorded(state: &UiState, lang: Lang) -> Vec<String> {
    set_language(lang);
    present_view::start_recording();
    let _: iced::Element<'_, UiMsg> = view(state, &ctx());
    present_view::take_shown()
}

#[test]
fn a_list_draws_at_most_200_items_and_says_how_many_are_left() {
    let _reset = Reset;
    let count = MAX_DRAWN_ITEMS + 57;
    let mut nodes = vec![col(None, &[1]), list("l", vec![], false)];
    let K::KeyedList(l) = &mut nodes[1].kind else {
        panic!()
    };
    l.items = (0..count)
        .map(|i| item(&format!("k{i}"), 2 + i as u32, None, None))
        .collect();
    nodes.extend((0..count).map(|i| txt(None, &format!("item number {i}"))));
    let state = state_of(nodes);
    assert_eq!(state.node_count(), count + 2);

    let shown = recorded(&state, Lang::En);
    let items = shown
        .iter()
        .filter(|t| t.starts_with("item number"))
        .count();
    assert_eq!(items, MAX_DRAWN_ITEMS);
    assert!(shown.contains(&format!("item number {}", MAX_DRAWN_ITEMS - 1)));
    assert!(!shown.contains(&format!("item number {MAX_DRAWN_ITEMS}")));
    assert!(shown.contains(&"57 more".to_owned()), "{:?}", shown.last());
    assert!(recorded(&state, Lang::De).contains(&"57 weitere".to_owned()));

    // Exactly 200: no row.
    let mut exact = state_of(vec![col(None, &[1]), list("l", vec![], false)]);
    let mut nodes = vec![col(None, &[1]), list("l", vec![], false)];
    let K::KeyedList(l) = &mut nodes[1].kind else {
        panic!()
    };
    l.items = (0..MAX_DRAWN_ITEMS)
        .map(|i| item(&format!("k{i}"), 2 + i as u32, None, None))
        .collect();
    nodes.extend((0..MAX_DRAWN_ITEMS).map(|i| txt(None, &format!("item number {i}"))));
    exact.apply(full(nodes)).unwrap();
    assert!(!recorded(&exact, Lang::En)
        .iter()
        .any(|t| t.ends_with(" more")));
}

#[test]
fn a_view_builds_at_most_so_many_nodes() {
    let _reset = Reset;
    let total = MAX_DRAWN_NODES + 500;
    let mut nodes = vec![col(None, &(1..=total as u32).collect::<Vec<_>>())];
    nodes.extend((0..total).map(|i| txt(None, &format!("line {i}"))));
    let state = state_of(nodes);
    let shown = recorded(&state, Lang::En);
    let lines = shown.iter().filter(|t| t.starts_with("line ")).count();
    // The column is the first node built.
    assert_eq!(lines, MAX_DRAWN_NODES - 1);
    assert_eq!(shown.last().map(String::as_str), Some("…"));
}

#[test]
fn texts_pass_through_presentation_mode() {
    let _reset = Reset;
    let masker = crate::present::Masker::new(
        &crate::modules::case::evidence::redact::Category::ALL,
        &[],
        vec![],
        vec![],
    );
    present_view::set(Some(std::rc::Rc::new(masker)));
    let state = state_of(vec![
        col(None, &[1, 2, 3]),
        txt(None, "ping 10.1.2.3 now"),
        input("q", "10.9.8.7"),
        node(
            None,
            K::Badge(wit::Badge {
                text: "10.4.4.4".into(),
                color: wit::Color::Info,
            }),
            &[],
        ),
    ]);
    present_view::start_recording();
    let _: iced::Element<'_, UiMsg> = view(&state, &ctx());
    let shown = present_view::take_shown();
    present_view::set(None);
    assert!(shown.len() >= 3);
    assert!(
        shown.iter().all(|t| !t.contains("10.")),
        "an address was shown: {shown:?}"
    );
}

#[test]
fn sizes_a_host_would_refuse_still_do_not_break_the_view() {
    let _reset = Reset;
    let mut nodes = vec![col(None, &[1, 2, 3, 4])];
    nodes.push(node(
        None,
        K::Icon(wit::Icon {
            name: "not-an-icon".into(),
            color: wit::Color::Danger,
            size: wit::IconSize::Large,
        }),
        &[],
    ));
    for (w, h) in [
        (wit::Length::Fixed(f32::NAN), wit::Length::Fixed(-5.0)),
        (wit::Length::Fixed(f32::INFINITY), wit::Length::Fixed(1e12)),
        (wit::Length::Fill(0), wit::Length::Fill(200)),
    ] {
        let mut n = txt(None, "odd");
        n.size = wit::NodeSize {
            width: w,
            height: h,
            min_width: Some(f32::NAN),
            max_width: Some(-1.0),
            min_height: Some(f32::NEG_INFINITY),
            max_height: Some(1e30),
        };
        nodes.push(n);
    }
    nodes[0] = node(
        None,
        K::Column(wit::Stack {
            spacing: f32::NAN,
            padding: wit::Padding {
                vertical: -3.0,
                horizontal: 1e9,
            },
            align: wit::Align::Center,
            frame: wit::Frame::Card,
        }),
        &[1, 2, 3, 4],
    );
    let state = state_of(nodes);
    let used = lay_out_and_draw(view(&state, &ctx()), iced::Size::new(420.0, 700.0));
    assert!(used.width.is_finite() && used.height.is_finite());
}

#[test]
fn every_icon_of_the_list_has_its_own_glyph() {
    use crate::icons::Glyph;
    for name in patina_plugin_host::check::ICONS {
        let own = !matches!(super::view::glyph(name), Glyph::List);
        assert_eq!(own, *name != "list", "{name}");
    }
    assert!(matches!(super::view::glyph("not-an-icon"), Glyph::List));
}

#[test]
fn a_checkbox_reports_the_state_the_user_asked_for_and_nothing_else_changes_locally() {
    let state = state_of(vec![
        col(None, &[1]),
        node(
            Some("done"),
            K::Checkbox(wit::Checkbox {
                label: "Done".into(),
                checked: false,
            }),
            &[],
        ),
    ]);
    for checked in [true, false] {
        assert_eq!(
            UiMsg::Check {
                slot: slot("done"),
                checked
            }
            .to_event(&state),
            Some(wit::UiEvent::Change(wit::UiChange {
                target: target("done", None),
                value: checked.to_string(),
            }))
        );
    }
    // A box that is not in the tree (any more) sends nothing.
    assert_eq!(
        UiMsg::Check {
            slot: slot("gone"),
            checked: true
        }
        .to_event(&state),
        None
    );
    // The state of the box is the plugin's: what the tree says stays until a new tree comes.
    let K::Checkbox(c) = &state.find("done").expect("the box").kind else {
        panic!("not a checkbox")
    };
    assert!(!c.checked);
}

#[test]
fn a_label_of_a_checkbox_is_cleaned_like_any_text() {
    let state = state_of(vec![
        col(None, &[1]),
        node(
            Some("c"),
            K::Checkbox(wit::Checkbox {
                label: "a\u{202e}b\nc".into(),
                checked: true,
            }),
            &[],
        ),
    ]);
    let K::Checkbox(c) = &state.find("c").expect("the box").kind else {
        panic!("not a checkbox")
    };
    assert!(
        !c.label.contains('\u{202e}') && !c.label.contains('\n'),
        "{:?}",
        c.label
    );
}
