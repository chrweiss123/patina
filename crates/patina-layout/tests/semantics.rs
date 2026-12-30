// SPDX-License-Identifier: GPL-3.0-or-later
//! What each operation does, one by one, and the 2.x layouts the tree must carry.

use patina_layout::*;

fn leaf(id: u64) -> Leaf {
    Leaf::new(PaneId(id), PaneKind::terminal())
}
fn win() -> Window {
    Window::new(leaf(1))
}
fn tab(w: &Window) -> TabId {
    w.pages[0].id
}
fn weights(n: &Node) -> Vec<f32> {
    match n {
        Node::Split { parts, .. } => parts.iter().map(|p| p.weight).collect(),
        _ => vec![],
    }
}
fn order(w: &Window) -> Vec<u64> {
    w.panes().map(|l| l.id.0).collect()
}
const SIZE: Size = Size {
    width: 1000.0,
    height: 600.0,
};

#[test]
fn split_in_a_split_of_the_same_axis_adds_a_part_and_halves_one_share() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Vertical, leaf(3), true).unwrap();
    let Node::Split { axis, parts } = &w.pages[0].root else {
        panic!()
    };
    assert_eq!((*axis, parts.len()), (Axis::Vertical, 3));
    assert_eq!(weights(&w.pages[0].root), vec![0.5, 0.25, 0.25]);
    assert_eq!(order(&w), [1, 2, 3]);
    assert_eq!(w.pages[0].focus, PaneId(3));
    // before the pane
    w.split(PaneId(1), Axis::Vertical, leaf(4), false).unwrap();
    assert_eq!(order(&w), [4, 1, 2, 3]);
}

#[test]
fn split_across_the_axis_nests() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Horizontal, leaf(3), true).unwrap();
    let g = w.geometry(tab(&w), SIZE);
    let (a, b, c) = (
        g.rect(PaneId(1)).unwrap(),
        g.rect(PaneId(2)).unwrap(),
        g.rect(PaneId(3)).unwrap(),
    );
    assert!(a.right() <= b.x && b.bottom() <= c.y && b.x == c.x);
}

#[test]
fn split_refuses_a_used_id_and_a_missing_pane_and_changes_nothing() {
    let mut w = win();
    let before = w.clone();
    assert_eq!(
        w.split(PaneId(1), Axis::Vertical, leaf(1), true),
        Err(LayoutError::DuplicatePane(PaneId(1)))
    );
    assert_eq!(
        w.split(PaneId(9), Axis::Vertical, leaf(2), true),
        Err(LayoutError::NoSuchPane(PaneId(9)))
    );
    let bad = Leaf::new(PaneId(2), PaneKind("Bad Kind".into()));
    assert!(matches!(
        w.split(PaneId(1), Axis::Vertical, bad, true),
        Err(LayoutError::BadId(_))
    ));
    assert_eq!(w, before);
}

#[test]
fn close_collapses_and_hands_the_room_to_the_neighbour() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Vertical, leaf(3), true).unwrap(); // 0.5 0.25 0.25
    w.set_focus(PaneId(2)).unwrap();
    w.close(PaneId(2)).unwrap();
    assert_eq!(
        weights(&w.pages[0].root),
        vec![0.75, 0.25],
        "the part before takes the room"
    );
    assert_eq!(
        w.pages[0].focus,
        PaneId(1),
        "the focus moves to the neighbour"
    );
    let closed = w.close(PaneId(3)).unwrap().unwrap();
    assert_eq!(closed.id, PaneId(3));
    assert!(
        matches!(w.pages[0].root, Node::Leaf(_)),
        "a split of one part is its part"
    );
    assert_eq!(w.close(PaneId(1)), Err(LayoutError::LastPane));
}

#[test]
fn close_unflattens_a_nested_split_of_the_same_axis() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Horizontal, leaf(3), true).unwrap();
    w.split(PaneId(3), Axis::Vertical, leaf(4), true).unwrap();
    w.close(PaneId(2)).unwrap();
    w.close(PaneId(3)).unwrap();
    // 1 | 4 is one split of two parts again
    let Node::Split { parts, .. } = &w.pages[0].root else {
        panic!()
    };
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|p| matches!(p.node, Node::Leaf(_))));
}

