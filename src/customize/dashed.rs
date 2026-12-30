// SPDX-License-Identifier: GPL-3.0-or-later
//! A dashed rounded border around an element (the drop zones of customise mode). iced's borders
//! are solid, so the dashes are a stroke on a canvas over the content.

use iced::widget::canvas::{self, Frame, Geometry, LineDash, Path, Stroke};
use iced::widget::stack;
use iced::{mouse, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme};

struct Dash {
    color: Color,
    radius: f32,
}

impl<M> canvas::Program<M> for Dash {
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
        // Half a pixel in: the line of one pixel then lies inside the bounds.
        let size = Size::new(
            (bounds.width - 1.0).max(0.0),
            (bounds.height - 1.0).max(0.0),
        );
        let path = Path::rounded_rectangle(Point::new(0.5, 0.5), size, self.radius.into());
        frame.stroke(
            &path,
            Stroke {
                width: 1.0,
                line_dash: LineDash {
                    segments: &[5.0, 4.0],
                    offset: 0,
                },
                ..Stroke::default().with_color(self.color)
            },
        );
        vec![frame.into_geometry()]
    }
}

/// `content` with a dashed border of `color` over it.
pub fn dashed<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    color: Color,
    radius: f32,
) -> Element<'a, M> {
    stack![
        content.into(),
        canvas::Canvas::new(Dash { color, radius })
            .width(Length::Fill)
            .height(Length::Fill)
    ]
    .into()
}
