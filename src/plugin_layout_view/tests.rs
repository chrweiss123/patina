// SPDX-License-Identifier: GPL-3.0-or-later
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use iced::advanced::layout::Limits;
use iced::advanced::renderer::{Headless, Style as RenderStyle};
use iced::advanced::widget::Tree;
use iced::advanced::{mouse, Layout as WidgetLayout, Renderer as _};
use iced::{Pixels, Rectangle, Size as IcedSize};
use serde_json::json;

use super::*;
use crate::modules::case::evidence::redact::Category;
use crate::plugin::layout::{Size, Span, Text};
use crate::present::Masker;

fn node(kind: Kind) -> Node {
    Node {
        id: None,
        size: Size::default(),
        kind,
    }
}

fn with_id(id: &str, kind: Kind) -> Node {
    Node {
        id: Some(id.to_owned()),
        ..node(kind)
    }
}

fn sized(mut node: Node, width: layout::Length) -> Node {
    node.size.width = width;
    node
}

fn styled(text: &str, style: Style) -> Span {
    Span {
        text: text.to_owned(),
        style,
    }
}

fn spans(spans: Vec<Span>, wrap: Wrap) -> Node {
    node(Kind::Text(Text {
        spans,
        wrap,
        max_lines: None,
        align: Align::Start,
    }))
}

fn label(text: &str) -> Node {
    spans(vec![styled(text, Style::default())], Wrap::Word)
}

fn stack(children: Vec<Node>) -> Stack {
    Stack {
        children,
        spacing: 8.0,
        padding: layout::Padding::default(),
        align: Align::Start,
        frame: Frame::None,
    }
}

fn col(children: Vec<Node>) -> Node {
    node(Kind::Column(stack(children)))
}

fn line(children: Vec<Node>, wrap: bool) -> Node {
    node(Kind::Row {
        stack: stack(children),
        wrap,
    })
}

fn list_of(id: &str, items: Vec<Item>, toggle_events: bool) -> Node {
    let index: HashMap<String, usize> = items
        .iter()
        .enumerate()
        .map(|(at, item)| (item.key.clone(), at))
        .collect();
    with_id(
        id,
        Kind::List(List {
            items,
            item_height: 56.0,
            spacing: 6.0,
            empty: None,
            toggle_events,
            index,
        }),
    )
}

fn item(key: &str, expand: Option<Node>) -> Item {
    Item {
        key: key.to_owned(),
        node: line(
            vec![
                label(key),
                with_id(
                    "ack",
                    Kind::Button {
                        label: Some("Ack".to_owned()),
                        icon: None,
                        style: ButtonStyle::Secondary,
                        look: ui::Look::default(),
                    },
                ),
            ],
            false,
        ),
        expand,
        open: None,
        color: Some(Color::Danger),
    }
}

fn section(id: &str, open: bool, toggle_events: bool) -> Node {
    with_id(
        id,
        Kind::Section {
            title: Some("More".to_owned()),
            children: vec![label("inside")],
            collapsible: true,
            open,
            toggle_events,
        },
    )
}

fn input(id: &str, value: &str, debounce_ms: u32) -> Node {
    with_id(
        id,
        Kind::Input {
            value: value.to_owned(),
            placeholder: Some("Search".to_owned()),
            icon: Some("search"),
            debounce_ms,
        },
    )
}

fn choices(values: &[&str]) -> Vec<Choice> {
    values
        .iter()
        .map(|value| Choice {
            value: (*value).to_owned(),
            label: value.to_uppercase(),
            color: Some(Color::Warning),
        })
        .collect()
}

fn tree(root: Node) -> Layout {
    Layout { root }
}

fn slot(id: &str) -> Slot {
    Slot::new(id, None)
}

#[test]
fn a_section_keeps_what_the_user_chose_while_its_id_stays() {
    let mut state = LayoutState::default();
    let first = tree(col(vec![
        section("more", true, false),
        section("quiet", false, true),
    ]));
    state.refresh(&first);
    assert!(state.section_open(&slot("more"), true));
    let effect = update(&mut state, &first, LayoutMsg::Section(slot("more")));
    assert!(effect.events.is_empty(), "no toggle events asked for");
    assert!(!state.section_open(&slot("more"), true));
    // With toggle events the plugin hears it.
    let effect = update(&mut state, &first, LayoutMsg::Section(slot("quiet")));
    assert_eq!(
        effect.events,
        [LayoutEvent::Toggle {
            id: "quiet".to_owned(),
            item: None,
            open: true
        }]
    );
    // A new tree with the same ids: the user's choice stays over the tree's `open`.
    let second = tree(col(vec![
        section("more", true, false),
        section("quiet", false, true),
    ]));
    state.refresh(&second);
    assert!(!state.section_open(&slot("more"), true));
    assert!(state.section_open(&slot("quiet"), false));
    // A tree without "more": its state is dropped; when it comes back, the tree's `open` counts.
    state.refresh(&tree(col(vec![section("quiet", false, true)])));
    state.refresh(&second);
    assert!(state.section_open(&slot("more"), true));
    // A late click of a section that is gone does nothing.
    let effect = update(&mut state, &second, LayoutMsg::Section(slot("gone")));
    assert_eq!(effect, Effect::default());
}

#[test]
fn an_item_with_expand_opens_locally_and_one_without_is_a_click() {
    let mut state = LayoutState::default();
    let layout = tree(list_of(
        "alarms",
        vec![item("a-1", Some(label("details"))), item("a-2", None)],
        false,
    ));
    state.refresh(&layout);
    let list = find_list(&layout, "alarms").expect("the list");
    assert!(!state.item_open("alarms", &list.items[0]));
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Item("alarms".to_owned(), "a-1".to_owned()),
    );
    assert!(effect.events.is_empty());
    assert!(state.item_open("alarms", &list.items[0]));
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Item("alarms".to_owned(), "a-2".to_owned()),
    );
    assert_eq!(
        effect.events,
        [LayoutEvent::Click {
            id: "alarms".to_owned(),
            item: Some(ItemRef {
                list: "alarms".to_owned(),
                key: "a-2".to_owned()
            })
        }]
    );
    // An item without `expand` never counts as open.
    assert!(!state.item_open("alarms", &list.items[1]));
    // With toggle events the list's id and the key.
    let layout = tree(list_of(
        "alarms",
        vec![item("a-1", Some(label("details")))],
        true,
    ));
    state.refresh(&layout);
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Item("alarms".to_owned(), "a-1".to_owned()),
    );
    assert_eq!(
        effect.events,
        [LayoutEvent::Toggle {
            id: "alarms".to_owned(),
            item: Some(ItemRef {
                list: "alarms".to_owned(),
                key: "a-1".to_owned()
            }),
            open: false
        }]
    );
}