#[test]
fn closing_the_last_pane_of_a_page_closes_the_page() {
    let mut w = win();
    let t2 = w.add_page(leaf(2), Some("two".into())).unwrap();
    w.set_active(1).unwrap();
    assert_eq!(w.close(PaneId(2)).unwrap().unwrap().id, PaneId(2));
    assert_eq!((w.pages.len(), w.active), (1, 0));
    assert!(w.page(t2).is_none());
    w.validate().unwrap();
}

#[test]
fn move_to_an_edge_swap_and_into() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Vertical, leaf(3), true).unwrap();
    // 3 to the top of 1: column [3 over 1] | 2
    w.move_pane(PaneId(3), PaneId(1), Edge::Top).unwrap();
    assert_eq!(order(&w), [3, 1, 2]);
    let g = w.geometry(tab(&w), SIZE);
    assert!(g.rect(PaneId(3)).unwrap().bottom() <= g.rect(PaneId(1)).unwrap().y);
    assert_eq!(w.pages[0].focus, PaneId(3));
    // swap keeps ids and focus with their panes
    w.swap(PaneId(3), PaneId(2)).unwrap();
    assert_eq!(order(&w), [2, 1, 3]);
    assert_eq!(w.pages[0].focus, PaneId(3));
    assert_eq!(w.swap(PaneId(1), PaneId(1)), Err(LayoutError::SamePane));
    // into: 2 and 1 share one area
    w.move_pane(PaneId(2), PaneId(1), Edge::Into).unwrap();
    let g = w.geometry(tab(&w), SIZE);
    assert!(
        g.rect(PaneId(2)).is_some() && g.rect(PaneId(1)).is_none(),
        "the moved pane is the shown one"
    );
    assert_eq!(g.stacks.len(), 1);
    assert_eq!((g.stacks[0].items, g.stacks[0].active), (2, 1));
    // a third one joins the same stack
    w.move_pane(PaneId(3), PaneId(2), Edge::Into).unwrap();
    assert!(matches!(&w.pages[0].root, Node::Stack { items, active: 2 } if items.len() == 3));
    // focusing a hidden item shows it
    w.set_focus(PaneId(1)).unwrap();
    assert!(w.geometry(tab(&w), SIZE).rect(PaneId(1)).is_some());
    // closing items collapses the stack
    w.close(PaneId(2)).unwrap();
    w.close(PaneId(3)).unwrap();
    assert!(matches!(w.pages[0].root, Node::Leaf(_)));
}

#[test]
fn move_refuses_same_pane_other_page_and_unknown_pane() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.add_page(leaf(9), None).unwrap();
    let before = w.clone();
    assert_eq!(
        w.move_pane(PaneId(1), PaneId(1), Edge::Left),
        Err(LayoutError::SamePane)
    );
    assert_eq!(
        w.move_pane(PaneId(1), PaneId(9), Edge::Left),
        Err(LayoutError::DifferentPages)
    );
    assert_eq!(
        w.move_pane(PaneId(1), PaneId(7), Edge::Left),
        Err(LayoutError::NoSuchPane(PaneId(7)))
    );
    assert_eq!(w, before);
}

#[test]
fn zoom_shows_one_pane_page_sized_and_ends_on_close_split_or_other_focus() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    assert_eq!(w.toggle_zoom(PaneId(1)), Ok(true));
    let g = w.geometry(tab(&w), SIZE);
    assert_eq!(
        g.panes,
        vec![(
            PaneId(1),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1000.0,
                height: 600.0
            }
        )]
    );
    assert!(g.dividers.is_empty());
    // the neighbour of a zoomed pane is found in the full layout
    let full = w.pages[0].geometry(SIZE, DIVIDER, false);
    assert_eq!(w.focus_dir(PaneId(1), Dir::Right, &full), Some(PaneId(2)));
    w.set_focus(PaneId(2)).unwrap();
    assert_eq!(w.pages[0].zoom, None);
    w.toggle_zoom(PaneId(2)).unwrap();
    w.close(PaneId(2)).unwrap();
    assert_eq!(w.pages[0].zoom, None);
    assert_eq!(
        w.toggle_zoom(PaneId(1)),
        Ok(false),
        "a lone pane is not zoomed"
    );
    w.validate().unwrap();
}

