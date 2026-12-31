// SPDX-License-Identifier: GPL-3.0-or-later
//! The track and knob of a switch, drawn by Patina so the knob can slide: iced's toggler jumps.
//! The widget keeps the knob position in its own state and moves it towards the switch state
//! with every redraw; it asks for the next redraw only while the knob is on its way. With
//! reduced motion (or a duration of zero) the knob is where the state says, at once. The colours
//! come from a toggler style function, so existing switch styles keep their look and the
//! colours mix along with the knob.

use std::time::Instant;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{tree, Tree, Widget};
use iced::advanced::{Clipboard, Shell};
use iced::widget::toggler;
use iced::{mouse, window, Border, Color, Element, Event, Length, Rectangle, Size};

use super::tokens::tokens;
use crate::anim::mix;

type StyleFn<'a> = Box<dyn Fn(&iced::Theme, toggler::Status) -> toggler::Style + 'a>;

/// How far the knob is (0 off, 1 on) and when it was last moved.
struct State {
    position: f32,
    last: Option<Instant>,
}

/// A switch (track and knob, no label). Without `on_toggle` it is disabled.
pub struct Switch<'a, M> {
    on: bool,
    size: f32,
    on_toggle: Option<Box<dyn Fn(bool) -> M + 'a>>,
    style: StyleFn<'a>,
    hot: bool,
}

impl<'a, M> Switch<'a, M> {
    pub fn new(
        on: bool,
        size: f32,
        style: impl Fn(&iced::Theme, toggler::Status) -> toggler::Style + 'a,
    ) -> Self {
        Self {
            on,
            size,
            on_toggle: None,
            style: Box::new(style),
            hot: false,
        }
    }

    pub fn on_toggle(mut self, on_toggle: impl Fn(bool) -> M + 'a) -> Self {
        self.on_toggle = Some(Box::new(on_toggle));
        self
    }

    fn status(&self, is_toggled: bool) -> toggler::Status {
        if self.on_toggle.is_none() {
            toggler::Status::Disabled { is_toggled }
        } else if self.hot {
            toggler::Status::Hovered { is_toggled }
        } else {
            toggler::Status::Active { is_toggled }
        }
    }
}

/// The knob position after `elapsed` seconds of travel from `position` towards `target`, at a
/// speed that crosses the whole track in `duration` seconds (instantly for zero).
pub fn step(position: f32, target: f32, elapsed: f32, duration: f32) -> f32 {
    if duration <= 0.0 || elapsed >= duration {
        return target;
    }
    let travel = elapsed / duration;
    if position < target {
        (position + travel).min(target)
    } else {
        (position - travel).max(target)
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Switch<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            position: if self.on { 1.0 } else { 0.0 },
            last: None,
        })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Shrink, Length::Shrink)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(Size::new(2.0 * self.size, self.size))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let over = cursor.is_over(layout.bounds());
        if let Some(on_toggle) = &self.on_toggle {
            if matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                    | Event::Touch(iced::touch::Event::FingerPressed { .. })
            ) && over
            {
                shell.publish(on_toggle(!self.on));
                shell.capture_event();
            }
        }
        if over != self.hot {
            self.hot = over;
            shell.request_redraw();
        }
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let state = tree.state.downcast_mut::<State>();
            let target = if self.on { 1.0 } else { 0.0 };
            let duration = tokens().motion.base.as_secs_f32();
            // The first frame of a move only starts the clock.
            let elapsed = state.last.map_or(0.0, |last| {
                now.saturating_duration_since(last).as_secs_f32()
            });
            state.position = step(state.position, target, elapsed, duration);
            if (state.position - target).abs() > f32::EPSILON {
                state.last = Some(*now);
                shell.request_redraw();
            } else {
                state.last = None;
            }
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        match (cursor.is_over(layout.bounds()), self.on_toggle.is_some()) {
            (true, true) => mouse::Interaction::Pointer,
            (true, false) => mouse::Interaction::NotAllowed,
            _ => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let position = tree.state.downcast_ref::<State>().position;
        let off = (self.style)(theme, self.status(false));
        let on = (self.style)(theme, self.status(true));
        let pick = |a: &iced::Background, b: &iced::Background| match (a, b) {
            (iced::Background::Color(a), iced::Background::Color(b)) => {
                iced::Background::Color(mix(*a, *b, position))
            }
            _ => *if position >= 0.5 { b } else { a },
        };
        let bounds = layout.bounds();
        let radius = iced::border::Radius::new(bounds.height / 2.0);
        let edge: Color = mix(
            off.background_border_color,
            on.background_border_color,
            position,
        );
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: Border {
                    radius,
                    width: if position >= 0.5 {
                        on.background_border_width
                    } else {
                        off.background_border_width
                    },
                    color: edge,
                },
                ..renderer::Quad::default()
            },
            pick(&off.background, &on.background),
        );
        let padding = (on.padding_ratio * bounds.height).round();
        let knob = bounds.height - 2.0 * padding;
        let travel = bounds.width - bounds.height;
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + padding + travel * position,
                    y: bounds.y + padding,
                    width: knob,
                    height: knob,
                },
                border: Border {
                    radius,
                    ..Border::default()
                },
                ..renderer::Quad::default()
            },
            pick(&off.foreground, &on.foreground),
        );
    }
}

impl<'a, M: 'a> From<Switch<'a, M>> for Element<'a, M> {
    fn from(switch: Switch<'a, M>) -> Self {
        Element::new(switch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_moves_towards_the_target_and_stops_there() {
        assert_eq!(step(0.0, 1.0, 0.07, 0.14), 0.5);
        assert_eq!(step(1.0, 0.0, 0.07, 0.14), 0.5);
        assert_eq!(step(0.8, 1.0, 0.07, 0.14), 1.0);
        assert_eq!(step(0.3, 0.0, 0.07, 0.14), 0.0);
        assert_eq!(step(0.5, 0.5, 0.07, 0.14), 0.5);
    }

    #[test]
    fn reduced_motion_or_a_long_pause_puts_the_knob_there_at_once() {
        assert_eq!(step(0.0, 1.0, 0.0, 0.0), 1.0);
        assert_eq!(step(1.0, 0.0, 0.01, 0.0), 0.0);
        assert_eq!(step(0.0, 1.0, 5.0, 0.14), 1.0);
    }
}