#[test]
fn open_items_and_the_scroll_position_stay_across_trees_by_list_and_key() {
    let mut state = LayoutState::default();
    let first = tree(list_of(
        "alarms",
        vec![item("a-1", Some(label("x"))), item("a-2", Some(label("y")))],
        false,
    ));
    state.refresh(&first);
    update(
        &mut state,
        &first,
        LayoutMsg::Item("alarms".to_owned(), "a-2".to_owned()),
    );
    update(
        &mut state,
        &first,
        LayoutMsg::Scrolled("alarms".to_owned(), 120, 400),
    );
    // A new tree: a-2 moved to the front, a-1 is gone, a-3 is new.
    let second = tree(list_of(
        "alarms",
        vec![item("a-2", Some(label("y"))), item("a-3", Some(label("z")))],
        false,
    ));
    let restore = state.refresh(&second);
    assert_eq!(restore, [("alarms".to_owned(), 120.0)]);
    let list = find_list(&second, "alarms").expect("the list");
    assert!(state.item_open("alarms", &list.items[0]));
    assert!(!state.item_open("alarms", &list.items[1]));
    assert_eq!(state.lists["alarms"].open.len(), 1);
    // The tree's `open` is only the first state: the user's choice wins.
    let mut third_items = vec![item("a-2", Some(label("y")))];
    third_items[0].open = Some(false);
    let third = tree(list_of("alarms", third_items, false));
    state.refresh(&third);
    let list = find_list(&third, "alarms").expect("the list");
    assert!(state.item_open("alarms", &list.items[0]));
    // Another list id: nothing of "alarms" is kept.
    state.refresh(&tree(list_of("other", vec![item("a-2", None)], false)));
    assert!(state.list("alarms").is_none());
}

#[test]
fn an_upserted_item_that_sets_open_overrides_the_users_choice() {
    let mut state = LayoutState::default();
    let layout = tree(list_of(
        "alarms",
        vec![item("a-1", Some(label("x")))],
        false,
    ));
    state.refresh(&layout);
    update(
        &mut state,
        &layout,
        LayoutMsg::Item("alarms".to_owned(), "a-1".to_owned()),
    );
    let mut upserted = item("a-1", Some(label("x")));
    upserted.open = Some(false);
    let patches = vec![Patch::List {
        id: "alarms".to_owned(),
        upsert: vec![upserted],
        remove: Vec::new(),
        order: None,
    }];
    state.forget_upserted(&patches);
    let list = find_list(&layout, "alarms").expect("the list");
    assert!(!state.item_open("alarms", &list.items[0]));
}

#[test]
fn a_failed_update_keeps_the_tree_and_the_state() {
    let mut state = LayoutState::default();
    let mut layout = tree(col(vec![section("more", true, false)]));
    state.refresh(&layout);
    update(&mut state, &layout, LayoutMsg::Section(slot("more")));
    let before = layout.clone();
    let patches = vec![Patch::Replace(with_id("nowhere", Kind::Spacer))];
    assert!(state.apply(&mut layout, patches).is_err());
    assert_eq!(layout, before);
    assert!(!state.section_open(&slot("more"), true));
}

#[test]
fn typing_is_sent_after_the_pause_and_only_the_last_edit() {
    let mut state = LayoutState::default();
    let layout = tree(col(vec![input("q", "", 300), input("now", "", 0)]));
    state.refresh(&layout);
    let first = update(
        &mut state,
        &layout,
        LayoutMsg::Input(slot("q"), "db".to_owned()),
    );
    assert!(first.events.is_empty());
    let Some((LayoutMsg::InputDue(_, early), 300)) = first.due else {
        panic!("a pause of 300 ms: {first:?}");
    };
    let second = update(
        &mut state,
        &layout,
        LayoutMsg::Input(slot("q"), "db-".to_owned()),
    );
    let Some((LayoutMsg::InputDue(_, late), 300)) = second.due else {
        panic!("a pause: {second:?}");
    };
    assert!(
        update(&mut state, &layout, LayoutMsg::InputDue(slot("q"), early))
            .events
            .is_empty()
    );
    assert_eq!(
        update(&mut state, &layout, LayoutMsg::InputDue(slot("q"), late)).events,
        [LayoutEvent::Change {
            id: "q".to_owned(),
            item: None,
            value: json!("db-")
        }]
    );
    // Sent once.
    assert!(
        update(&mut state, &layout, LayoutMsg::InputDue(slot("q"), late))
            .events
            .is_empty()
    );
    // Without a pause at once.
    let now = update(
        &mut state,
        &layout,
        LayoutMsg::Input(slot("now"), "x".to_owned()),
    );
    assert_eq!(now.due, None);
    assert_eq!(now.events.len(), 1);
}

#[test]
fn typed_text_stays_until_the_plugin_sends_another_value() {
    let mut state = LayoutState::default();
    let layout = tree(col(vec![input("q", "start", 300)]));
    state.refresh(&layout);
    update(
        &mut state,
        &layout,
        LayoutMsg::Input(slot("q"), "mine".to_owned()),
    );
    state.refresh(&tree(col(vec![input("q", "start", 300)])));
    assert_eq!(state.typed(&slot("q"), "start"), "mine");
    state.refresh(&tree(col(vec![input("q", "reset", 300)])));
    assert_eq!(state.typed(&slot("q"), "reset"), "reset");
    // A typing that waits for an input that is gone is dropped.
    update(
        &mut state,
        &layout,
        LayoutMsg::Input(slot("q"), "late".to_owned()),
    );
    state.refresh(&tree(col(Vec::new())));
    assert!(state.typing.is_empty());
}

#[test]
fn a_multi_cycles_and_a_tristate_comes_back_to_neutral() {
    let options = choices(&["crit", "warn", "info"]);
    let mut value = json!({});
    let mut seen = Vec::new();
    for _ in 0..3 {
        value = cycle(&value, &options, "warn", true);
        seen.push(value.clone());
    }
    assert_eq!(
        seen,
        [json!({"warn": "on"}), json!({"warn": "off"}), json!({})]
    );
    // A list keeps the order of the options.
    let value = cycle(&json!(["info"]), &options, "crit", false);
    assert_eq!(value, json!(["crit", "info"]));
    assert_eq!(cycle(&value, &options, "crit", false), json!(["info"]));
    // Through update: a change with the full value.
    let mut state = LayoutState::default();
    let mut tri = BTreeMap::new();
    tri.insert("crit".to_owned(), false);
    let layout = tree(col(vec![with_id(
        "levels",
        Kind::Multi {
            options: options.clone(),
            value: MultiValue::Tri(tri),
        },
    )]));
    state.refresh(&layout);
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Cycle(slot("levels"), "crit".to_owned()),
    );
    assert_eq!(
        effect.events,
        [LayoutEvent::Change {
            id: "levels".to_owned(),
            item: None,
            value: json!({})
        }]
    );
    // An option the multi does not have does nothing.
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Cycle(slot("levels"), "nope".to_owned()),
    );
    assert!(effect.events.is_empty());
}