#[test]
fn resize_moves_a_divider_and_stops_at_the_minimum_share() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Vertical, leaf(3), true).unwrap(); // .5 .25 .25
    w.resize(&[], 0, 0.1).unwrap();
    let ws = weights(&w.pages[0].root);
    assert!(
        (ws[0] - 0.6).abs() < 1e-6 && (ws[1] - 0.15).abs() < 1e-6 && (ws[2] - 0.25).abs() < 1e-6,
        "{ws:?}"
    );
    w.resize(&[], 0, 5.0).unwrap();
    let ws = weights(&w.pages[0].root);
    assert!(
        (ws[1] - MIN_SHARE).abs() < 1e-6 && (ws.iter().sum::<f32>() - 1.0).abs() < 1e-5,
        "{ws:?}"
    );
    w.resize(&[], 1, -5.0).unwrap();
    let ws = weights(&w.pages[0].root);
    assert!(ws.iter().all(|s| *s >= MIN_SHARE - 1e-6));
    assert_eq!(w.resize(&[], 2, 0.1), Err(LayoutError::BadPath));
    assert_eq!(w.resize(&[7], 0, 0.1), Err(LayoutError::BadPath));
    assert_eq!(w.resize(&[], 0, f32::NAN), Err(LayoutError::BadNumber));
    w.validate().unwrap();
}

#[test]
fn a_dragged_divider_matches_the_geometry() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    let g = w.geometry(tab(&w), SIZE);
    let d = g
        .divider_at(g.rect(PaneId(1)).unwrap().right() + 1.0, 100.0, 3.0)
        .unwrap()
        .clone();
    assert_eq!((d.axis, d.index), (Axis::Vertical, 0));
    w.resize(&d.path, d.index, 100.0 / d.span).unwrap();
    let after = w.geometry(tab(&w), SIZE).rect(PaneId(1)).unwrap();
    let before = g.rect(PaneId(1)).unwrap();
    assert!((after.width - before.width - 100.0).abs() < 0.01);
}

#[test]
fn equalize_resets_every_split() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    w.split(PaneId(2), Axis::Vertical, leaf(3), true).unwrap();
    w.split(PaneId(3), Axis::Horizontal, leaf(4), true).unwrap();
    w.resize(&[], 0, 0.2).unwrap();
    w.equalize(tab(&w)).unwrap();
    let ws = weights(&w.pages[0].root);
    assert!(ws.iter().all(|s| (s - 1.0 / 3.0).abs() < 1e-6));
    w.validate().unwrap();
}

#[test]
fn docks_hold_a_view_once_and_clamp() {
    let mut w = win();
    let v = |s: &str| ViewId(s.to_owned());
    w.dock_view(v("files.tree"), DockId::LEFT, 0).unwrap();
    w.dock_view(v("ai.chat"), DockId::LEFT, 9).unwrap();
    assert_eq!(w.left.views, [v("files.tree"), v("ai.chat")]);
    assert_eq!(w.left.active, 1);
    w.dock_view(v("files.tree"), DockId::RIGHT, 0).unwrap();
    assert_eq!((w.left.views.len(), w.right.views.len()), (1, 1));
    assert_eq!(w.left.active, 0);
    assert_eq!(
        w.dock_view(v("a.b"), DockId(2), 0),
        Err(LayoutError::NoSuchDock(DockId(2)))
    );
    assert!(matches!(
        w.dock_view(v("A B"), DockId::LEFT, 0),
        Err(LayoutError::BadId(_))
    ));
    w.set_dock_width(DockId::LEFT, 1.0).unwrap();
    assert_eq!(w.left.width, MIN_DOCK_WIDTH);
    assert_eq!(
        w.set_dock_width(DockId::LEFT, f32::NAN),
        Err(LayoutError::BadNumber)
    );
    assert!(w.undock_view(&v("ai.chat")));
    assert!(!w.undock_view(&v("ai.chat")));
    w.validate().unwrap();
}

