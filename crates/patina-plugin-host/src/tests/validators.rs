// SPDX-License-Identifier: GPL-3.0-or-later
//! Hostile output: what a plugin returns is checked before it reaches the GUI.

use crate::check::{check_card, check_change, check_contributions, check_marks, check_tree};
use crate::guest::{dispatch, Call, CallError, CallResult, Guest, Reply};
use crate::wit::patina::plugin::types::*;

fn size() -> NodeSize {
    NodeSize {
        width: Length::Auto,
        height: Length::Auto,
        min_width: None,
        max_width: None,
        min_height: None,
        max_height: None,
    }
}

fn stack() -> Stack {
    Stack {
        spacing: 8.0,
        padding: Padding {
            vertical: 0.0,
            horizontal: 0.0,
        },
        align: Align::Start,
        frame: Frame::None,
    }
}

fn node(kind: Kind, children: Vec<u32>) -> Node {
    Node {
        id: None,
        size: size(),
        kind,
        children,
    }
}

fn column(children: Vec<u32>) -> Node {
    node(Kind::Column(stack()), children)
}

fn span(text: &str) -> Span {
    Span {
        text: text.into(),
        bold: false,
        dim: false,
        mono: false,
        small: false,
        large: false,
        strike: false,
        color: Color::Default,
    }
}

fn text(t: &str) -> Node {
    node(
        Kind::Text(TextNode {
            spans: vec![span(t)],
            wrap: Wrap::Word,
            max_lines: None,
            align: Align::Start,
        }),
        vec![],
    )
}

fn tree(nodes: Vec<Node>) -> Tree {
    Tree { nodes, root: 0 }
}

fn refused(t: &Tree, needle: &str) {
    let e = check_tree(t).expect_err("must be refused");
    assert!(e.contains(needle), "{e:?} lacks {needle:?}");
}

#[test]
fn a_small_tree_is_accepted() {
    let t = tree(vec![column(vec![1, 2]), text("a"), text("b")]);
    check_tree(&t).unwrap();
}

#[test]
fn a_million_nodes_are_refused() {
    let n = 1_000_000;
    let mut nodes = vec![column((1..n as u32).collect())];
    nodes.extend((1..n).map(|_| node(Kind::Spacer, vec![])));
    refused(&tree(nodes), "more than 100000 nodes");
}

#[test]
fn cyclic_and_shared_children_are_refused() {
    // The root is its own child.
    refused(&tree(vec![column(vec![0])]), "two parents");
    // 0 -> 1 -> 0.
    refused(&tree(vec![column(vec![1]), column(vec![0])]), "two parents");
    // Two parents for one node.
    refused(
        &tree(vec![
            column(vec![1, 2]),
            column(vec![3]),
            column(vec![3]),
            text("x"),
        ]),
        "two parents",
    );
    // The same child twice.
    refused(&tree(vec![column(vec![1, 1]), text("x")]), "two parents");
}

#[test]
fn indexes_outside_the_tree_are_refused() {
    refused(&tree(vec![column(vec![5])]), "outside");
    refused(
        &Tree {
            nodes: vec![text("x")],
            root: 3,
        },
        "outside",
    );
    refused(&tree(vec![]), "no nodes");
}

#[test]
fn nodes_that_hang_in_the_air_are_refused() {
    refused(
        &tree(vec![column(vec![]), text("lost")]),
        "not part of the tree",
    );
}

#[test]
fn a_tree_that_is_too_deep_is_refused_without_recursion() {
    // 90,000 levels: a recursive checker would overflow its stack.
    let n = 90_000u32;
    let mut nodes: Vec<Node> = (0..n).map(|i| column(vec![i + 1])).collect();
    nodes.push(text("bottom"));
    refused(&tree(nodes), "deeper than 24");
    // 24 levels pass, 25 do not.
    let chain = |levels: u32| {
        let mut nodes: Vec<Node> = (0..levels - 1).map(|i| column(vec![i + 1])).collect();
        nodes.push(text("x"));
        tree(nodes)
    };
    check_tree(&chain(24)).unwrap();
    refused(&chain(25), "deeper than 24");
}

