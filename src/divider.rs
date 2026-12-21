// SPDX-License-Identifier: GPL-3.0-or-later
//! Geometry of the pane dividers.
//!
//! The pane grid hands every mouse press to the panes first and only then
//! checks for a divider, so a press in the divider's grab zone that also lands
//! on a terminal canvas would start a text selection and a resize at once. The
//! grab zone is `PANE_SPACING + SPLIT_GRAB_MARGIN` wide and centred on the
//! gap; it reaches `SPLIT_GRAB_MARGIN / 2` into each neighbouring pane (plus up
//! to half a pixel of rounding). The pane's padding (`PANE_PADDING`, its 1 px
//! border included) is wider than that, so the grab zone, the resize cursor
//! (both use the same rectangle in iced) and the canvas never overlap.

/// Gap between panes in pixels (the draggable divider sits here).
pub const PANE_SPACING: f32 = 4.0;
/// Extra grab area around a divider in pixels, half of it on each side.
pub const SPLIT_GRAB_MARGIN: f32 = 4.0;
/// Space between a pane's edge and its content: the 1 px border plus room that
/// keeps the canvas out of the divider's grab zone.
pub const PANE_PADDING: f32 = 3.0;
/// Smallest pane size in pixels when dragging a divider.
pub const MIN_PANE_SIZE: f32 = 60.0;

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

    fn shrink(r: Rectangle, by: f32) -> Rectangle {
        Rectangle::new(
            iced::Point::new(r.x + by, r.y + by),
            Size::new((r.width - 2.0 * by).max(0.0), (r.height - 2.0 * by).max(0.0)),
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

    #[test]
    fn divider_grab_zone_never_reaches_a_canvas() {
        let ratios = [0.02, 0.1, 0.25, 0.333, 0.5, 0.618, 0.75, 0.9, 0.98];
        let mut checked = 0;
        // Fractional sizes occur with fractional scaling.
        for width in (0..60).map(|i| 300.0 + i as f32 * 23.25) {
            for height in (0..12).map(|i| 200.0 + i as f32 * 61.5) {
                let size = Size::new(width, height);
                for &a in &ratios {
                    for &b in &ratios {
                        let state = grid([a, b, 1.0 - a]);
                        let node = state.layout();
                        let panes = node.pane_regions(PANE_SPACING, MIN_PANE_SIZE, size);
                        let splits = node.split_regions(PANE_SPACING, MIN_PANE_SIZE, size);
                        for (axis, region, ratio) in splits.values() {
                            let grab = axis.split_line_bounds(*region, *ratio, PANE_SPACING + SPLIT_GRAB_MARGIN);
                            let gap = axis.split_line_bounds(*region, *ratio, PANE_SPACING);
                            assert!(covers(grab, gap), "the visible gap is grabbable: {grab:?} {gap:?}");
                            for pane in panes.values() {
                                let canvas = shrink(*pane, PANE_PADDING);
                                assert!(!overlap(grab, canvas), "{size:?} {a} {b}: {grab:?} hits {canvas:?}");
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000);
    }

    #[test]
    fn the_padding_keeps_the_border_and_a_margin() {
        // 1 px border; the grab zone reaches half the margin plus rounding into the pane.
        assert!(PANE_PADDING >= 1.0);
        assert!(SPLIT_GRAB_MARGIN / 2.0 + 0.5 < PANE_PADDING);
    }
}
