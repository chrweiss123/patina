// SPDX-License-Identifier: GPL-3.0-or-later
//! The drop target of one bar in customise mode: a row of chips that tells where a dragged item
//! would land. While a drag is on it reports `(bar, index)` when the pointer moves over the row
//! and `None` when it leaves; the drop itself is `ShellMsg::DragEnd` of the dragged item.
//!
//! The row's last child is the filler that takes the free room; the child at `marker` is the
//! "drop here" chip. Neither counts as a place: the index is the number of chips whose middle is
//! left of the pointer.

use std::rc::Rc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::{Element, Event, Length, Rectangle, Size};
use patina_docks::Bar;

pub struct DropBar<'a, M> {
    content: Element<'a, M>,
    bar: Bar,
    active: bool,
    marker: Option<usize>,
    on_hover: Rc<dyn Fn(Option<(Bar, usize)>) -> M + 'a>,
}

pub fn drop_bar<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    bar: Bar,
    active: bool,
    marker: Option<usize>,
    on_hover: Rc<dyn Fn(Option<(Bar, usize)>) -> M + 'a>,
) -> DropBar<'a, M> {
    DropBar {
        content: content.into(),
        bar,
        active,
        marker,
        on_hover,
    }
}

/// The place under the pointer at `x` among the chips of a row whose children have these
/// middles (the last child is the filler, the one at `marker` the drop chip).
pub fn index_at(middles: &[f32], marker: Option<usize>, x: f32) -> usize {
    let chips = middles.len().saturating_sub(1);
    middles[..chips]
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != marker)
        .filter(|(_, m)| **m < x)
        .count()
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for DropBar<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Option<usize>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(None::<usize>)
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
        if !matches!(event, Event::Mouse(_)) {
            return;
        }
        let last = tree.state.downcast_mut::<Option<usize>>();
        let over = cursor
            .position_over(layout.bounds())
            .filter(|_| self.active);
        let now = over.map(|p| {
            let middles: Vec<f32> = layout.children().map(|c| c.bounds().center_x()).collect();
            index_at(&middles, self.marker, p.x)
        });
        if now != *last {
            *last = now;
            shell.publish((self.on_hover)(now.map(|at| (self.bar, at))));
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

impl<'a, M: 'a> From<DropBar<'a, M>> for Element<'a, M> {
    fn from(d: DropBar<'a, M>) -> Self {
        Element::new(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_counts_the_chips_left_of_the_pointer() {
        // three chips and the filler
        let middles = [20.0, 70.0, 120.0, 500.0];
        assert_eq!(index_at(&middles, None, 5.0), 0);
        assert_eq!(index_at(&middles, None, 60.0), 1);
        assert_eq!(index_at(&middles, None, 100.0), 2);
        assert_eq!(index_at(&middles, None, 400.0), 3);
        // the drop chip at 1 does not count
        assert_eq!(index_at(&middles, Some(1), 400.0), 2);
        assert_eq!(index_at(&middles, None, 0.0), 0);
        assert_eq!(index_at(&[], None, 10.0), 0);
        assert_eq!(index_at(&[300.0], None, 10.0), 0, "only the filler");
    }
}
