// SPDX-License-Identifier: GPL-3.0-or-later
//! Dragging a pane (by its header): [`DragTracker`] (pure) and the [`DragSource`] wrapper.
//!
//! A press that no child took becomes a drag after [`THRESHOLD`] pixels; the wrapper then
//! tells [`ShellMsg::DragMove`] on every move, [`ShellMsg::DragEnd`] on release and
//! [`ShellMsg::DragCancel`] on Escape. What the drop does is decided by the app with
//! [`super::drop_overlay`].

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::keyboard::{self, key};
use iced::{Element, Event, Length, Point, Rectangle, Size};

use super::split::Sink;
use super::{Payload, ShellMsg};

/// Pixels the pointer must travel before a press is a drag, not a click.
pub const THRESHOLD: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Dragging, pointer here.
    Move(Point),
    /// Let go here.
    End(Point),
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DragTracker {
    pressed_at: Option<Point>,
    last: Point,
    dragging: bool,
}

impl DragTracker {
    pub fn press(&mut self, p: Point) {
        self.pressed_at = Some(p);
        self.last = p;
        self.dragging = false;
    }

    pub fn dragging(&self) -> bool {
        self.dragging
    }

    pub fn pressed(&self) -> bool {
        self.pressed_at.is_some()
    }

    pub fn moved(&mut self, p: Point) -> Option<Step> {
        let from = self.pressed_at?;
        self.last = p;
        if !self.dragging && from.distance(p) >= THRESHOLD {
            self.dragging = true;
        }
        self.dragging.then_some(Step::Move(p))
    }

    pub fn release(&mut self) -> Option<Step> {
        let was = self.dragging;
        self.pressed_at = None;
        self.dragging = false;
        was.then_some(Step::End(self.last))
    }

    pub fn cancel(&mut self) -> Option<Step> {
        let was = self.dragging;
        self.pressed_at = None;
        self.dragging = false;
        was.then_some(Step::Cancel)
    }
}

pub struct DragSource<'a, M> {
    content: Element<'a, M>,
    payload: Payload,
    sink: Sink<'a, M>,
}

/// `content` as a handle for dragging `payload`.
pub fn drag_source<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    payload: Payload,
    sink: Sink<'a, M>,
) -> DragSource<'a, M> {
    DragSource {
        content: content.into(),
        payload,
        sink,
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for DragSource<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<DragTracker>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(DragTracker::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let tracker = *tree.state.downcast_ref::<DragTracker>();
        // While dragging the content sees no mouse (a button under the pointer stays quiet).
        if !(tracker.dragging() && matches!(event, Event::Mouse(_))) {
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        let t = tree.state.downcast_mut::<DragTracker>();
        let step = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if !shell.is_event_captured() =>
            {
                if let Some(p) = cursor.position_over(layout.bounds()) {
                    t.press(p);
                }
                None
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => t.moved(*position),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => t.release(),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => t.cancel(),
            _ => None,
        };
        if let Some(step) = step {
            let payload = self.payload.clone();
            shell.publish((self.sink)(match step {
                Step::Move(pos) => ShellMsg::DragMove { payload, pos },
                Step::End(pos) => ShellMsg::DragEnd { payload, pos },
                Step::Cancel => ShellMsg::DragCancel,
            }));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<DragTracker>().dragging() {
            return mouse::Interaction::Grabbing;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }
}

impl<'a, M: 'a> From<DragSource<'a, M>> for Element<'a, M> {
    fn from(d: DragSource<'a, M>) -> Self {
        Element::new(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32) -> Point {
        Point::new(x, y)
    }

    #[test]
    fn a_click_is_no_drag() {
        let mut t = DragTracker::default();
        t.press(p(10.0, 10.0));
        assert_eq!(t.moved(p(12.0, 11.0)), None);
        assert_eq!(t.release(), None);
    }

    #[test]
    fn past_the_threshold_it_drags_and_ends_where_it_let_go() {
        let mut t = DragTracker::default();
        t.press(p(0.0, 0.0));
        assert_eq!(t.moved(p(3.0, 0.0)), None);
        assert_eq!(t.moved(p(6.0, 0.0)), Some(Step::Move(p(6.0, 0.0))));
        // once dragging, a move back near the start is still a drag
        assert_eq!(t.moved(p(1.0, 0.0)), Some(Step::Move(p(1.0, 0.0))));
        assert_eq!(t.release(), Some(Step::End(p(1.0, 0.0))));
        assert!(!t.pressed());
    }

    #[test]
    fn moves_without_a_press_and_escape_are_quiet() {
        let mut t = DragTracker::default();
        assert_eq!(t.moved(p(100.0, 100.0)), None);
        assert_eq!(t.cancel(), None);
        t.press(p(0.0, 0.0));
        t.moved(p(20.0, 0.0));
        assert_eq!(t.cancel(), Some(Step::Cancel));
        assert_eq!(t.release(), None);
    }
}
