// SPDX-License-Identifier: GPL-3.0-or-later
//! Changing the arrangement of the panes of one tab: moving a pane next to
//! another one, swapping two panes, and showing a single pane ("maximise").
//!
//! These are pure layout operations on the pane tree (`pane_grid::State`): the
//! panes themselves, with their sessions, stay alive and keep their handles;
//! only their places in the tree change. So the focused pane, the broadcast
//! membership and every other per-pane state are untouched.
//!
//! Maximising is a view state of the grid, not part of the layout: the full tree
//! stays in the state (and in the saved session), the grid just shows one pane
//! and hides the dividers. Hidden panes are not laid out, so they get no size
//! event and their terminals keep the size they had; they keep receiving output.

use iced::widget::pane_grid::{Direction, Edge, Pane, Region, State};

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
/// split is even (ratio 0.5). Returns whether anything changed; nothing happens
/// (and nothing is lost) if the panes are the same, one of them does not exist, or
/// there is no other pane.
pub fn move_pane<T>(state: &mut State<T>, src: Pane, dst: Pane, side: Side) -> bool {
    if !movable(state, src, dst) {
        return false;
    }
    state.split_with(dst, src, Region::Edge(side.into()));
    true
}

/// Exchanges the places of two panes. Returns whether anything changed.
pub fn swap_panes<T>(state: &mut State<T>, a: Pane, b: Pane) -> bool {
    if !movable(state, a, b) {
        return false;
    }
    state.swap(a, b);
    true
}

/// Exchanges `pane` with its neighbour in `direction` (the one focus moves to). The pane
/// keeps its content and stays the focused one: only the places change. Returns false, and
/// changes nothing, at the edge of the layout and with a single pane.
pub fn swap_with_neighbour<T>(state: &mut State<T>, pane: Pane, direction: Direction) -> bool {
    match state.adjacent(pane, direction) {
        Some(neighbour) => swap_panes(state, pane, neighbour),
        None => false,
    }
}

/// Carries out a drop of `src` on `dst`.
pub fn drop_pane<T>(state: &mut State<T>, src: Pane, dst: Pane, zone: Zone) -> bool {
    match zone {
        Zone::Edge(side) => move_pane(state, src, dst, side),
        Zone::Center => swap_panes(state, src, dst),
    }
}