#[test]
fn a_pick_is_kept_until_the_plugin_changes_its_value() {
    let mut state = LayoutState::default();
    let select = |value: &str| {
        tree(col(vec![with_id(
            "set",
            Kind::Select {
                options: choices(&["day", "night"]),
                value: Some(value.to_owned()),
                placeholder: None,
            },
        )]))
    };
    let layout = select("day");
    state.refresh(&layout);
    let effect = update(
        &mut state,
        &layout,
        LayoutMsg::Pick(slot("set"), "night".to_owned()),
    );
    assert_eq!(effect.events.len(), 1);
    // The same again: nothing new.
    assert!(update(
        &mut state,
        &layout,
        LayoutMsg::Pick(slot("set"), "night".to_owned())
    )
    .events
    .is_empty());
    state.refresh(&select("day"));
    let kind = &match &select("day").root.kind {
        Kind::Column(stack) => stack.children[0].kind.clone(),
        _ => unreachable!(),
    };
    assert_eq!(state.picked(&slot("set"), kind), json!("night"));
    state.refresh(&select("night"));
    assert_eq!(state.picked(&slot("set"), kind), json!("night"));
}

#[test]
fn clicks_inside_list_items_carry_the_list_and_the_key() {
    let mut state = LayoutState::default();
    let layout = tree(list_of("alarms", vec![item("a-7", None)], false));
    state.refresh(&layout);
    let inside = Slot::new("ack", Some(("alarms", "a-7")));
    assert_eq!(
        update(&mut state, &layout, LayoutMsg::Click(inside)).events,
        [LayoutEvent::Click {
            id: "ack".to_owned(),
            item: Some(ItemRef {
                list: "alarms".to_owned(),
                key: "a-7".to_owned()
            })
        }]
    );
    // A key that is gone, or the id outside the item: nothing.
    let gone = Slot::new("ack", Some(("alarms", "a-8")));
    assert!(update(&mut state, &layout, LayoutMsg::Click(gone))
        .events
        .is_empty());
    assert!(update(&mut state, &layout, LayoutMsg::Click(slot("ack")))
        .events
        .is_empty());
    // A disabled button never clicks.
    let disabled = tree(col(vec![with_id(
        "off",
        Kind::Button {
            label: Some("Off".to_owned()),
            icon: None,
            style: ButtonStyle::Primary,
            look: ui::Look {
                disabled: true,
                ..ui::Look::default()
            },
        },
    )]));
    assert!(update(&mut state, &disabled, LayoutMsg::Click(slot("off")))
        .events
        .is_empty());
}

#[test]
fn ages_are_short_in_both_languages() {
    assert_eq!(age(12, Lang::En), "12 s");
    assert_eq!(age(-5, Lang::En), "0 s");
    assert_eq!(age(3 * 60 + 20, Lang::En), "3 min");
    assert_eq!(age(3_600, Lang::En), "1 h");
    assert_eq!(age(2 * 86_400 + 5, Lang::En), "2 d");
    assert_eq!(age(2 * 86_400 + 5, Lang::De), "2 T");
    assert_eq!(age(3 * 60, Lang::De), "3 min");
    assert_eq!(age(3_700, Lang::De), "1 h");
    assert_eq!(tick_every(None, 1_000), None);
    assert_eq!(tick_every(Some(990), 1_000), Some(Duration::from_secs(1)));
    assert_eq!(tick_every(Some(2_000), 1_000), Some(Duration::from_secs(1)));
    assert_eq!(tick_every(Some(100), 1_000), Some(Duration::from_secs(30)));
}

#[test]
fn the_newest_since_sets_the_tick() {
    let mut state = LayoutState::default();
    let since = |at| {
        node(Kind::Since {
            at,
            prefix: None,
            style: Style::default(),
        })
    };
    let mut items = vec![item("a", None)];
    items[0].node = since(500);
    state.refresh(&tree(col(vec![since(100), list_of("l", items, false)])));
    assert_eq!(state.newest_since, Some(500));
    state.refresh(&tree(col(Vec::new())));
    assert_eq!(state.newest_since, None);
}

#[test]
fn the_window_holds_the_visible_items_and_the_overscan() {
    let extent = |_: usize| 50.0;
    // 1000 items of 50 + 10: the view 300 high at 6000 shows items 100..105.
    let (first, last, above, below) = window(1000, &extent, 10.0, 6_000.0, 300.0, 2);
    assert_eq!((first, last), (98, 107));
    assert_eq!(above, 98.0 * 60.0);
    let total = 1000.0 * 60.0 - 10.0;
    assert_eq!(below, total - 107.0 * 60.0);
    // At the top and the end.
    assert_eq!(window(1000, &extent, 10.0, 0.0, 300.0, 2).0, 0);
    let (first, last, _, below) = window(1000, &extent, 10.0, 1e9, 300.0, 2);
    assert_eq!((first, last, below), (998, 1000, 0.0));
    assert_eq!(window(0, &extent, 10.0, 0.0, 300.0, 2), (0, 0, 0.0, 0.0));
    // An open item is taller: the items after it move down.
    let extent = |index: usize| if index == 0 { 250.0 } else { 50.0 };
    let (first, _, above, _) = window(1000, &extent, 0.0, 1_000.0, 100.0, 0);
    // Item 16 is the first below 1000: 250 + 15 × 50 above it.
    assert_eq!(first, 16);
    assert_eq!(above, 250.0 + 15.0 * 50.0);
}

#[test]
fn grids_drop_columns_when_the_room_is_narrow() {
    dim::with_ui_scale(100, || {
        assert_eq!(grid_columns(3, None, 100.0, 8.0), 3);
        assert_eq!(grid_columns(3, Some(120.0), 900.0, 8.0), 3);
        assert_eq!(grid_columns(3, Some(120.0), 250.0, 8.0), 2);
        assert_eq!(grid_columns(3, Some(120.0), 60.0, 8.0), 1);
    });
}

#[test]
fn open_items_are_estimated_by_their_content() {
    dim::with_ui_scale(100, || {
        let fields = node(Kind::Grid {
            children: (0..6)
                .map(|n| col(vec![label("team"), label(&format!("ops-{n}"))]))
                .collect(),
            columns: 3,
            min_column_width: None,
            spacing: 8.0,
            frame: Frame::None,
        });
        let one = estimate(&col(vec![label("x")]), 300.0);
        let grid = estimate(&fields, 300.0);
        // Two rows of two lines each.
        assert!(grid > 3.0 * one && grid < 6.0 * one, "{grid} vs {one}");
        let long = label(&"word ".repeat(200));
        assert!(estimate(&long, 300.0) > 10.0 * one);
        let mut cut = long.clone();
        if let Kind::Text(text) = &mut cut.kind {
            text.max_lines = Some(2);
        }
        assert!(estimate(&cut, 300.0) <= 2.0 * one + 1.0);
    });
}

#[test]
fn a_wrapping_row_with_a_fill_spacer_is_estimated_as_laid_out() {
    dim::with_ui_scale(100, || {
        let chips: Vec<Node> = (0..4).map(|n| chip(&format!("filter-{n}"))).collect();
        let tail = sized(chip("Group: Severity"), layout::Length::Fixed(200.0));
        let width = chips.iter().map(natural_width).sum::<f32>() + 4.0 * 8.0 + 20.0;
        // Without the spacer the chips fit in one line of `width`.
        let mut plain = chips.clone();
        plain.push(fill_spacer_node());
        let one = estimate(&line(plain, true), width);
        // The tail after the spacer takes 200 px of it: the chips wrap before it.
        let mut pushed = chips;
        pushed.push(fill_spacer_node());
        pushed.push(tail);
        let two = estimate(&line(pushed, true), width);
        assert!(two > one * 1.5, "{two} vs {one}");
    });
}

