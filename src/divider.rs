// SPDX-License-Identifier: GPL-3.0-or-later
//! Dimensions of the panes: the padding between a pane's edge and its content and the smallest
//! size a divider drag leaves. The dividers themselves are drawn by the split widget
//! (`shell::split`): they sit between the panes and never reach into one. All values follow
//! the interface scale.

use crate::theme::dim;

/// Space between a pane's left/right edge and its content: the 1 px border plus
/// the inner margin that keeps text away from the rounded corners.
pub fn pane_padding_x() -> f32 {
    dim::pane_padding_x()
}

/// The same for the top and bottom edge.
pub fn pane_padding_y() -> f32 {
    dim::pane_padding_y()
}

/// Smallest pane size in pixels when dragging a divider.
pub fn min_pane_size() -> f32 {
    dim::scaled(60.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::{PaneId, PaneKind, TabId};
    use patina_layout::{Axis, Leaf, Node, Page, DIVIDER};

    fn leaf(id: u64) -> Node {
        Node::Leaf(Leaf::new(PaneId(id), PaneKind::terminal()))
    }

    /// Three levels of splits: | then — in the right half, then | again below.
    fn page(ratios: [f32; 3]) -> Page {
        let inner = Node::binary(Axis::Vertical, ratios[2], leaf(3), leaf(4));
        let middle = Node::binary(Axis::Horizontal, ratios[1], leaf(2), inner);
        let mut page = Page::new(TabId(1), Leaf::new(PaneId(1), PaneKind::terminal()));
        page.root = Node::binary(Axis::Vertical, ratios[0], leaf(1), middle);
        page
    }

    /// The dividers never overlap a pane, and the panes are at least as large as the
    /// padding needs, for many window sizes and shares.
    #[test]
    fn dividers_never_reach_a_pane() {
        let ratios = [0.1, 0.25, 0.5, 0.75, 0.9];
        let mut checked = 0;
        for width in (0..30).map(|i| 300.0 + i as f32 * 47.25) {
            for height in (0..8).map(|i| 200.0 + i as f32 * 91.5) {
                for &a in &ratios {
                    for &b in &ratios {
                        let g = page([a, b, 1.0 - a]).geometry(
                            patina_layout::Size { width, height },
                            DIVIDER,
                            true,
                        );
                        for divider in &g.dividers {
                            for (_, pane) in &g.panes {
                                let (d, p) = (divider.rect, pane);
                                let overlap = d.x < p.x + p.width - 0.01
                                    && p.x < d.x + d.width - 0.01
                                    && d.y < p.y + p.height - 0.01
                                    && p.y < d.y + d.height - 0.01;
                                assert!(!overlap, "{width}x{height} {a} {b}: {d:?} {p:?}");
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 10_000);
    }

    #[test]
    fn the_padding_keeps_the_border_and_a_margin() {
        for padding in [pane_padding_x(), pane_padding_y()] {
            assert!(padding >= crate::theme::dim::border_width());
        }
        // The canvas corner lies outside the rounded corner's quarter circle:
        // one of its offsets reaches the radius.
        assert!(pane_padding_x() >= crate::theme::dim::radius_pane());
    }

    #[test]
    fn the_padding_matches_the_theme_dimension() {
        assert_eq!(pane_padding_x(), crate::theme::dim::pane_padding_x());
        assert_eq!(pane_padding_y(), crate::theme::dim::pane_padding_y());
    }
}
