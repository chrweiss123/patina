// SPDX-License-Identifier: GPL-3.0-or-later
//! Geometry of the pane dividers.
//!
//! The pane grid hands every mouse press to the panes first and only then
//! checks for a divider, so a press in the divider's grab zone that also lands
//! on a terminal canvas would start a text selection and a resize at once. The
//! grab zone is `pane_spacing() + split_grab_margin()` wide and centred on the
//! gap; it reaches `split_grab_margin() / 2` into each neighbouring pane (plus up
//! to half a pixel of rounding). The pane's padding (`pane_padding_x/y()`, its 1 px
//! border included) is wider than that, so the grab zone, the resize cursor
//! (both use the same rectangle in iced) and the canvas never overlap. All
//! values follow the interface scale.

use crate::theme::dim;

/// Gap between panes in pixels (the draggable divider sits here); the panes
/// float on the window colour with this gap, as in the drafts.
pub fn pane_spacing() -> f32 {
    dim::pane_gap()
}

/// Extra grab area around a divider in pixels, half of it on each side.
pub fn split_grab_margin() -> f32 {
    dim::scaled(4.0)
}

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
    use iced::widget::pane_grid::{self, Axis};
    use iced::{Rectangle, Size};

    /// Half-open rectangles, as iced's hit tests use them.
    fn overlap(a: Rectangle, b: Rectangle) -> bool {
        a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
    }

    fn covers(outer: Rectangle, inner: Rectangle) -> bool {
        outer.x <= inner.x
            && outer.y <= inner.y
            && inner.x + inner.width <= outer.x + outer.width
            && inner.y + inner.height <= outer.y + outer.height
    }

    /// The canvas of a pane: the pane without its padding.
    fn canvas_of(r: Rectangle) -> Rectangle {
        Rectangle::new(
            iced::Point::new(r.x + pane_padding_x(), r.y + pane_padding_y()),
            Size::new(
                (r.width - 2.0 * pane_padding_x()).max(0.0),
                (r.height - 2.0 * pane_padding_y()).max(0.0),
            ),
        )
    }

    /// Three levels of splits: | then — in the right half, then | again below.
    fn grid(ratios: [f32; 3]) -> pane_grid::State<()> {
        let (mut state, first) = pane_grid::State::new(());
        let (right, s1) = state.split(Axis::Vertical, first, ()).unwrap();
        let (bottom, s2) = state.split(Axis::Horizontal, right, ()).unwrap();
        let (_, s3) = state.split(Axis::Vertical, bottom, ()).unwrap();
        for (split, ratio) in [s1, s2, s3].into_iter().zip(ratios) {
            state.resize(split, ratio);
        }
        state
    }

    /// Checks the grab zones against the canvases for windows of the given sizes
    /// (every `stride`-th of the sampled ones) at the current interface scale.
    fn check_grab_zones(stride: usize) -> usize {
        let ratios = [0.02, 0.1, 0.25, 0.333, 0.5, 0.618, 0.75, 0.9, 0.98];
        let mut checked = 0;
        // Fractional sizes occur with fractional scaling.
        for width in (0..60).step_by(stride).map(|i| 300.0 + i as f32 * 23.25) {
            for height in (0..12).step_by(stride).map(|i| 200.0 + i as f32 * 61.5) {
                // The same windows in design pixels: a larger interface needs a larger window.
                let size = Size::new(
                    width * crate::theme::dim::ui_scale(),
                    height * crate::theme::dim::ui_scale(),
                );
                for &a in &ratios {
                    for &b in &ratios {
                        let state = grid([a, b, 1.0 - a]);
                        let node = state.layout();
                        let panes = node.pane_regions(pane_spacing(), min_pane_size(), size);
                        let splits = node.split_regions(pane_spacing(), min_pane_size(), size);
                        for (axis, region, ratio) in splits.values() {
                            let grab = axis.split_line_bounds(
                                *region,
                                *ratio,
                                pane_spacing() + split_grab_margin(),
                            );
                            let gap = axis.split_line_bounds(*region, *ratio, pane_spacing());
                            assert!(
                                covers(grab, gap),
                                "the visible gap is grabbable: {grab:?} {gap:?}"
                            );
                            for pane in panes.values() {
                                let canvas = canvas_of(*pane);
                                assert!(
                                    !overlap(grab, canvas),
                                    "{size:?} {a} {b}: {grab:?} hits {canvas:?}"
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        checked
    }

    #[test]
    fn divider_grab_zone_never_reaches_a_canvas() {
        assert!(check_grab_zones(1) > 100_000);
    }

    #[test]
    fn divider_geometry_holds_at_other_interface_scales() {
        for percent in [70, 110, 125, 150, 175, 200] {
            crate::theme::dim::with_ui_scale(percent, || {
                assert!(check_grab_zones(4) > 5_000, "{percent}");
                check_padding_rules();
            });
        }
    }

    fn check_padding_rules() {
        // The border; the grab zone reaches half the margin plus rounding into the pane.
        for padding in [pane_padding_x(), pane_padding_y()] {
            assert!(padding >= crate::theme::dim::border_width());
            assert!(split_grab_margin() / 2.0 + 0.5 < padding);
        }
        // The gap itself is the grab area: it is at least as wide as the margin.
        assert!(pane_spacing() >= split_grab_margin());
        // The canvas corner lies outside the rounded corner's quarter circle:
        // one of its offsets reaches the radius.
        assert!(pane_padding_x() >= crate::theme::dim::radius_pane());
    }

    #[test]
    fn the_padding_keeps_the_border_and_a_margin() {
        check_padding_rules();
    }

    #[test]
    fn gap_matches_the_theme_dimension() {
        assert_eq!(pane_spacing(), crate::theme::dim::pane_gap());
        assert_eq!(pane_padding_x(), crate::theme::dim::pane_padding_x());
        assert_eq!(pane_padding_y(), crate::theme::dim::pane_padding_y());
    }
}