fn same(message: LayoutMsg) -> LayoutMsg {
    message
}

/// A list of `count` alarm items; the first one open.
fn alarm_list(count: usize) -> Node {
    let levels = [
        (Color::Purple, "5 · Disaster"),
        (Color::Danger, "4 · High"),
        (Color::Orange, "3 · Average"),
        (Color::Yellow, "2 · Warning"),
    ];
    let items = (0..count)
        .map(|n| {
            let (color, level) = levels[n % levels.len()];
            let host = format!("web-{n}.example.com");
            let head = line(
                vec![
                    sized(
                        node(Kind::Badge {
                            text: level.to_owned(),
                            color,
                        }),
                        layout::Length::Fixed(96.0),
                    ),
                    sized(
                        col(vec![
                            spans(
                                vec![
                                    styled(
                                        &host,
                                        Style {
                                            bold: true,
                                            ..Style::default()
                                        },
                                    ),
                                    styled(
                                        " disk /var 91 %",
                                        Style {
                                            dim: true,
                                            ..Style::default()
                                        },
                                    ),
                                    styled(
                                        " · open",
                                        Style {
                                            dim: true,
                                            small: true,
                                            ..Style::default()
                                        },
                                    ),
                                ],
                                Wrap::Ellipsis,
                            ),
                            spans(
                                vec![styled(
                                    "Free space below 10 % for more than 15 minutes on /var",
                                    Style {
                                        small: true,
                                        ..Style::default()
                                    },
                                )],
                                Wrap::Ellipsis,
                            ),
                        ]),
                        layout::Length::Fill(1),
                    ),
                    node(Kind::Since {
                        at: 1_700_000_000 - n as i64 * 61,
                        prefix: None,
                        style: Style {
                            dim: true,
                            small: true,
                            ..Style::default()
                        },
                    }),
                ],
                false,
            );
            let fields = node(Kind::Grid {
                children: [
                    "team",
                    "assignee",
                    "escalated",
                    "monitoring",
                    "site",
                    "since",
                ]
                .iter()
                .map(|field| {
                    col(vec![
                        spans(
                            vec![styled(
                                field,
                                Style {
                                    dim: true,
                                    small: true,
                                    ..Style::default()
                                },
                            )],
                            Wrap::Ellipsis,
                        ),
                        label("ops-day"),
                    ])
                })
                .collect(),
                columns: 3,
                min_column_width: Some(120.0),
                spacing: 8.0,
                frame: Frame::None,
            });
            let button = |id: &str, style| {
                with_id(
                    id,
                    Kind::Button {
                        label: Some(id.to_owned()),
                        icon: Some("terminal"),
                        style,
                        look: ui::Look::default(),
                    },
                )
            };
            let buttons = line(
                vec![
                    button("Connect", ButtonStyle::Primary),
                    button("insert host", ButtonStyle::Secondary),
                    button("all fields", ButtonStyle::Secondary),
                ],
                true,
            );
            Item {
                key: format!("a-{n}"),
                node: head,
                expand: Some(col(vec![fields, buttons])),
                open: Some(n == 0),
                color: Some(color),
            }
        })
        .collect();
    list_of("alarms", items, false)
}

/// The sidebar of the mockup: tiles, a toolbar, chips and a long list.
fn alarm_layout(count: usize) -> Layout {
    let tile = |label: &str, value: &str, color, dim| {
        sized(
            with_id(
                &format!("tile-{label}"),
                Kind::Tile {
                    label: label.to_owned(),
                    value: value.to_owned(),
                    color,
                    active: label == "High",
                    dim,
                },
            ),
            layout::Length::Fill(1),
        )
    };
    let tiles = line(
        vec![
            tile("Disaster", "3", Color::Purple, false),
            tile("High", "12", Color::Danger, false),
            tile("Average", "9", Color::Orange, false),
            tile("Warning", "10", Color::Yellow, false),
            tile("Info", "40", Color::Info, true),
        ],
        false,
    );
    let toolbar = line(
        vec![
            input("q", "", 300),
            sized(
                with_id(
                    "set",
                    Kind::Select {
                        options: choices(&["day", "night"]),
                        value: Some("day".to_owned()),
                        placeholder: Some("Set".to_owned()),
                    },
                ),
                layout::Length::Fixed(140.0),
            ),
        ],
        false,
    );
    let chip = |id: &str, label: &str, active, dashed, removable| {
        with_id(
            id,
            Kind::Chip {
                label: label.to_owned(),
                color: Color::Accent,
                active,
                dashed,
                removable,
            },
        )
    };
    let chips = line(
        vec![
            chip("sev", "Severity ≥ 3", true, false, true),
            chip("team", "Team: ops-day, ops-night", true, false, true),
            chip("host", "Host: ^web-", true, false, true),
            chip("add", "+ Filter", false, true, false),
            sized(node(Kind::Spacer), layout::Length::Fill(1)),
            chip("group", "Group: site ▾", false, false, false),
        ],
        true,
    );
    let levels = with_id(
        "levels",
        Kind::Multi {
            options: choices(&["5", "4", "3", "2"]),
            value: MultiValue::Tri(BTreeMap::new()),
        },
    );
    let segment = with_id(
        "mode",
        Kind::Segment {
            options: choices(&["live", "pre"]),
            value: Some("live".to_owned()),
        },
    );
    let mut head = section("filters", true, false);
    if let Kind::Section { children, .. } = &mut head.kind {
        children.push(levels);
        children.push(segment);
        children.push(node(Kind::Separator));
    }
    Layout {
        root: col(vec![tiles, toolbar, chips, head, alarm_list(count)]),
    }
}

/// Runs a future that is ready at once (the software renderer's constructor).
fn ready<T>(future: impl std::future::Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(value) => value,
        std::task::Poll::Pending => panic!("the software renderer did not start at once"),
    }
}

/// Lays out and draws `layout` `width` wide with the software renderer, as the sidebar would.
fn lay_out(layout: &Layout, state: &LayoutState, width: f32) -> iced::advanced::layout::Node {
    place(view(layout, state, width, &NoHost, same), width)
}

/// Lays out and draws `element` in a room `width` wide and 900 px high.
fn place(mut element: Element<'_, LayoutMsg>, width: f32) -> iced::advanced::layout::Node {
    let renderer = ready(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        Pixels(14.0),
        Some("tiny-skia"),
    ));
    let mut renderer = renderer.expect("the software renderer is available");
    let mut tree = Tree::new(&element);
    let size = IcedSize::new(width, 900.0);
    let node =
        element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(IcedSize::ZERO, size));
    assert!(
        node.size().width <= width + 0.5,
        "{width}: {:?}",
        node.size()
    );
    let bounds = Rectangle::with_size(size);
    renderer.reset(bounds);
    let theme = iced::Theme::Dark;
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &RenderStyle {
            text_color: theme.palette().text,
        },
        WidgetLayout::new(&node),
        mouse::Cursor::Unavailable,
        &bounds,
    );
    node
}