#[test]
fn texts_ids_and_numbers_have_limits() {
    refused(&tree(vec![text(&"x".repeat(9000))]), "longer than 8192");
    let mut long_id = text("x");
    long_id.id = Some("a".repeat(65));
    refused(&tree(vec![long_id]), "id");
    let mut bad_id = text("x");
    bad_id.id = Some("has space".into());
    refused(&tree(vec![bad_id]), "id");
    let mut huge = text("x");
    huge.size.width = Length::Fixed(5000.0);
    refused(&tree(vec![huge]), "width");
    let mut nan = text("x");
    nan.size.min_height = Some(f32::NAN);
    refused(&tree(vec![nan]), "min-height");
    let mut spans = text("x");
    spans.kind = Kind::Text(TextNode {
        spans: (0..65).map(|_| span("a")).collect(),
        wrap: Wrap::Word,
        max_lines: None,
        align: Align::Start,
    });
    refused(&tree(vec![spans]), "1 to 64 spans");
    let mut icon = node(
        Kind::Icon(Icon {
            name: "../../etc/passwd".into(),
            color: Color::Default,
            size: IconSize::Normal,
        }),
        vec![],
    );
    icon.id = None;
    refused(&tree(vec![icon]), "unknown icon");
    let mut spacing = column(vec![]);
    spacing.kind = Kind::Column(Stack {
        spacing: 65.0,
        ..stack()
    });
    refused(&tree(vec![spacing]), "spacing");
}

#[test]
fn duplicate_ids_are_refused_outside_items_and_allowed_between_items() {
    let id = |mut n: Node, s: &str| {
        n.id = Some(s.into());
        n
    };
    refused(
        &tree(vec![
            column(vec![1, 2]),
            id(text("a"), "x"),
            id(text("b"), "x"),
        ]),
        "used twice",
    );
    let item = |key: &str, node: u32| ListItem {
        key: key.into(),
        node,
        expand: None,
        open: None,
        color: None,
    };
    let list = |items: Vec<ListItem>| {
        id(
            node(
                Kind::KeyedList(ListNode {
                    items,
                    item_height: None,
                    spacing: None,
                    empty: None,
                    toggle_events: false,
                }),
                vec![],
            ),
            "l",
        )
    };
    // The same node id in two items is fine (events name the item), twice in one is not.
    let ok = tree(vec![
        list(vec![item("a", 1), item("b", 2)]),
        id(text("a"), "t"),
        id(text("b"), "t"),
    ]);
    check_tree(&ok).unwrap();
    let dup = tree(vec![
        list(vec![item("a", 1), item("a", 2)]),
        text("a"),
        text("b"),
    ]);
    refused(&dup, "key");
    // A list inside an item is refused.
    let nested = tree(vec![
        list(vec![item("a", 1)]),
        id(
            node(
                Kind::KeyedList(ListNode {
                    items: vec![],
                    item_height: None,
                    spacing: None,
                    empty: None,
                    toggle_events: false,
                }),
                vec![],
            ),
            "inner",
        ),
    ]);
    refused(&nested, "inside a list item");
}

#[test]
fn a_flood_of_list_items_is_refused() {
    let n = 100_001usize;
    let items: Vec<ListItem> = (0..n)
        .map(|i| ListItem {
            key: i.to_string(),
            node: 0,
            expand: None,
            open: None,
            color: None,
        })
        .collect();
    let mut l = node(
        Kind::KeyedList(ListNode {
            items,
            item_height: None,
            spacing: None,
            empty: None,
            toggle_events: false,
        }),
        vec![],
    );
    l.id = Some("l".into());
    refused(&tree(vec![l, text("x")]), "100000 list items");
}

