// SPDX-License-Identifier: GPL-3.0-or-later
//! Changing the arrangement of the panes of one tab: moving a pane next to
//! another one, swapping two panes, and showing a single pane ("maximise").
//!
//! These are pure layout operations on the pane tree (`Panes`, see `pages.rs`): the
//! panes themselves, with their sessions, stay alive and keep their handles;
//! only their places in the tree change. So the focused pane, the broadcast
//! membership and every other per-pane state are untouched.
//!
//! Maximising is a view state (the zoom of the page), not part of the layout: the full tree
//! stays in the page (and in the saved session), the view just shows one pane
//! and hides the dividers. Hidden panes are not laid out, so they get no size
//! event and their terminals keep the size they had; they keep receiving output.

use crate::pages::{Dir, Edge, Panes};
use crate::session::PaneId;

/// The side of a pane that a dragged pane is dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// Where in a pane a drop lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    /// Next to the pane, on this side: the target pane is split.
    Edge(Side),
    /// Swap the two panes.
    Center,
}

impl From<Side> for Edge {
    fn from(side: Side) -> Self {
        match side {
            Side::Left => Edge::Left,
            Side::Right => Edge::Right,
            Side::Top => Edge::Top,
            Side::Bottom => Edge::Bottom,
        }
    }
}

/// Moves `src` next to `dst`, on its `side`: `dst` is split and `src` takes the new
/// half; the place `src` left collapses (its sibling takes over the space). The new
/// split is even. Returns whether anything changed; nothing happens (and nothing is
/// lost) if the panes are the same, one of them does not exist, or there is no other pane.
pub fn move_pane<T>(state: &mut Panes<T>, src: PaneId, dst: PaneId, side: Side) -> bool {
    movable(state, src, dst) && state.move_pane(src, dst, side.into())
}

/// Exchanges the places of two panes. Returns whether anything changed.
pub fn swap_panes<T>(state: &mut Panes<T>, a: PaneId, b: PaneId) -> bool {
    movable(state, a, b) && state.swap(a, b)
}

/// Exchanges `pane` with its neighbour in `direction` (the one focus moves to). The pane
/// keeps its content and stays the focused one: only the places change. Returns false, and
/// changes nothing, at the edge of the layout and with a single pane.
pub fn swap_with_neighbour<T>(state: &mut Panes<T>, pane: PaneId, direction: Dir) -> bool {
    match state.adjacent(pane, direction) {
        Some(neighbour) => swap_panes(state, pane, neighbour),
        None => false,
    }
}

/// Carries out a drop of `src` on `dst`.
pub fn drop_pane<T>(state: &mut Panes<T>, src: PaneId, dst: PaneId, zone: Zone) -> bool {
    match zone {
        Zone::Edge(side) => move_pane(state, src, dst, side),
        Zone::Center => swap_panes(state, src, dst),
    }
}

/// Both panes exist, differ, and the tab has more than one pane.
fn movable<T>(state: &Panes<T>, a: PaneId, b: PaneId) -> bool {
    a != b && state.len() > 1 && state.contains(a) && state.contains(b)
}

/// What a toggle of the maximised state did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maximise {
    /// The pane is shown alone now.
    Shown,
    /// All panes are shown again.
    Restored,
    /// Nothing changed (a lone pane cannot be maximised).
    Unchanged,
}