/// What a node in a row of the sidebar's body 340 px wide sees.
fn row_cx(state: &LayoutState) -> Cx<'_, LayoutMsg, NoHost> {
    Cx {
        state,
        host: &NoHost,
        wrap: same,
        now: unix_now(),
        lang: Lang::En,
        item: None,
        scroll: false,
        in_row: true,
        room: 340.0,
    }
}

fn select(id: &str, width: layout::Length) -> Node {
    let option = |value: &str, label: &str| Choice {
        value: value.to_owned(),
        label: label.to_owned(),
        color: None,
    };
    sized(
        with_id(
            id,
            Kind::Select {
                options: vec![option("all", "Set: all"), option("night", "Set: ops-night")],
                value: Some("night".to_owned()),
                placeholder: None,
            },
        ),
        width,
    )
}

fn chip(label: &str) -> Node {
    with_id(
        label,
        Kind::Chip {
            label: label.to_owned(),
            color: Color::Default,
            active: false,
            dashed: true,
            removable: false,
        },
    )
}

fn fill_spacer_node() -> Node {
    sized(node(Kind::Spacer), layout::Length::Fill(1))
}

#[test]
fn a_select_as_wide_as_its_content_shows_its_label() {
    let state = LayoutState::default();
    let cx = row_cx(&state);
    let content = select("set", layout::Length::Content);
    // Beside a field that fills the row, as in the example's toolbar.
    let laid = place(
        row![Space::new().width(Length::Fill), node_view(cx, &content)].into(),
        340.0,
    );
    let wide = laid.children()[1].size().width;
    let label =
        crate::titlebar::text_width("Set: ops-night", dim::font_ui()) + 2.0 * dim::space_l();
    assert!(wide >= label && wide < 340.0, "{wide} < {label}");
    // A filling select still fills (its default) and a fixed one is as wide as it says.
    let filling = select("set", layout::Length::Auto);
    assert_eq!(place(node_view(cx, &filling), 340.0).size().width, 340.0);
    let fixed = select("set", layout::Length::Fixed(200.0));
    let laid = place(
        row![node_view(cx, &fixed), Space::new().width(Length::Fill)].into(),
        340.0,
    );
    assert_eq!(laid.children()[0].size().width, dim::scaled(200.0));
}

#[test]
fn a_fill_spacer_in_a_wrapping_row_keeps_the_end_on_the_line() {
    let state = LayoutState::default();
    let cx = row_cx(&state);
    let end = select("group", layout::Length::Content);
    let one = place(node_view(cx, &end), 340.0).size().height;
    let chips = line(
        vec![chip("+ Filter"), fill_spacer_node(), end.clone()],
        true,
    );
    let laid = place(node_view(cx, &chips), 340.0);
    // One line, the select at the right end.
    assert!(laid.size().height <= one + 0.5, "{:?}", laid.size());
    let right = laid.children()[1].bounds();
    assert!(
        (right.x + right.width - 340.0).abs() <= 0.5,
        "{right:?} ends at the row's end"
    );
    // Many chips still wrap, beside the select, and nothing leaves the row.
    let mut children: Vec<Node> = (0..12).map(|n| chip(&format!("filter {n}"))).collect();
    children.extend([fill_spacer_node(), end]);
    let laid = place(node_view(cx, &line(children, true)), 340.0);
    assert!(laid.size().height > 2.0 * one, "{:?}", laid.size());
    let (start, right) = (laid.children()[0].bounds(), laid.children()[1].bounds());
    assert!(start.x + start.width <= right.x, "{start:?} {right:?}");
    assert!((right.x + right.width - 340.0).abs() <= 0.5, "{right:?}");
    // A spacer first: everything after it at the end.
    let pushed = line(vec![fill_spacer_node(), chip("+ Filter")], true);
    let laid = place(node_view(cx, &pushed), 340.0);
    let right = laid.children()[1].bounds();
    assert!((right.x + right.width - 340.0).abs() <= 0.5, "{right:?}");
}

#[test]
fn an_age_keeps_the_space_after_its_prefix() {
    assert_eq!(
        with_prefix(Some("· updated"), "3 min".to_owned()),
        "· updated 3 min"
    );
    assert_eq!(
        with_prefix(Some("· updated "), "3 min".to_owned()),
        "· updated 3 min"
    );
    assert_eq!(with_prefix(Some(""), "3 min".to_owned()), "3 min");
    assert_eq!(with_prefix(None, "3 min".to_owned()), "3 min");
    // The parser trims the space the plugin sends; the view puts one back.
    let answer = json!({"layout": {"type": "since", "at": 0, "prefix": "· updated "}});
    let read = ui::parse_answer(answer.to_string().as_bytes(), 5).unwrap();
    let Some(layout::Change::Full(layout)) = read.layout else {
        panic!("a tree");
    };
    let Kind::Since { prefix, .. } = &layout.root.kind else {
        panic!("a since");
    };
    let shown = with_prefix(prefix.as_deref(), age(362 * 86_400, Lang::En));
    assert_eq!(shown, "· updated 362 d");
}

#[test]
fn badges_and_chips_take_the_width_they_ask_for() {
    let state = LayoutState::default();
    let cx = row_cx(&state);
    let badge = |text: &str, width| {
        sized(
            node(Kind::Badge {
                text: text.to_owned(),
                color: Color::Danger,
            }),
            width,
        )
    };
    let first = |node: &Node| {
        place(
            row![node_view(cx, node), Space::new().width(Length::Fill)].into(),
            340.0,
        )
        .children()[0]
            .size()
            .width
    };
    // Every badge of a column 108 px wide, whatever its text: the hosts after them line up.
    for text in ["1 · Info", "5 · Emergency"] {
        assert_eq!(
            first(&badge(text, layout::Length::Fixed(108.0))),
            dim::scaled(108.0)
        );
    }
    // A badge as wide as its content grows with its text (the measured width depends on the
    // fonts of the system, so no fixed bound here) and never takes the row.
    let short = first(&badge("1 · Info", layout::Length::Content));
    let long = first(&badge("5 · Emergency", layout::Length::Content));
    assert!(
        short > 0.0 && short < long && long < 340.0,
        "{short} {long}"
    );
    // A filling badge takes the row.
    let filling = badge("1 · Info", layout::Length::Fill(1));
    assert_eq!(place(node_view(cx, &filling), 340.0).size().width, 340.0);
    // Chips too.
    assert_eq!(
        first(&sized(chip("+ Filter"), layout::Length::Fixed(150.0))),
        dim::scaled(150.0)
    );
    let short = first(&chip("+ Filter"));
    let long = first(&chip("Group: Severity"));
    assert!(
        short > 0.0 && short < long && long < 340.0,
        "{short} {long}"
    );
}