/// Both panes exist, differ, and the tab has more than one pane.
fn movable<T>(state: &State<T>, a: Pane, b: Pane) -> bool {
    a != b && state.len() > 1 && state.get(a).is_some() && state.get(b).is_some()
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
pub fn toggle_maximise<T>(state: &mut State<T>, focus: Pane) -> Maximise {
    if state.maximized().is_some() {
        state.restore();
        Maximise::Restored
    } else if state.len() > 1 && state.get(focus).is_some() {
        state.maximize(focus);
        Maximise::Shown
    } else {
        Maximise::Unchanged
    }
}

/// Brings the other panes back if the maximised pane is not `focus` any more, or
/// if a single pane is left. Returns whether the layout was restored.
pub fn settle_maximise<T>(state: &mut State<T>, focus: Pane) -> bool {
    match state.maximized() {
        Some(shown) if shown != focus || state.len() <= 1 => {
            state.restore();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_state::leaf_handles as leaves;
    use iced::widget::pane_grid::{Axis, Node};

    /// A tab with `n` panes whose content is a number (the pane's identity, like a session).
    fn tab(n: usize) -> (State<usize>, Vec<Pane>) {
        let (mut state, first) = State::new(0usize);
        let mut handles = vec![first];
        for i in 1..n {
            let target = handles[(i * 7) % handles.len()];
            let axis = if i % 2 == 0 {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            let (pane, _) = state.split(axis, target, i).unwrap();
            handles.push(pane);
        }
        (state, handles)
    }

    fn contents(state: &State<usize>) -> Vec<usize> {
        let mut all: Vec<usize> = state.iter().map(|(_, value)| *value).collect();
        all.sort_unstable();
        all
    }

    /// The tree is well formed: every pane exactly once, every ratio inside (0, 1).
    fn check_tree(state: &State<usize>, expected: usize) {
        let mut seen = leaves(state.layout());
        assert_eq!(seen.len(), expected);
        assert_eq!(state.len(), expected);
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), expected, "a pane appears twice");
        for handle in &seen {
            assert!(state.get(*handle).is_some());
        }
        fn ratios(node: &Node) {
            if let Node::Split { ratio, a, b, .. } = node {
                assert!(*ratio > 0.0 && *ratio < 1.0, "ratio {ratio}");
                ratios(a);
                ratios(b);
            }
        }
        ratios(state.layout());
        assert_eq!(
            contents(state),
            (0..expected).collect::<Vec<_>>(),
            "contents changed"
        );
    }

    /// The split that holds `pane` as a direct child: (axis, ratio, pane is the first child, the other child).
    fn parent(node: &Node, pane: Pane) -> Option<(Axis, f32, bool, Node)> {
        match node {
            Node::Pane(_) => None,
            Node::Split {
                axis, ratio, a, b, ..
            } => {
                if matches!(**a, Node::Pane(p) if p == pane) {
                    return Some((*axis, *ratio, true, (**b).clone()));
                }
                if matches!(**b, Node::Pane(p) if p == pane) {
                    return Some((*axis, *ratio, false, (**a).clone()));
                }
                parent(a, pane).or_else(|| parent(b, pane))
            }
        }
    }

    #[test]
    fn a_pane_swaps_with_its_neighbour_in_the_direction() {
        // Two panes side by side: 0 | 1.
        let (mut state, first) = State::new(0usize);
        let (second, _) = state.split(Axis::Vertical, first, 1).unwrap();
        assert!(swap_with_neighbour(&mut state, first, Direction::Right));
        assert_eq!(
            state.adjacent(first, Direction::Left),
            Some(second),
            "the first pane is on the right now"
        );
        assert_eq!(
            state.get(first),
            Some(&0),
            "the pane keeps its content, so the focus follows it"
        );
        // At the edge nothing happens.
        assert!(!swap_with_neighbour(&mut state, first, Direction::Right));
        assert!(!swap_with_neighbour(&mut state, first, Direction::Up));
        assert!(!swap_with_neighbour(&mut state, first, Direction::Down));
        // And back.
        assert!(swap_with_neighbour(&mut state, first, Direction::Left));
        assert_eq!(state.adjacent(first, Direction::Right), Some(second));
        check_tree(&state, 2);
    }

    #[test]
    fn moving_with_a_single_pane_does_nothing() {
        let (mut state, only) = State::new(0usize);
        for direction in [
            Direction::Left,
            Direction::Right,
            Direction::Up,
            Direction::Down,
        ] {
            assert!(!swap_with_neighbour(&mut state, only, direction));
        }
        check_tree(&state, 1);
    }

    #[test]
    fn moving_in_a_larger_layout_swaps_with_the_pane_focus_would_go_to() {
        let (mut state, handles) = tab(5);
        for &pane in &handles {
            for direction in [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ] {
                let neighbour = state.adjacent(pane, direction);
                let content = *state.get(pane).unwrap();
                let before = leaves(state.layout());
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
                    leaves(state.layout()),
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
            let (found_axis, ratio, src_first, other) =
                parent(state.layout(), src).expect("src has a parent");
            assert_eq!(found_axis, axis, "{side:?}");
            assert_eq!(src_first, first, "{side:?}");
            assert_eq!(ratio, 0.5);
            assert!(
                matches!(other, Node::Pane(p) if p == dst),
                "{side:?}: the sibling is the target"
            );
            // The contents still belong to the same handles.
            assert_eq!(*state.get(src).unwrap(), 3);
            assert_eq!(*state.get(dst).unwrap(), 0);
        }
    }

    #[test]
    fn two_panes_trade_places_and_axes() {
        let (mut state, handles) = tab(2);
        let (a, b) = (handles[0], handles[1]);
        // [a | b] -> a above b.
        assert!(move_pane(&mut state, a, b, Side::Top));
        check_tree(&state, 2);
        let (axis, _, first, _) = parent(state.layout(), a).unwrap();
        assert_eq!((axis, first), (Axis::Horizontal, true));
        // Moving a to the right of b gives [b | a].
        assert!(move_pane(&mut state, a, b, Side::Right));
        let (axis, _, first, _) = parent(state.layout(), a).unwrap();
        assert_eq!((axis, first), (Axis::Vertical, false));
        check_tree(&state, 2);
    }

    #[test]
    fn a_pane_moved_out_of_a_nested_split_collapses_it() {
        // [0 | [1 / [2 | 3]]]: moving 3 away leaves [0 | [1 / 2]].
        let (mut state, h) = State::new(0usize);
        let (p1, _) = state.split(Axis::Vertical, h, 1).unwrap();
        let (p2, _) = state.split(Axis::Horizontal, p1, 2).unwrap();
        let (p3, _) = state.split(Axis::Vertical, p2, 3).unwrap();
        let splits_before = state.layout().splits().count();
        assert!(move_pane(&mut state, p3, h, Side::Bottom));
        check_tree(&state, 4);
        // One split went away with the old place, one was made for the new one.
        assert_eq!(state.layout().splits().count(), splits_before);
        let (axis, _, _, other) = parent(state.layout(), p2).unwrap();
        assert_eq!(axis, Axis::Horizontal);
        assert!(matches!(other, Node::Pane(p) if p == p1));
        let (axis, _, first, other) = parent(state.layout(), p3).unwrap();
        assert_eq!((axis, first), (Axis::Horizontal, false));
        assert!(matches!(other, Node::Pane(p) if p == h));
    }

    #[test]
    fn swapping_exchanges_the_places_only() {
        let (mut state, h) = tab(4);
        let before = leaves(state.layout());
        assert!(swap_panes(&mut state, h[1], h[3]));
        check_tree(&state, 4);
        let after = leaves(state.layout());
        let mut expected = before.clone();
        let (i, j) = (
            before.iter().position(|p| *p == h[1]).unwrap(),
            before.iter().position(|p| *p == h[3]).unwrap(),
        );
        expected.swap(i, j);
        assert_eq!(after, expected);
        // Swapping back restores the layout.
        assert!(swap_panes(&mut state, h[3], h[1]));
        assert_eq!(leaves(state.layout()), before);
    }

    #[test]
    fn swapping_keeps_the_ratios_of_the_places() {
        let (mut state, h) = State::new(0usize);
        let (p1, split) = state.split(Axis::Vertical, h, 1).unwrap();
        state.resize(split, 0.3);
        assert!(swap_panes(&mut state, h, p1));
        match state.layout() {
            Node::Split { ratio, .. } => assert_eq!(*ratio, 0.3),
            Node::Pane(_) => panic!("split expected"),
        }
        check_tree(&state, 2);
    }

    #[test]
    fn nothing_happens_for_itself_unknown_panes_or_a_single_pane() {
        let (mut state, h) = tab(3);
        let before = leaves(state.layout());
        for side in [Side::Left, Side::Right, Side::Top, Side::Bottom] {
            assert!(!move_pane(&mut state, h[1], h[1], side));
        }
        assert!(!swap_panes(&mut state, h[2], h[2]));
        assert_eq!(leaves(state.layout()), before);
        check_tree(&state, 3);

        let (mut single, only) = State::new(0usize);
        assert!(!move_pane(&mut single, only, only, Side::Left));
        assert!(!swap_panes(&mut single, only, only));
        check_tree(&single, 1);
    }

    #[test]
    fn a_pane_that_is_not_in_the_tab_changes_nothing() {
        let (mut state, h) = tab(3);
        // A handle from another grid that does not exist here.
        let (_, handles) = tab(6);
        let stranger = handles[5];
        assert!(state.get(stranger).is_none());
        let before = leaves(state.layout());
        assert!(!move_pane(&mut state, stranger, h[0], Side::Left));
        assert!(!move_pane(&mut state, h[0], stranger, Side::Left));
        assert!(!swap_panes(&mut state, stranger, h[0]));
        assert_eq!(leaves(state.layout()), before);
        check_tree(&state, 3);
    }

    #[test]
    fn drops_follow_the_zone() {
        let (mut state, h) = tab(3);
        assert!(drop_pane(&mut state, h[0], h[2], Zone::Center));
        check_tree(&state, 3);
        assert!(drop_pane(&mut state, h[0], h[1], Zone::Edge(Side::Left)));
        check_tree(&state, 3);
        let (axis, _, first, _) = parent(state.layout(), h[0]).unwrap();
        assert_eq!((axis, first), (Axis::Vertical, true));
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
                    // Every handle still carries its own content.
                    for (i, handle) in handles.iter().enumerate() {
                        assert_eq!(*state.get(*handle).unwrap(), i);
                    }
                }
            }
        }
    }

    #[test]
    fn maximise_toggles_and_keeps_the_layout() {
        let (mut state, h) = tab(3);
        let before = leaves(state.layout());
        assert_eq!(toggle_maximise(&mut state, h[1]), Maximise::Shown);
        assert_eq!(state.maximized(), Some(h[1]));
        // The full tree is still there (the saved session uses it).
        assert_eq!(leaves(state.layout()), before);
        assert_eq!(toggle_maximise(&mut state, h[1]), Maximise::Restored);
        assert_eq!(state.maximized(), None);
        assert_eq!(leaves(state.layout()), before);
        check_tree(&state, 3);
    }

    #[test]
    fn a_lone_pane_cannot_be_maximised() {
        let (mut state, only) = State::new(0usize);
        assert_eq!(toggle_maximise(&mut state, only), Maximise::Unchanged);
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
        let _ = state.split(Axis::Vertical, h[0], 9).unwrap();
        assert_eq!(state.maximized(), None);
        assert_eq!(state.len(), 4);
    }

    #[test]
    fn closing_another_pane_keeps_it_maximised_until_one_is_left() {
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        state.close(h[1]);
        assert!(!settle_maximise(&mut state, h[0]));
        assert_eq!(state.maximized(), Some(h[0]));
        state.close(h[2]);
        assert!(settle_maximise(&mut state, h[0]));
        assert_eq!(state.maximized(), None);
    }

    #[test]
    fn moving_the_focus_away_restores() {
        let (mut state, h) = tab(3);
        toggle_maximise(&mut state, h[0]);
        assert!(!settle_maximise(&mut state, h[0]));
        assert!(settle_maximise(&mut state, h[1]));
        assert_eq!(state.maximized(), None);
        assert!(!settle_maximise(&mut state, h[1]));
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