#[test]
fn updates_are_checked_too() {
    let good = Patch::Replace(Tree {
        nodes: vec![{
            let mut t = text("x");
            t.id = Some("a".into());
            t
        }],
        root: 0,
    });
    check_change(&TreeChange::Update(vec![good])).unwrap();
    // The replaced node has no id to find it by.
    let anon = Patch::Replace(tree(vec![text("x")]));
    assert!(check_change(&TreeChange::Update(vec![anon]))
        .unwrap_err()
        .contains("needs an id"));
    // Too many operations.
    let many: Vec<Patch> = (0..1001)
        .map(|_| {
            Patch::ListUpdate(ListPatch {
                id: "l".into(),
                pool: vec![],
                upsert: vec![],
                remove: vec![],
                order: None,
            })
        })
        .collect();
    assert!(check_change(&TreeChange::Update(many))
        .unwrap_err()
        .contains("1000"));
    // A pool with a node nobody uses.
    let lost = Patch::ListUpdate(ListPatch {
        id: "l".into(),
        pool: vec![text("x")],
        upsert: vec![],
        remove: vec![],
        order: None,
    });
    assert!(check_change(&TreeChange::Update(vec![lost]))
        .unwrap_err()
        .contains("not part of"));
    check_change(&TreeChange::Unchanged).unwrap();
}

#[test]
fn marks_must_lie_in_the_text() {
    let style = MarkStyle {
        color: Color::Danger,
        underline: Underline::Dotted,
        background: false,
    };
    let mark = |start, end| Mark {
        start,
        end,
        style,
        hover: None,
        data: None,
    };
    check_marks(&[mark(0, 3)], "abc").unwrap();
    assert!(check_marks(&[mark(0, 4)], "abc").is_err());
    assert!(check_marks(&[mark(2, 2)], "abc").is_err());
    // In the middle of a character.
    assert!(check_marks(&[mark(0, 1)], "é").is_err());
    let flood: Vec<Mark> = (0..1001).map(|_| mark(0, 1)).collect();
    assert!(check_marks(&flood, "abc").is_err());
}

#[test]
fn cards_and_contributions_have_limits() {
    let card = |lines: usize, buttons: usize| Card {
        title: "t".into(),
        body: (0..lines).map(|_| vec![span("x")]).collect(),
        buttons: (0..buttons)
            .map(|_| CardButton {
                label: "l".into(),
                command: "c".into(),
                args: vec![],
            })
            .collect(),
    };
    check_card(&card(3, 2)).unwrap();
    assert!(check_card(&card(101, 0)).is_err());
    assert!(check_card(&card(0, 9)).is_err());

    let empty = || Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: vec![],
    };
    check_contributions(&empty()).unwrap();
    let mut c = empty();
    c.commands.push(Command {
        id: "Bad Id".into(),
        title: "t".into(),
        category: "c".into(),
        args: vec![],
        applies: String::new(),
        right: None,
    });
    assert!(check_contributions(&c).unwrap_err().contains("no valid id"));
    let mut c = empty();
    c.views = (0..65)
        .map(|i| SidebarView {
            id: format!("v{i}"),
            title: "t".into(),
            icon: None,
            default_dock: DockSide::Left,
            min_width: 300,
        })
        .collect();
    assert!(check_contributions(&c).is_err());
    let mut c = empty();
    c.views.push(SidebarView {
        id: "v".into(),
        title: "t".into(),
        icon: None,
        default_dock: DockSide::Left,
        min_width: 10,
    });
    assert!(check_contributions(&c).is_err());
}

#[test]
fn a_checkbox_needs_an_id_and_a_label_of_bounded_length() {
    let boxed = |id: Option<&str>, label: &str| {
        let mut n = node(
            Kind::Checkbox(Checkbox {
                label: label.into(),
                checked: true,
            }),
            vec![],
        );
        n.id = id.map(str::to_owned);
        tree(vec![column(vec![1]), n])
    };
    check_tree(&boxed(Some("done"), "Done")).unwrap();
    refused(&boxed(None, "Done"), "needs an id");
    refused(&boxed(Some("done"), &"x".repeat(10_000)), "label");
}