/// The first node below `node` (itself included) with at least `count` children.
fn with_children(
    node: &iced::advanced::layout::Node,
    count: usize,
) -> Option<&iced::advanced::layout::Node> {
    if node.children().len() >= count {
        return Some(node);
    }
    node.children()
        .iter()
        .find_map(|child| with_children(child, count))
}

#[test]
fn list_items_leave_room_for_the_scrollbar() {
    let items: Vec<Item> = (0..50).map(|n| item(&format!("a-{n}"), None)).collect();
    let layout = tree(list_of("alarms", items, false));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    let root = lay_out(&layout, &state, 340.0);
    // The list's column: the room above, the items built, the room below.
    let column = with_children(&root, 3).expect("the items");
    assert_eq!(column.size().width, 340.0);
    let bar = theme::scrollbar_width();
    assert!(bar > 0.0);
    for child in column.children() {
        let b = child.bounds();
        assert!(b.x + b.width <= 340.0 - bar + 0.5, "{b:?}");
    }
    assert!(column.children()[1].size().width >= 340.0 - bar - 0.5);
}

#[test]
fn a_list_takes_the_height_left() {
    let layout = tree(col(vec![label("Alarms"), alarm_list(50)]));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    let root = lay_out(&layout, &state, 340.0);
    assert_eq!(root.size().height, 900.0);
    let column = &root.children()[0];
    let list = &column.children()[1];
    assert!(list.size().height > 800.0, "{:?}", list.size());
    // Inside a scroll a list is as high as a nested one at most.
    let scrolled = tree(node(Kind::Scroll(Box::new(col(vec![
        label("Alarms"),
        alarm_list(50),
    ])))));
    state.refresh(&scrolled);
    let root = lay_out(&scrolled, &state, 340.0);
    assert_eq!(root.size().height, 900.0);
}

#[test]
fn an_alarm_sidebar_lays_out_at_every_width() {
    let layout = alarm_layout(600);
    let mut state = LayoutState::default();
    state.refresh(&layout);
    for width in [340.0, 560.0, 900.0] {
        lay_out(&layout, &state, width);
    }
    // Scrolled into the middle, with an item opened there.
    update(
        &mut state,
        &layout,
        LayoutMsg::Scrolled("alarms".to_owned(), 20_000, 600),
    );
    update(
        &mut state,
        &layout,
        LayoutMsg::Item("alarms".to_owned(), "a-330".to_owned()),
    );
    lay_out(&layout, &state, 340.0);
}

#[test]
fn a_long_list_builds_only_the_items_in_view() {
    let layout = tree(alarm_list(5_000));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    update(
        &mut state,
        &layout,
        LayoutMsg::Scrolled("alarms".to_owned(), 100_000, 700),
    );
    BUILT.with(|built| built.set(0));
    let _view: Element<'_, LayoutMsg> = view(&layout, &state, 340.0, &NoHost, same);
    let built = BUILT.with(std::cell::Cell::get);
    // 700 px of items of 56 + 6 px is about 12, plus the overscan on both sides.
    let most = 700 / 62 + 2 + 2 * OVERSCAN;
    assert!(built > 0 && built <= most, "{built} items built");
}

#[test]
fn presentation_mode_masks_a_host_name_across_span_borders() {
    let masker = Masker::new(&Category::ALL, &[], vec!["db-7".to_owned()], vec![]);
    present_view::set(Some(Rc::new(masker)));
    let parts = vec![
        styled(
            "db-",
            Style {
                bold: true,
                ..Style::default()
            },
        ),
        styled("7 is down", Style::default()),
    ];
    let shown = shown_spans(&parts);
    let layout = tree(col(vec![spans(parts, Wrap::Word)]));
    let state = LayoutState::default();
    present_view::start_recording();
    let _view: Element<'_, LayoutMsg> = view(&layout, &state, 340.0, &NoHost, same);
    let recorded = present_view::take_shown();
    present_view::set(None);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].1.bold, "the first span's style");
    assert!(!shown[0].0.contains("db-"));
    assert!(!recorded.is_empty());
    assert!(
        recorded
            .iter()
            .all(|text| !text.contains("db-") && !text.starts_with('7')),
        "{recorded:?}"
    );
    // Without the masking the spans stay as they are.
    assert_eq!(shown_spans(&[styled("a", Style::default())]).len(), 1);
}

#[test]
fn spans_are_cut_with_an_ellipsis_where_the_room_ends() {
    let parts = vec![
        ("web-1.example.com".to_owned(), Style::default()),
        (" disk".to_owned(), Style::default()),
    ];
    let whole = fit_spans(&parts, 10_000.0);
    assert_eq!(whole, parts);
    let cut = fit_spans(&parts, span_width("web-1.ex", &Style::default()));
    assert_eq!(cut.len(), 1);
    assert!(cut[0].0.ends_with('…'), "{cut:?}");
}

#[test]
fn every_layout_icon_has_a_glyph() {
    for name in layout::ICONS {
        assert!(layout_glyph(name).is_some(), "{name}");
    }
    for name in crate::plugin::display::ICONS {
        assert!(layout_glyph(name).is_some(), "{name}");
    }
}

#[test]
fn tab_steps_through_the_inputs_outside_lists() {
    let mut items = vec![item("a", None)];
    items[0].node = input("inside", "", 300);
    let layout = tree(col(vec![
        input("q", "", 300),
        list_of("l", items, false),
        input("r", "", 0),
    ]));
    let ids = input_ids("", &layout);
    assert_eq!(ids, [input_id("", &slot("q")), input_id("", &slot("r"))]);
    // Each place that shows the tree has its own ids.
    assert_ne!(input_ids("pane-1-", &layout), ids);
}

// ---- In the sidebar ----

/// A plugin of API 5 with one sidebar.
const MANIFEST_5: &str = "api = 5\nname = \"alarms\"\nversion = \"1.0.0\"\nauthor = \"Test\"\ndescription = \"Alarms.\"\nrights = [\"panel\"]\n\n[[panel]]\nid = \"list\"\ntitle = \"Alarms\"\n";

/// Never answers by itself: the tests hand the answers in.
struct Silent;

impl crate::plugin::Caller for Silent {
    fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, crate::plugin::CallError> {
        Err(crate::plugin::CallError::Busy)
    }
}

fn panel(message: crate::plugin_panel_app::Msg) -> crate::Message {
    crate::Message::Sidebar(crate::sidebar::Msg::PluginPanel(message))
}

fn open(app: &crate::App) -> &crate::plugin_panel_app::Open {
    app.w.plugin_panel.open.as_ref().expect("a sidebar is open")
}

fn open_mut(app: &mut crate::App) -> &mut crate::plugin_panel_app::Open {
    app.w.plugin_panel.open.as_mut().expect("a sidebar is open")
}

/// The channel of the sidebar's view (its one tree and call queue).
fn channel(app: &crate::App) -> &crate::plugin_view_app::Channel {
    let open = open(app);
    app.plugin_channels
        .get(&open.plugin, &open.panel)
        .expect("the view has a channel")
}