#[test]
fn a_view_becomes_a_pane() {
    let mut w = win();
    w.split(PaneId(1), Axis::Vertical, leaf(2), true).unwrap();
    let view = ViewId("files.tree".into());
    let t = tab(&w);
    assert_eq!(
        w.view_to_pane(&view, PaneKind("preview".into()), t, Edge::Right),
        Err(LayoutError::NoSuchView(view.clone()))
    );
    w.dock_view(view.clone(), DockId::LEFT, 0).unwrap();
    let id = w
        .view_to_pane(&view, PaneKind("preview".into()), t, Edge::Left)
        .unwrap();
    assert!(w.left.views.is_empty());
    assert_eq!(order(&w)[0], id.0, "at the left edge of the whole page");
    assert_eq!(w.pages[0].focus, id);
    assert!(id.0 >= 3, "a fresh id");
    // into the stack of the focused pane
    w.dock_view(view.clone(), DockId::RIGHT, 0).unwrap();
    let id2 = w
        .view_to_pane(&view, PaneKind("preview".into()), t, Edge::Into)
        .unwrap();
    assert!(w.geometry(t, SIZE).rect(id2).is_some() && w.geometry(t, SIZE).rect(id).is_none());
    w.validate().unwrap();
}

#[test]
fn pages_move_close_and_keep_the_active_one() {
    let mut w = win();
    let t2 = w.add_page(leaf(2), None).unwrap();
    let t3 = w.add_page(leaf(3), None).unwrap();
    w.set_active(1).unwrap();
    w.move_page(t3, 0).unwrap();
    assert_eq!(
        w.pages.iter().map(|p| p.id).collect::<Vec<_>>(),
        [t3, TabId(1), t2]
    );
    assert_eq!(w.pages[w.active].id, t2, "the active page is the same page");
    let gone = w.close_page(t3).unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(w.pages[w.active].id, t2);
    assert_eq!(
        w.close_page(TabId(77)),
        Err(LayoutError::NoSuchPage(TabId(77)))
    );
    w.close_page(TabId(1)).unwrap();
    assert_eq!(w.close_page(t2), Err(LayoutError::LastPane));
    w.validate().unwrap();
}

#[test]
fn ids_are_not_reused_after_closing_or_a_restart() {
    let mut w = win();
    let l = w.new_leaf(PaneKind::terminal());
    let id = l.id;
    w.split(PaneId(1), Axis::Vertical, l, true).unwrap();
    w.close(id).unwrap();
    assert!(w.new_leaf(PaneKind::terminal()).id > id);
    let back = Window::from_json(&w.to_json()).unwrap();
    let mut back = back;
    assert!(back.new_leaf(PaneKind::terminal()).id > id);
}

// ---- the layouts of 2.x ----

/// 2.x: a binary tree with ratios. A chain of splits of one axis becomes one split of many parts.
#[test]
fn a_binary_tree_of_2x_is_carried() {
    let l = |id| Node::Leaf(leaf(id));
    // beside 0.5 pane (below 0.3 pane pane): the example of the 2.x layouts file
    let tree = Node::binary(
        Axis::Vertical,
        0.5,
        l(1),
        Node::binary(Axis::Horizontal, 0.3, l(2), l(3)),
    );
    let page = Page {
        id: TabId(1),
        title: None,
        root: tree,
        focus: PaneId(1),
        zoom: None,
    };
    page.validate().unwrap();
    let mut w = Window {
        pages: vec![page],
        active: 0,
        left: Dock::default(),
        right: Dock::default(),
        next_pane: 0,
        next_tab: 0,
    };
    w.next_pane = 4;
    w.next_tab = 2;
    let g = w.geometry(TabId(1), SIZE);
    let (b, c) = (g.rect(PaneId(2)).unwrap(), g.rect(PaneId(3)).unwrap());
    assert!(
        (b.height / (b.height + c.height) - 0.3).abs() < 0.01,
        "the ratio of 2.x is the share of the first part"
    );
    // a chain: (1 | (2 | 3)) with ratios .25 and .5 is three parts of .25 .375 .375
    let chain = Node::binary(
        Axis::Vertical,
        0.25,
        l(1),
        Node::binary(Axis::Vertical, 0.5, l(2), l(3)),
    );
    assert_eq!(weights(&chain), vec![0.25, 0.375, 0.375]);
    // ratios outside the range of the shares are kept inside
    let wild = Node::binary(Axis::Vertical, 0.0, l(1), l(2));
    assert!(weights(&wild).iter().all(|s| *s >= MIN_SHARE - 1e-6));
}

