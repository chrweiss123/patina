// SPDX-License-Identifier: GPL-3.0-or-later
//! The window colour around and between the panes while the pane bodies are see-through
//! (see `theme::surface`).
//!
//! The window itself is cleared to nothing then, so the gaps need their own paint: a canvas
//! behind the pane grid fills its area with the window colour and leaves a rounded hole
//! where each pane is. The holes come from the same calculation the pane grid lays its
//! panes out with (`pane_regions` of its layout), so they line up with the panes.

use iced::widget::canvas::{self, fill, Fill, Frame, Geometry, Path, Program};
use iced::widget::pane_grid;
use iced::{mouse, Point, Rectangle, Renderer, Size, Theme};

use crate::theme;

/// The gap canvas of one tab's grid.
pub struct Gaps {
    /// The grid's layout (a copy: it is small).
    pub layout: pane_grid::Node,
    /// One pane fills the grid.
    pub maximized: bool,
    /// Space between the panes.
    pub spacing: f32,
    /// The smallest pane side the grid allows.
    pub min_size: f32,
    /// The space between the canvas edge and the grid: left, top, right, bottom.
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
        let regions: Vec<Rectangle> = if self.maximized {
            vec![Rectangle::new(Point::ORIGIN, inner)]
        } else {
            self.layout
                .pane_regions(self.spacing, self.min_size, inner)
                .into_values()
                .collect()
        };
        regions
            .into_iter()
            .map(|region| Rectangle {
                x: region.x + left,
                y: region.y + top,
                ..region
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
    use iced::widget::pane_grid::{Axis, Configuration, State};

    fn gaps(state: &State<()>, maximized: bool) -> Gaps {
        Gaps {
            layout: state.layout().clone(),
            maximized,
            spacing: 8.0,
            min_size: 60.0,
            padding: [8.0, 0.0, 8.0, 8.0],
        }
    }

    #[test]
    fn the_holes_are_where_the_panes_are() {
        let size = Size::new(1016.0, 608.0);
        // One pane: the whole grid inside the padding.
        let (one, _) = State::new(());
        assert_eq!(
            gaps(&one, false).holes(size),
            [Rectangle::new(
                Point::new(8.0, 0.0),
                Size::new(1000.0, 600.0)
            )]
        );
        // Two panes side by side: the spacing between them stays.
        let two = State::with_configuration(Configuration::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(Configuration::Pane(())),
            b: Box::new(Configuration::Pane(())),
        });
        let holes = gaps(&two, false).holes(size);
        assert_eq!(holes.len(), 2);
        assert_eq!(holes[0].x, 8.0);
        assert_eq!(holes[1].x + holes[1].width, 1008.0);
        assert!((holes[1].x - (holes[0].x + holes[0].width) - 8.0).abs() < 0.01);
        // Three panes: the same regions the grid gives its panes, moved by the padding.
        let three = State::with_configuration(Configuration::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(Configuration::Pane(())),
            b: Box::new(Configuration::Split {
                axis: Axis::Horizontal,
                ratio: 0.3,
                a: Box::new(Configuration::Pane(())),
                b: Box::new(Configuration::Pane(())),
            }),
        });
        let holes = gaps(&three, false).holes(size);
        let regions: Vec<Rectangle> = three
            .layout()
            .pane_regions(8.0, 60.0, Size::new(1000.0, 600.0))
            .into_values()
            .collect();
        assert_eq!(holes.len(), 3);
        for (hole, region) in holes.iter().zip(&regions) {
            assert_eq!((hole.x, hole.y), (region.x + 8.0, region.y));
            assert_eq!(hole.size(), region.size());
        }
        // A maximised pane fills the grid alone.
        assert_eq!(
            gaps(&three, true).holes(size),
            gaps(&one, false).holes(size)
        );
        // A canvas smaller than its padding has an empty hole, no negative one.
        let tiny = gaps(&one, false).holes(Size::new(4.0, 4.0));
        assert_eq!(tiny[0].size(), Size::new(0.0, 0.0));
    }
}