/// Makes `layout` the one tree of the sidebar's view, as a full answer would.
fn show(app: &mut crate::App, layout: Layout) {
    let _ = app.plugin_view_share(
        "alarms",
        "list",
        crate::plugin_view_app::Shared::Layout(std::sync::Arc::new(layout), Vec::new()),
    );
}

/// Answers the call that runs with `answer`.
fn answer(app: &mut crate::App, answer: &serde_json::Value) {
    let open = open(app);
    let message = crate::plugin_panel_app::Msg::Answer {
        call: channel(app).calling.expect("a call runs"),
        plugin: open.plugin.clone(),
        panel: open.panel.clone(),
        load: app.plugins.generation,
        result: std::sync::Arc::new(Ok(serde_json::to_vec(answer).unwrap())),
    };
    let _ = app.update(panel(message));
}

/// An app with the sidebar of an API 5 plugin open and showing `layout` (no call running).
fn app_showing(layout: Layout) -> crate::App {
    let mut app = crate::test_env::app();
    app.plugins = crate::plugin_app::Plugins::with(
        vec![crate::plugin::fixtures::installed_from(MANIFEST_5)],
        std::sync::Arc::new(Silent),
    );
    let _ = app.open_plugin_panel("alarms", "list");
    answer(&mut app, &json!({}));
    show(&mut app, layout);
    app
}

fn layout_msg(message: LayoutMsg) -> crate::Message {
    panel(crate::plugin_panel_app::Msg::Layout(message))
}

/// A v4 table of the sidebars, for a layout.
fn v4_table(id: &str) -> ui::Table {
    let panel = json!([{"type": "table", "id": id, "search": true,
        "columns": [{"id": "h", "title": "Host"}],
        "rows": [{"key": "k1", "cells": ["web-1.example.com"]}, {"key": "k2", "cells": ["db-2.example.com"]}]}]);
    let tree = ui::parse_tree(&panel, 4).expect("a table");
    match tree.elements.into_iter().next() {
        Some(ui::Element::Table(table)) => *table,
        _ => unreachable!(),
    }
}

#[test]
fn clicks_in_a_layout_reach_the_plugin_as_layout_events() {
    let mut app = app_showing(tree(col(vec![
        with_id(
            "go",
            Kind::Button {
                label: Some("Go".to_owned()),
                icon: Some("refresh"),
                style: ButtonStyle::Primary,
                look: ui::Look::default(),
            },
        ),
        input("q", "", 300),
    ])));
    assert!(channel(&app).calling.is_none());
    let _ = app.update(layout_msg(LayoutMsg::Click(slot("go"))));
    let sent = &channel(&app).sent;
    assert_eq!(
        sent.last(),
        Some(&ui::Event::Layout(LayoutEvent::Click {
            id: "go".to_owned(),
            item: None
        }))
    );
    answer(&mut app, &json!({}));
    // Typing goes out after the pause, the last edit only.
    let before = channel(&app).sent.len();
    let _ = app.update(layout_msg(LayoutMsg::Input(slot("q"), "web".to_owned())));
    let _ = app.update(layout_msg(LayoutMsg::Input(slot("q"), "web-1".to_owned())));
    assert_eq!(channel(&app).sent.len(), before);
    let _ = app.update(layout_msg(LayoutMsg::InputDue(slot("q"), 1)));
    assert_eq!(channel(&app).sent.len(), before);
    let _ = app.update(layout_msg(LayoutMsg::InputDue(slot("q"), 2)));
    assert_eq!(
        channel(&app).sent.last(),
        Some(&ui::Event::Layout(LayoutEvent::Change {
            id: "q".to_owned(),
            item: None,
            value: json!("web-1")
        }))
    );
    // A click on something that is not in the tree is dropped.
    let count = channel(&app).sent.len() + channel(&app).queue.len();
    let _ = app.update(layout_msg(LayoutMsg::Click(slot("nothing"))));
    assert_eq!(channel(&app).sent.len() + channel(&app).queue.len(), count);
}

#[test]
fn a_panel_tree_and_a_layout_replace_each_other() {
    let mut app = app_showing(tree(col(vec![section("more", true, false)])));
    let _ = app.update(layout_msg(LayoutMsg::Section(slot("more"))));
    let _ = app.update(panel(crate::plugin_panel_app::Msg::Reload));
    answer(
        &mut app,
        &json!({"panel": [{"type": "text", "text": "v4"}]}),
    );
    assert!(open(&app).layout.is_none());
    assert!(open(&app).tree.is_some());
    // The state of the layout went with it.
    let restore = open_mut(&mut app).adopt_layout(
        std::sync::Arc::new(tree(col(vec![section("more", true, false)]))),
        &[],
    );
    assert!(restore.is_empty());
    assert!(open(&app).tree.is_none());
    assert!(open(&app).layout_state.section_open(&slot("more"), true));
}

#[test]
fn an_update_without_a_layout_is_refused() {
    let mut app = crate::test_env::app();
    app.plugins = crate::plugin_app::Plugins::with(
        vec![crate::plugin::fixtures::installed_from(MANIFEST_5)],
        std::sync::Arc::new(Silent),
    );
    let _ = app.open_plugin_panel("alarms", "list");
    let refused = app.plugin_view_change(
        "alarms",
        "list",
        None,
        Some(layout::Change::Update(Vec::new())),
    );
    match refused {
        Err(error) => assert!(error.message().contains("update without a layout")),
        Ok(_) => panic!("an update without a layout is taken"),
    }
    assert!(open(&app).layout.is_none());
}

#[test]
fn tables_of_a_layout_keep_their_state_and_filter() {
    let layout = || {
        tree(col(vec![
            label("Hosts"),
            node(Kind::Table(Box::new(v4_table("hosts")))),
        ]))
    };
    let mut app = app_showing(layout());
    assert_eq!(open(&app).tables["hosts"].lines.len(), 2);
    let _ = app.update(panel(crate::plugin_panel_app::Msg::Filter(
        "hosts".to_owned(),
        "db".to_owned(),
    )));
    assert_eq!(open(&app).tables["hosts"].lines.len(), 1);
    // A new tree with the same table: the filter stays.
    show(&mut app, layout());
    assert_eq!(open(&app).tables["hosts"].filter, "db");
    assert_eq!(open(&app).tables["hosts"].lines.len(), 1);
    // The sidebar draws it (the table through the sidebar's own view).
    let renderer = ready(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("the software renderer");
    let mut element = app.view();
    let mut tree = Tree::new(&element);
    let _ = element.as_widget_mut().layout(
        &mut tree,
        &renderer,
        &Limits::new(IcedSize::ZERO, IcedSize::new(1400.0, 900.0)),
    );
}

#[test]
fn tab_is_taken_by_a_layout_sidebar() {
    let mut app = app_showing(tree(col(vec![input("q", "", 300)])));
    let handled = app.plugin_panel_key(
        &iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab),
        iced::keyboard::Modifiers::default(),
    );
    assert!(handled.is_some());
}