/// A tmux window layout is n-ary (rows and columns of any number of cells): it needs no binary chain.
#[test]
fn n_ary_rows_and_columns_of_tmux_are_carried() {
    let l = |id| Node::Leaf(leaf(id));
    let root = Node::split(
        Axis::Vertical,
        vec![
            (40.0, l(1)),
            (
                30.0,
                Node::split(
                    Axis::Horizontal,
                    vec![(1.0, l(2)), (1.0, l(3)), (2.0, l(4))],
                ),
            ),
            (30.0, l(5)),
        ],
    );
    assert_eq!(weights(&root), vec![0.4, 0.3, 0.3]);
    let page = Page {
        id: TabId(1),
        title: None,
        root,
        focus: PaneId(5),
        zoom: None,
    };
    page.validate().unwrap();
    assert_eq!(Page::from_json(&page.to_json()).unwrap(), page);
}

#[test]
fn a_page_saves_and_loads_alone() {
    let mut w = win();
    w.split(PaneId(1), Axis::Horizontal, leaf(2), true).unwrap();
    w.pages[0].title = Some("logs".into());
    let json = w.pages[0].to_json();
    assert!(json.contains("\"format\":1"));
    assert_eq!(Page::from_json(&json).unwrap(), w.pages[0]);
}

#[test]
fn the_state_of_a_pane_is_kept_and_follows_a_swap() {
    let mut w = win();
    let mut l = leaf(2);
    l.state = serde_json::json!({"cwd": "/home/a", "n": [1, 2, 3]});
    w.split(PaneId(1), Axis::Vertical, l.clone(), true).unwrap();
    w.swap(PaneId(1), PaneId(2)).unwrap();
    assert_eq!(w.pane(PaneId(2)).unwrap().state, l.state);
    assert_eq!(Window::from_json(&w.to_json()).unwrap(), w);
}

#[test]
fn a_page_works_alone_and_names_the_neighbour_of_a_closed_pane() {
    let l = |id| Leaf::new(PaneId(id), PaneKind("terminal".into()));
    let mut page = Page::new(TabId(1), l(1));
    page.split(PaneId(1), Axis::Vertical, l(2), true).unwrap();
    page.split(PaneId(2), Axis::Vertical, l(3), true).unwrap();
    assert_eq!(page.focus, PaneId(3));
    assert_eq!(page.neighbour_of(PaneId(3)), Some(PaneId(2)));
    assert_eq!(page.neighbour_of(PaneId(1)), Some(PaneId(2)));
    assert_eq!(
        page.split(PaneId(1), Axis::Vertical, l(3), true),
        Err(LayoutError::DuplicatePane(PaneId(3)))
    );
    page.equalize_at(&[]).unwrap();
    assert!(
        matches!(&page.root, Node::Split { parts, .. } if parts.iter().all(|p| (p.weight - 1.0 / 3.0).abs() < 1e-5))
    );
    assert_eq!(page.equalize_at(&[0]), Err(LayoutError::BadPath));
    let (closed, took) = page.close(PaneId(3)).unwrap();
    assert_eq!(
        (closed.id, took, page.focus),
        (PaneId(3), PaneId(2), PaneId(2))
    );
    page.close(PaneId(2)).unwrap();
    assert_eq!(
        page.close(PaneId(1)).unwrap_err(),
        LayoutError::LastPane,
        "the caller closes the page"
    );
}