#[test]
fn the_arguments_of_a_card_button_are_bounded_and_cannot_name_the_marked_text() {
    let button = |args: Vec<(&str, String)>| CardButton {
        label: "l".into(),
        command: "c".into(),
        args: args.into_iter().map(|(a, b)| (a.to_owned(), b)).collect(),
    };
    let card = |b: CardButton| Card {
        title: "t".into(),
        body: vec![],
        buttons: vec![b],
    };
    check_card(&card(button(vec![
        ("host", "web01".into()),
        ("n", "3".into()),
    ])))
    .unwrap();
    let long = "v".repeat(1025);
    let mut many: Vec<(&str, String)> = vec![];
    for name in ["a", "b", "c", "d", "e", "f", "g", "h", "i"] {
        many.push((name, "1".into()));
    }
    for bad in [
        vec![("match", "x".to_owned())],
        vec![("Host", "x".to_owned())],
        vec![("", "x".to_owned())],
        vec![("a b", "x".to_owned())],
        vec![("a", "x".to_owned()), ("a", "y".to_owned())],
        vec![("a", "x\ny".to_owned())],
        vec![("a", "x\u{1b}[31m".to_owned())],
        vec![("a", long)],
        many,
    ] {
        assert!(check_card(&card(button(bad.clone()))).is_err(), "{bad:?}");
    }
}

#[test]
fn counters_of_a_bar_item_are_one_to_sixteen_with_short_labels() {
    let item = |n: usize, label: &str| BarItem {
        id: "t".into(),
        bar: Bar::StatusBar,
        title: "t".into(),
        applies: String::new(),
        default_on: true,
        order: 0,
        content: ItemContent::Counters(
            (0..n)
                .map(|_| Counter {
                    label: label.into(),
                    value: 1,
                    color: Color::Default,
                })
                .collect(),
        ),
    };
    let with = |b: BarItem| Contributions {
        views: vec![],
        pane_types: vec![],
        bar_items: vec![b],
        marks: vec![],
        hovers: vec![],
        menu: vec![],
        commands: vec![],
        bindings: vec![],
        settings: vec![],
    };
    check_contributions(&with(item(2, "a"))).unwrap();
    check_contributions(&with(item(16, "a"))).unwrap();
    assert!(check_contributions(&with(item(0, "a"))).is_err());
    assert!(check_contributions(&with(item(17, "a"))).is_err());
    assert!(check_contributions(&with(item(2, &"a".repeat(1000)))).is_err());
}

/// A guest that answers with whatever it was given.
struct Hostile(TreeChange);

impl Guest for Hostile {
    fn init(&mut self) -> CallResult<()> {
        Ok(())
    }
    fn on_event(&mut self, _: &Event) -> CallResult<()> {
        Ok(())
    }
    fn on_command(&mut self, _: &str, _: &[(String, String)]) -> CallResult<()> {
        Ok(())
    }
    fn on_ui(&mut self, _: &str, _: &UiEvent) -> CallResult<()> {
        Ok(())
    }
    fn view(&mut self, _: &str, _: ViewSize) -> CallResult<TreeChange> {
        Ok(self.0.clone())
    }
    fn pane(&mut self, _: &str, _: u64, _: ViewSize) -> CallResult<TreeChange> {
        Ok(self.0.clone())
    }
    fn marks(&mut self, _: &str) -> CallResult<Vec<Mark>> {
        Ok(vec![])
    }
    fn hover(&mut self, _: &str, _: &HoverCtx) -> CallResult<Card> {
        Err(CallError::Unsupported)
    }
    fn settings_changed(&mut self, _: &str, _: &Value) -> CallResult<()> {
        Ok(())
    }
}

#[test]
fn dispatch_turns_a_hostile_answer_into_invalid_before_it_goes_on() {
    let size = ViewSize {
        width: 1,
        height: 1,
    };
    let mut bad = Hostile(TreeChange::Full(tree(vec![column(vec![0])])));
    for call in [
        Call::View {
            id: "v".into(),
            size,
        },
        Call::Pane {
            kind: "k".into(),
            pane: 1,
            size,
        },
    ] {
        assert!(
            matches!(dispatch(&mut bad, &call), Err(CallError::Invalid(_))),
            "{call:?}"
        );
    }
    let mut good = Hostile(TreeChange::Full(tree(vec![column(vec![1]), text("x")])));
    assert!(matches!(
        dispatch(
            &mut good,
            &Call::View {
                id: "v".into(),
                size
            }
        ),
        Ok(Reply::Tree(_))
    ));
    // Input over the limit never reaches the guest.
    let huge = Call::Marks("x".repeat(crate::limits::MAX_INPUT_TEXT * 4 + 1));
    assert_eq!(dispatch(&mut good, &huge), Err(CallError::TooLarge));
}