/// The sidebar of an API 5 plugin showing `sample` in every kind of node (presentation mode).
pub(crate) fn show_sample(app: &mut crate::App, sample: &str) {
    let words: Vec<&str> = sample.split(' ').collect();
    // The sample cut across span borders, every second span bold.
    let cut: Vec<Span> = sample
        .as_bytes()
        .chunks(3)
        .enumerate()
        .map(|(n, chunk)| {
            styled(
                std::str::from_utf8(chunk).unwrap_or_default(),
                Style {
                    bold: n % 2 == 0,
                    ..Style::default()
                },
            )
        })
        .collect();
    let options: Vec<Choice> = words
        .iter()
        .map(|word| Choice {
            value: (*word).to_owned(),
            label: (*word).to_owned(),
            color: Some(Color::Danger),
        })
        .collect();
    let mut row_item = item(
        "k",
        Some(col(vec![label(sample), spans(cut.clone(), Wrap::Ellipsis)])),
    );
    row_item.node = line(
        vec![
            node(Kind::Badge {
                text: sample.to_owned(),
                color: Color::Purple,
            }),
            spans(cut.clone(), Wrap::Ellipsis),
        ],
        false,
    );
    row_item.open = Some(true);
    let mut head = section("s", true, false);
    if let Kind::Section {
        title, children, ..
    } = &mut head.kind
    {
        *title = Some(sample.to_owned());
        children.push(node(Kind::Since {
            at: 1_700_000_000,
            prefix: Some(sample.to_owned()),
            style: Style::default(),
        }));
    }
    let layout = tree(col(vec![
        spans(cut, Wrap::Word),
        with_id(
            "t",
            Kind::Tile {
                label: sample.to_owned(),
                value: sample.to_owned(),
                color: Color::Info,
                active: true,
                dim: false,
            },
        ),
        with_id(
            "c",
            Kind::Chip {
                label: sample.to_owned(),
                color: Color::Accent,
                active: true,
                dashed: false,
                removable: true,
            },
        ),
        with_id(
            "b",
            Kind::Button {
                label: Some(sample.to_owned()),
                icon: Some("terminal"),
                style: ButtonStyle::Primary,
                look: ui::Look::default(),
            },
        ),
        with_id(
            "q",
            Kind::Input {
                value: sample.to_owned(),
                placeholder: Some(sample.to_owned()),
                icon: Some("search"),
                debounce_ms: 300,
            },
        ),
        with_id(
            "sel",
            Kind::Select {
                options: options.clone(),
                value: Some(words[0].to_owned()),
                placeholder: Some(sample.to_owned()),
            },
        ),
        with_id(
            "m",
            Kind::Multi {
                options: options.clone(),
                value: MultiValue::Set(vec![words[1].to_owned()]),
            },
        ),
        with_id(
            "seg",
            Kind::Segment {
                options: options[..2].to_vec(),
                value: None,
            },
        ),
        head,
        list_of("l", vec![row_item], false),
    ]));
    app.plugins = crate::plugin_app::Plugins::with(
        vec![crate::plugin::fixtures::installed_from(MANIFEST_5)],
        std::sync::Arc::new(Silent),
    );
    let _ = app.open_plugin_panel("alarms", "list");
    answer(app, &json!({}));
    show(app, layout);
}

/// Review M1: the widget states of list items follow their keys, not their places, so a field's
/// focus or a held button stays with its item when one above goes or the list scrolls.
#[test]
fn list_children_are_keyed_by_item_key() {
    let items = |keys: &[&str]| keys.iter().map(|key| item(key, None)).collect::<Vec<_>>();
    let before = list_of("l", items(&["a", "b", "c", "d"]), false);
    let after = list_of("l", items(&["b", "c", "d"]), false);
    let (Kind::List(before), Kind::List(after)) = (&before.kind, &after.kind) else {
        unreachable!()
    };
    let old = list_child_keys("l", before, 0, 4);
    let new = list_child_keys("l", after, 0, 3);
    // "a" went above: "c" keeps its key though it moved up one place.
    assert_eq!(old[3], new[2]);
    assert_eq!(new[2], list_child_key("l", ListChild::Item("c")));
    // The rooms above and below have keys of their own, and each list its own keys.
    assert_eq!(old[0], new[0]);
    assert_eq!(old.last(), new.last());
    let unique: std::collections::HashSet<u64> = old.iter().copied().collect();
    assert_eq!(unique.len(), old.len());
    assert_ne!(
        list_child_key("l", ListChild::Item("c")),
        list_child_key("m", ListChild::Item("c"))
    );
    // A window scrolled by one: the same keys for the items both windows build.
    let long = list_of("l", items(&["a", "b", "c", "d", "e"]), false);
    let Kind::List(long) = &long.kind else {
        unreachable!()
    };
    assert_eq!(
        list_child_keys("l", long, 0, 3)[2..4],
        list_child_keys("l", long, 1, 4)[1..3]
    );
    // And the view builds with them (laid out like the sidebar does).
    let layout = tree(col(vec![list_of("l", items(&["a", "b", "c"]), false)]));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    lay_out(&layout, &state, 340.0);
}

/// Review L1: open items are estimated once per tree and width, not on every frame.
#[test]
fn open_item_heights_are_estimated_once_per_tree_and_width() {
    let mut open = item(
        "a",
        Some(col(vec![label("the details of a, long enough to wrap")])),
    );
    open.open = Some(true);
    let layout = tree(col(vec![list_of("l", vec![open, item("b", None)], false)]));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    let count = || ESTIMATED.with(std::cell::Cell::get);
    ESTIMATED.with(|estimated| estimated.set(0));
    drop::<Element<'_, LayoutMsg>>(view(&layout, &state, 340.0, &NoHost, same));
    let first = count();
    assert!(first > 0);
    drop::<Element<'_, LayoutMsg>>(view(&layout, &state, 340.0, &NoHost, same));
    assert_eq!(
        count(),
        first,
        "the second frame adds the kept heights only"
    );
    // Another width: estimated again.
    drop::<Element<'_, LayoutMsg>>(view(&layout, &state, 500.0, &NoHost, same));
    assert!(count() > first);
    // A new tree: too.
    let again = count();
    state.refresh(&layout);
    drop::<Element<'_, LayoutMsg>>(view(&layout, &state, 500.0, &NoHost, same));
    assert!(count() > again);
}

/// Review L3: a table or list in a closed section does not stop the layout from scrolling.
#[test]
fn a_closed_section_does_not_take_the_height_left() {
    let mut closed = section("more", false, false);
    if let Kind::Section { children, .. } = &mut closed.kind {
        children.push(list_of("l", vec![item("a", None)], false));
    }
    let layout = tree(col(vec![label("top"), closed]));
    let mut state = LayoutState::default();
    state.refresh(&layout);
    assert!(
        !fills(&state, None, &layout.root),
        "closed: the tree scrolls"
    );
    update(&mut state, &layout, LayoutMsg::Section(slot("more")));
    assert!(
        fills(&state, None, &layout.root),
        "open: the list takes the height"
    );
}