/// Maximises `focus`, or restores the layout if a pane is maximised already.
pub fn toggle_maximise<T>(state: &mut Panes<T>, focus: PaneId) -> Maximise {
    if state.restore() {
        Maximise::Restored
    } else if state.maximize(focus) {
        Maximise::Shown
    } else {
        Maximise::Unchanged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Axis;
    use patina_layout::Node;

    /// A tab with `n` panes whose content is a number (the pane's id, like a session).
    fn tab(n: usize) -> (Panes<usize>, Vec<PaneId>) {
        let mut state = Panes::new(0, 0usize);
        let mut handles = vec![0u64];
        for i in 1..n {
            let target = handles[(i * 7) % handles.len()];
            let axis = if i % 2 == 0 {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            state.split(axis, target, i as u64, i).unwrap();
            handles.push(i as u64);
        }
        (state, handles)
    }

    fn leaves(state: &Panes<usize>) -> Vec<PaneId> {
        state.order()
    }

    fn count_splits(node: &Node) -> usize {
        match node {
            Node::Leaf(_) => 0,
            Node::Split { parts, .. } => {
                1 + parts.iter().map(|p| count_splits(&p.node)).sum::<usize>()
            }
            Node::Stack { items, .. } => items.iter().map(count_splits).sum(),
        }
    }

    /// The tree is well formed: every pane exactly once, every share inside (0, 1), the page valid.
    fn check_tree(state: &Panes<usize>, expected: usize) {
        let mut seen = leaves(state);
        assert_eq!(seen.len(), expected);
        assert_eq!(state.len(), expected);
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), expected, "a pane appears twice");
        for id in &seen {
            assert!(state.get(*id).is_some());
        }
        fn shares(node: &Node) {
            if let Node::Split { parts, .. } = node {
                assert!(parts.len() >= 2);
                for p in parts {
                    assert!(p.weight > 0.0 && p.weight < 1.0, "weight {}", p.weight);
                    shares(&p.node);
                }
            }
        }
        shares(state.layout());
        state.page().validate().unwrap();
        let mut all: Vec<usize> = state.iter().map(|(_, value)| *value).collect();
        all.sort_unstable();
        assert_eq!(all, (0..expected).collect::<Vec<_>>(), "contents changed");
    }

    /// The split that holds `pane` as a direct part: (axis, weight of the part, index, number
    /// of parts, the parts next to it).
    fn parent(node: &Node, pane: PaneId) -> Option<(Axis, f32, usize, Vec<Node>)> {
        match node {
            Node::Leaf(_) => None,
            Node::Stack { items, .. } => items.iter().find_map(|n| parent(n, pane)),
            Node::Split { axis, parts } => {
                if let Some(i) = parts
                    .iter()
                    .position(|p| matches!(&p.node, Node::Leaf(l) if l.id.0 == pane))
                {
                    let others = parts.iter().map(|p| p.node.clone()).collect();
                    return Some((*axis, parts[i].weight, i, others));
                }
                parts.iter().find_map(|p| parent(&p.node, pane))
            }
        }
    }

    fn is_leaf(node: &Node, id: PaneId) -> bool {
        matches!(node, Node::Leaf(l) if l.id.0 == id)
    }

    #[test]
    fn a_pane_swaps_with_its_neighbour_in_the_direction() {
        // Two panes side by side: 0 | 1.
        let mut state = Panes::new(0, 0usize);
        state.split(Axis::Vertical, 0, 1, 1).unwrap();
        assert!(swap_with_neighbour(&mut state, 0, Dir::Right));
        assert_eq!(
            state.adjacent(0, Dir::Left),
            Some(1),
            "the first pane is on the right now"
        );
        assert_eq!(
            state.get(0),
            Some(&0),
            "the pane keeps its content, so the focus follows it"
        );
        // At the edge nothing happens.
        assert!(!swap_with_neighbour(&mut state, 0, Dir::Right));
        assert!(!swap_with_neighbour(&mut state, 0, Dir::Up));
        assert!(!swap_with_neighbour(&mut state, 0, Dir::Down));
        // And back.
        assert!(swap_with_neighbour(&mut state, 0, Dir::Left));
        assert_eq!(state.adjacent(0, Dir::Right), Some(1));
        check_tree(&state, 2);
    }

    #[test]
    fn moving_with_a_single_pane_does_nothing() {
        let mut state = Panes::new(0, 0usize);
        for direction in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
            assert!(!swap_with_neighbour(&mut state, 0, direction));
        }
        check_tree(&state, 1);
    }

    #[test]
    fn moving_in_a_larger_layout_swaps_with_the_pane_focus_would_go_to() {
        let (mut state, handles) = tab(5);
        for &pane in &handles {
            for direction in [Dir::Left, Dir::Right, Dir::Up, Dir::Down] {
                let neighbour = state.adjacent(pane, direction);
                let content = *state.get(pane).unwrap();
                let before = leaves(&state);
                let moved = swap_with_neighbour(&mut state, pane, direction);
                assert_eq!(moved, neighbour.is_some());
                assert_eq!(
                    *state.get(pane).unwrap(),
                    content,
                    "no content changes hands"
                );
                let mut expected = before.clone();
                if let Some(neighbour) = neighbour {
                    let (a, b) = (
                        before.iter().position(|p| *p == pane).unwrap(),
                        before.iter().position(|p| *p == neighbour).unwrap(),
                    );
                    expected.swap(a, b);
                }
                assert_eq!(
                    leaves(&state),
                    expected,
                    "exactly the two places were exchanged"
                );
                check_tree(&state, 5);
            }
        }
    }

    #[test]
    fn every_side_puts_the_pane_next_to_the_target() {
        for (side, axis, first) in [
            (Side::Left, Axis::Vertical, true),
            (Side::Right, Axis::Vertical, false),
            (Side::Top, Axis::Horizontal, true),
            (Side::Bottom, Axis::Horizontal, false),
        ] {
            let (mut state, handles) = tab(4);
            let (src, dst) = (handles[3], handles[0]);
            assert!(move_pane(&mut state, src, dst, side));
            check_tree(&state, 4);
            let (found_axis, weight, at, parts) =
                parent(state.layout(), src).expect("src has a parent");
            assert_eq!(found_axis, axis, "{side:?}");
            let next = if first { at + 1 } else { at.wrapping_sub(1) };
            assert!(
                parts.get(next).is_some_and(|n| is_leaf(n, dst)),
                "{side:?}: the sibling is the target"
            );
            let (_, other_weight, _, _) = parent(state.layout(), dst).unwrap();
            assert!(
                (weight - other_weight).abs() < 1e-5,
                "the new split is even"
            );
            // The contents still belong to the same ids.
            assert_eq!(*state.get(src).unwrap(), 3);
            assert_eq!(*state.get(dst).unwrap(), 0);
        }
    }

    #[test]
    fn two_panes_trade_places_and_axes() {
        let (mut state, _) = tab(2);
        let (a, b) = (0, 1);
        // [a | b] -> a above b.
        assert!(move_pane(&mut state, a, b, Side::Top));
        check_tree(&state, 2);
        let (axis, _, at, _) = parent(state.layout(), a).unwrap();
        assert_eq!((axis, at == 0), (Axis::Horizontal, true));
        // Moving a to the right of b gives [b | a].
        assert!(move_pane(&mut state, a, b, Side::Right));
        let (axis, _, at, _) = parent(state.layout(), a).unwrap();
        assert_eq!((axis, at == 0), (Axis::Vertical, false));
        check_tree(&state, 2);
    }

    #[test]
    fn a_pane_moved_out_of_a_nested_split_collapses_it() {
        // [0 | [1 / [2 | 3]]]: moving 3 away leaves [0 | [1 / 2]].
        let mut state = Panes::new(0, 0usize);
        state.split(Axis::Vertical, 0, 1, 1).unwrap();
        state.split(Axis::Horizontal, 1, 2, 2).unwrap();
        state.split(Axis::Vertical, 2, 3, 3).unwrap();
        let splits_before = count_splits(state.layout());
        assert!(move_pane(&mut state, 3, 0, Side::Bottom));
        check_tree(&state, 4);
        // One split went away with the old place, one was made for the new one.
        assert_eq!(count_splits(state.layout()), splits_before);
        let (axis, _, _, parts) = parent(state.layout(), 2).unwrap();
        assert_eq!(axis, Axis::Horizontal);
        assert!(is_leaf(&parts[0], 1));
        let (axis, _, at, parts) = parent(state.layout(), 3).unwrap();
        assert_eq!((axis, at == 1), (Axis::Horizontal, true));
        assert!(is_leaf(&parts[0], 0));
    }

    #[test]
    fn swapping_exchanges_the_places_only() {
        let (mut state, h) = tab(4);
        let before = leaves(&state);
        assert!(swap_panes(&mut state, h[1], h[3]));
        check_tree(&state, 4);
        let mut expected = before.clone();
        let (i, j) = (
            before.iter().position(|p| *p == h[1]).unwrap(),
            before.iter().position(|p| *p == h[3]).unwrap(),
        );
        expected.swap(i, j);
        assert_eq!(leaves(&state), expected);
        // Swapping back restores the layout.
        assert!(swap_panes(&mut state, h[3], h[1]));
        assert_eq!(leaves(&state), before);
    }

    #[test]
    fn swapping_keeps_the_ratios_of_the_places() {
        let mut state = Panes::new(0, 0usize);
        state.split_ratio(Axis::Vertical, 0, 1, 1, 0.3).unwrap();
        assert!(swap_panes(&mut state, 0, 1));
        match state.layout() {
            Node::Split { parts, .. } => assert!((parts[0].weight - 0.3).abs() < 1e-5),
            _ => panic!("split expected"),
        }
        check_tree(&state, 2);
    }

    #[test]
    fn nothing_happens_for_itself_unknown_panes_or_a_single_pane() {
        let (mut state, h) = tab(3);
        let before = leaves(&state);
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            assert!(!move_pane(&mut state, h[1], h[1], side));
        }
        assert!(!swap_panes(&mut state, h[2], h[2]));
        assert_eq!(leaves(&state), before);
        check_tree(&state, 3);

        let mut single = Panes::new(0, 0usize);
        assert!(!move_pane(&mut single, 0, 0, Side::Left));
        assert!(!swap_panes(&mut single, 0, 0));
        check_tree(&single, 1);
    }

    #[test]
    fn a_pane_that_is_not_in_the_tab_changes_nothing() {
        let (mut state, h) = tab(3);
        let stranger = 99;
        assert!(state.get(stranger).is_none());
        let before = leaves(&state);
        assert!(!move_pane(&mut state, stranger, h[0], Side::Left));
        assert!(!move_pane(&mut state, h[0], stranger, Side::Left));
        assert!(!swap_panes(&mut state, stranger, h[0]));
        assert_eq!(leaves(&state), before);
        check_tree(&state, 3);
    }

    #[test]
    fn drops_follow_the_zone() {
        let (mut state, h) = tab(3);
        assert!(drop_pane(&mut state, h[0], h[2], Zone::Center));
        check_tree(&state, 3);
        assert!(drop_pane(&mut state, h[0], h[1], Zone::Edge(Side::Left)));
        check_tree(&state, 3);
        let (axis, _, at, parts) = parent(state.layout(), h[0]).unwrap();
        assert_eq!(axis, Axis::Vertical);
        assert!(is_leaf(&parts[at + 1], h[1]));
        assert!(!drop_pane(&mut state, h[1], h[1], Zone::Center));
    }

    /// A small generator, enough for the random sequences.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % bound
        }
    }

    #[test]
    fn random_sequences_keep_every_pane_exactly_once() {
        for n in [2usize, 3, 5, 8, 12] {
            for seed in 0..20u64 {
                let (mut state, handles) = tab(n);
                let mut rng = Lcg(seed * 7919 + n as u64);
                for _ in 0..60 {
                    let (src, dst) = (handles[rng.next(n)], handles[rng.next(n)]);
                    let zone = match rng.next(5) {
                        0 => Zone::Edge(Side::Left),
                        1 => Zone::Edge(Side::Right),
                        2 => Zone::Edge(Side::Top),
                        3 => Zone::Edge(Side::Bottom),
                        _ => Zone::Center,
                    };
                    let changed = drop_pane(&mut state, src, dst, zone);
                    assert_eq!(changed, src != dst);
                    check_tree(&state, n);
                    // Every id still carries its own content.
                    for (i, id) in handles.iter().enumerate() {
                        assert_eq!(*state.get(*id).unwrap(), i);
                    }
                }
            }
        }
    }

    #[test]
    fn maximise_toggles_and_keeps_the_layout() {
        let (mut state, h) = tab(3);
        let before = leaves(&state);
        assert_eq!(toggle_maximise(&mut state, h[1]), Maximise::Shown);
        assert_eq!(state.maximized(), Some(h[1]));
        // The full tree is still there (the saved session uses it).
        assert_eq!(leaves(&state), before);
        assert_eq!(toggle_maximise(&mut state, h[1]), Maximise::Restored);
        assert_eq!(state.maximized(), None);
        assert_eq!(leaves(&state), before);
        check_tree(&state, 3);
    }

    #[test]
    fn a_lone_pane_cannot_be_maximised() {
        let mut state = Panes::new(0, 0usize);
        assert_eq!(toggle_maximise(&mut state, 0), Maximise::Unchanged);
        assert_eq!(state.maximized(), None);
    }

    #[test]
    fn closing_the_maximised_pane_or_splitting_restores() {
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[2]);
        state.close(h[2]);
        assert_eq!(state.maximized(), None);

        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        state.split(Axis::Vertical, h[0], 9, 9).unwrap();
        assert_eq!(state.maximized(), None);
        assert_eq!(state.len(), 4);
    }

    #[test]
    fn closing_another_pane_keeps_it_maximised_until_one_is_left() {
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        state.close(h[1]);
        assert_eq!(state.maximized(), Some(h[0]));
        state.close(h[2]);
        assert_eq!(state.maximized(), None, "a lone pane is shown alone anyway");
    }

    #[test]
    fn moving_the_focus_away_restores() {
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        assert!(!state.set_focus(h[0]), "the maximised pane keeps it");
        assert_eq!(state.maximized(), Some(h[0]));
        assert!(state.set_focus(h[1]), "the others come back");
        assert_eq!(state.maximized(), None);
        assert!(!state.set_focus(h[1]));
    }

    #[test]
    fn moving_panes_while_maximised_is_a_plain_layout_change() {
        // The app refuses to start a drag while maximised; the operation itself still keeps the tree sound.
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        assert!(move_pane(&mut state, h[1], h[2], Side::Left));
        check_tree(&state, 3);
    }
}
