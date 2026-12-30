// SPDX-License-Identifier: GPL-3.0-or-later
//! A draggable bar: the logic ([`GripState`], pure) and a single bar as a widget ([`Grip`], the
//! width handle of a dock). The split widget uses the logic for its dividers.
//!
//! A drag reports the distance between where the pointer wants the bar and where the bar was
//! laid out last (plus what was already reported since). So when the model refuses a move (a
//! minimum size) the bar stays and the next event asks again; nothing piles up.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::{Background, Color, Element, Event, Length, Point, Rectangle, Size};
use patina_layout::Axis;

/// What a bar tells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GripEvent {
    /// Pressed: a drag begins.
    Start,
    /// Move the bar by this many pixels along its axis.
    Drag(f32),
    /// Let go.
    End,
    /// Double click (no drag begins).
    Double,
}

/// The coordinate that matters for a bar along `axis`: a `Vertical` split has vertical bars that
/// move sideways.
pub fn along(axis: Axis, p: Point) -> f32 {
    match axis {
        Axis::Vertical => p.x,
        Axis::Horizontal => p.y,
    }
}

pub fn start_of(axis: Axis, r: Rectangle) -> f32 {
    along(axis, r.position())
}

/// The pointer shape over a bar.
pub fn cursor_for(axis: Axis) -> mouse::Interaction {
    match axis {
        Axis::Vertical => mouse::Interaction::ResizingHorizontally,
        Axis::Horizontal => mouse::Interaction::ResizingVertically,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GripState {
    /// Where in the bar it was grabbed, along the axis.
    grab: Option<f32>,
    /// Reported since the last layout.
    pending: f32,
}

impl GripState {
    pub fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// The pointer went down on the bar whose leading edge is at `origin`.
    pub fn press(&mut self, pointer: f32, origin: f32, double: bool) -> GripEvent {
        if double {
            self.grab = None;
            return GripEvent::Double;
        }
        self.grab = Some(pointer - origin);
        self.pending = 0.0;
        GripEvent::Start
    }

    /// The pointer moved; `origin` is the leading edge of the bar as laid out.
    pub fn moved(&mut self, pointer: f32, origin: f32) -> Option<GripEvent> {
        let grab = self.grab?;
        let delta = pointer - grab - (origin + self.pending);
        if !delta.is_finite() || delta.abs() < 0.01 {
            return None;
        }
        self.pending += delta;
        Some(GripEvent::Drag(delta))
    }

    /// What was reported since the last layout (the model may not show it yet).
    pub fn pending(&self) -> f32 {
        self.pending
    }

    /// Only `given` of the `asked` pixels of the last `Drag` were used (a minimum size).
    pub fn confirm(&mut self, asked: f32, given: f32) {
        self.pending += given - asked;
    }

    pub fn release(&mut self) -> Option<GripEvent> {
        self.grab.take().map(|_| GripEvent::End)
    }

    /// The tree was laid out again: the model has caught up with what was reported.
    pub fn relayout(&mut self) {
        self.pending = 0.0;
    }
}

/// One bar. `on` turns its events into messages.
pub struct Grip<'a, M> {
    axis: Axis,
    thickness: f32,
    /// A thin line in the middle while idle (the edge of a dock), if any.
    idle: Option<Color>,
    /// Colour of the bar while hovered and while held.
    hover: Color,
    held: Color,
    on: Box<dyn Fn(GripEvent) -> Option<M> + 'a>,
}

#[derive(Default)]
struct State {
    grip: GripState,
    hover: bool,
    last_click: Option<mouse::Click>,
}

pub fn grip<'a, M>(
    axis: Axis,
    thickness: f32,
    idle: Option<Color>,
    hover: Color,
    held: Color,
    on: impl Fn(GripEvent) -> Option<M> + 'a,
) -> Grip<'a, M> {
    Grip {
        axis,
        thickness,
        idle,
        hover,
        held,
        on: Box::new(on),
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Grip<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        match self.axis {
            Axis::Vertical => Size::new(Length::Fixed(self.thickness), Length::Fill),
            Axis::Horizontal => Size::new(Length::Fill, Length::Fixed(self.thickness)),
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        tree.state.downcast_mut::<State>().grip.relayout();
        layout::atomic(limits, self.size().width, self.size().height)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let origin = start_of(self.axis, bounds);
        let tell = |e: GripEvent, shell: &mut Shell<'_, M>| {
            if let Some(m) = (self.on)(e) {
                shell.publish(m);
            }
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(p) = cursor.position_over(bounds) {
                    let click = mouse::Click::new(p, mouse::Button::Left, state.last_click);
                    state.last_click = Some(click);
                    let double = click.kind() == mouse::click::Kind::Double;
                    let e = state.grip.press(along(self.axis, p), origin, double);
                    tell(e, shell);
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let hover = bounds.contains(*position);
                if hover != state.hover {
                    state.hover = hover;
                    shell.request_redraw();
                }
                if let Some(e) = state.grip.moved(along(self.axis, *position), origin) {
                    tell(e, shell);
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(e) = state.grip.release() {
                    tell(e, shell);
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if state.grip.dragging() || cursor.is_over(layout.bounds()) {
            cursor_for(self.axis)
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<State>();
        let c = if state.grip.dragging() {
            self.held
        } else if cursor.is_over(layout.bounds()) {
            self.hover
        } else {
            let Some(line) = self.idle else { return };
            let b = layout.bounds();
            let bounds = match self.axis {
                Axis::Vertical => Rectangle::new(
                    Point::new(b.center_x() - 0.5, b.y),
                    Size::new(1.0, b.height),
                ),
                Axis::Horizontal => {
                    Rectangle::new(Point::new(b.x, b.center_y() - 0.5), Size::new(b.width, 1.0))
                }
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds,
                    ..renderer::Quad::default()
                },
                Background::Color(line),
            );
            return;
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: layout.bounds(),
                ..renderer::Quad::default()
            },
            Background::Color(c),
        );
    }
}

impl<'a, M: 'a> From<Grip<'a, M>> for Element<'a, M> {
    fn from(g: Grip<'a, M>) -> Self {
        Element::new(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_follows_the_pointer_not_the_sum_of_events() {
        let mut g = GripState::default();
        assert_eq!(g.press(102.0, 100.0, false), GripEvent::Start);
        // Two moves before the model catches up: the second reports only the rest.
        assert_eq!(g.moved(112.0, 100.0), Some(GripEvent::Drag(10.0)));
        assert_eq!(g.moved(115.0, 100.0), Some(GripEvent::Drag(3.0)));
        // The model moved the bar by 13: no further report.
        g.relayout();
        assert_eq!(g.moved(115.0, 113.0), None);
    }

    #[test]
    fn a_refused_move_is_asked_again_not_lost() {
        let mut g = GripState::default();
        g.press(100.0, 100.0, false);
        assert_eq!(g.moved(60.0, 100.0), Some(GripEvent::Drag(-40.0)));
        g.relayout(); // the model kept the bar where it was
        assert_eq!(g.moved(60.0, 100.0), Some(GripEvent::Drag(-40.0)));
        // Back at the bar: nothing to do.
        g.relayout();
        assert_eq!(g.moved(100.0, 100.0), None);
    }

    #[test]
    fn a_clamped_report_keeps_the_account_straight() {
        let mut g = GripState::default();
        g.press(0.0, 0.0, false);
        assert_eq!(g.moved(30.0, 0.0), Some(GripEvent::Drag(30.0)));
        g.confirm(30.0, 0.0); // refused, no message, no relayout
        assert_eq!(g.moved(30.0, 0.0), Some(GripEvent::Drag(30.0)));
        g.confirm(30.0, 10.0); // only 10 was possible
        g.relayout();
        assert_eq!(g.moved(30.0, 10.0), Some(GripEvent::Drag(20.0)));
    }

    #[test]
    fn double_click_starts_no_drag_and_release_ends_one() {
        let mut g = GripState::default();
        assert_eq!(g.press(1.0, 0.0, true), GripEvent::Double);
        assert!(!g.dragging());
        assert_eq!(g.moved(50.0, 0.0), None);
        assert_eq!(g.release(), None);
        g.press(1.0, 0.0, false);
        assert_eq!(g.release(), Some(GripEvent::End));
        assert_eq!(g.release(), None);
    }

    #[test]
    fn non_finite_pointer_is_ignored() {
        let mut g = GripState::default();
        g.press(1.0, 0.0, false);
        assert_eq!(g.moved(f32::NAN, 0.0), None);
        assert_eq!(g.moved(f32::INFINITY, 0.0), None);
    }
}
