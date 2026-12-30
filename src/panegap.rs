// SPDX-License-Identifier: GPL-3.0-or-later
//! The window colour around and between the panes while the pane bodies are see-through
//! (see `theme::surface`).
//!
//! The window itself is cleared to nothing then, so the gaps need their own paint: a canvas
//! behind the panes fills its area with the window colour and leaves a rounded hole where
//! each pane is. The holes come from the same calculation the split widgets lay the panes
//! out with (`Page::geometry`), so they line up with the panes.

use iced::widget::canvas::{self, fill, Fill, Frame, Geometry, Path, Program};
use iced::{mouse, Point, Rectangle, Renderer, Size, Theme};
use patina_layout::{Page, DIVIDER};

use crate::theme;

/// The gap canvas of one tab's panes.
pub struct Gaps {
    /// The page of the tab (a copy: it is small).
    pub page: Page,
    /// The space between the canvas edge and the panes: left, top, right, bottom.
    pub padding: [f32; 4],
}

impl Gaps {
    /// The pane rectangles in a canvas of `size`.
    pub fn holes(&self, size: Size) -> Vec<Rectangle> {
        let [left, top, right, bottom] = self.padding;
        let inner = Size::new(
            (size.width - left - right).max(0.0),
            (size.height - top - bottom).max(0.0),
        );
        // A zoomed pane has the area alone.
        let area = patina_layout::Size {
            width: inner.width,
            height: inner.height,
        };
        let geometry = self.page.geometry(area, DIVIDER, true);
        geometry
            .panes
            .iter()
            .map(|(_, r)| Rectangle {
                x: r.x + left,
                y: r.y + top,
                width: r.width,
                height: r.height,
            })
            .collect()
    }
}

impl<Message> Program<Message> for Gaps {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let radius = theme::dim::radius_pane();
        let path = Path::new(|builder| {
            builder.rectangle(Point::ORIGIN, bounds.size());
            for hole in self.holes(bounds.size()) {
                builder.rounded_rectangle(hole.position(), hole.size(), radius.into());
            }
        });
        frame.fill(
            &path,
            Fill {
                style: canvas::Style::Solid(theme::tokens().window),
                rule: fill::Rule::EvenOdd,
            },
        );
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::{Axis, Panes};

    fn gaps(panes: &Panes<()>) -> Gaps {
        Gaps {
            page: panes.page().clone(),
            padding: [8.0, 0.0, 8.0, 8.0],
        }
    }

    /// Panes 0 | 1, and 2 below 1 when `three`.
    fn panes(n: u64) -> Panes<()> {
        let mut panes = Panes::new(0, ());
        if n > 1 {
            panes.split(Axis::Vertical, 0, 1, ()).unwrap();
        }
        if n > 2 {
            panes.split(Axis::Horizontal, 1, 2, ()).unwrap();
        }
        panes
    }

    #[test]
    fn the_holes_are_where_the_panes_are() {
        let size = Size::new(1016.0, 608.0);
        // One pane: the whole area inside the padding.
        assert_eq!(
            gaps(&panes(1)).holes(size),
            [Rectangle::new(
                Point::new(8.0, 0.0),
                Size::new(1000.0, 600.0)
            )]
        );
        // Two panes side by side: the divider between them stays.
        let holes = gaps(&panes(2)).holes(size);
        assert_eq!(holes.len(), 2);
        assert_eq!(holes[0].x, 8.0);
        assert_eq!(holes[1].x + holes[1].width, 1008.0);
        assert!((holes[1].x - (holes[0].x + holes[0].width) - DIVIDER).abs() < 0.01);
        // Three panes: the rectangles the layout gives them, moved by the padding.
        let three = panes(3);
        let holes = gaps(&three).holes(size);
        let geometry = three.page().geometry(
            patina_layout::Size {
                width: 1000.0,
                height: 600.0,
            },
            DIVIDER,
            true,
        );
        assert_eq!(holes.len(), 3);
        for (hole, (_, rect)) in holes.iter().zip(&geometry.panes) {
            assert_eq!((hole.x, hole.y), (rect.x + 8.0, rect.y));
            assert_eq!((hole.width, hole.height), (rect.width, rect.height));
        }
        // A zoomed pane fills the area alone.
        let mut zoomed = panes(3);
        assert!(zoomed.maximize(1));
        assert_eq!(gaps(&zoomed).holes(size), gaps(&panes(1)).holes(size));
        // A canvas smaller than its padding has an empty hole, no negative one.
        let tiny = gaps(&panes(1)).holes(Size::new(4.0, 4.0));
        assert_eq!(tiny[0].size(), Size::new(0.0, 0.0));
    }
}
