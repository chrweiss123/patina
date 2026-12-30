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

/// What the bar tells about the drag: where it hovers, or nothing.
pub type Hover<'a, M> = Rc<dyn Fn(Option<(Bar, usize)>) -> M + 'a>;

pub struct DropBar<'a, M> {
    content: Element<'a, M>,
    bar: Bar,
    active: bool,
    marker: Option<usize>,
    on_hover: Hover<'a, M>,
}

pub fn drop_bar<'a, M: 'a>(
    content: impl Into<Element<'a, M>>,
    bar: Bar,
    active: bool,
    marker: Option<usize>,
    on_hover: Hover<'a, M>,
) -> DropBar<'a, M> {
    DropBar {
        content: content.into(),
        bar,
        active,
        marker,
        on_hover,
    }
}

/// Where a chip of the row is: its middle and its top and bottom.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub mid_x: f32,
    pub top: f32,
    pub bottom: f32,
}

/// The place under the pointer at `(x, y)` among the chips of a row (which may wrap onto several
/// lines) whose children are `spots` (the last child is the filler, the one at `marker` the drop
/// chip): the number of chips before the pointer, those on lines above it and those left of it
/// on its own line.
pub fn index_at(spots: &[Spot], marker: Option<usize>, x: f32, y: f32) -> usize {
    let chips = spots.len().saturating_sub(1);
    spots[..chips]
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != marker)
        .filter(|(_, s)| s.bottom <= y || (s.top <= y && s.mid_x < x))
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
            let spots: Vec<Spot> = layout
                .children()
                .map(|c| {
                    let b = c.bounds();
                    Spot {
                        mid_x: b.center_x(),
                        top: b.y,
                        bottom: b.y + b.height,
                    }
                })
                .collect();
            index_at(&spots, self.marker, p.x, p.y)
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

    fn line(mids: &[f32], top: f32) -> Vec<Spot> {
        mids.iter()
            .map(|m| Spot {
                mid_x: *m,
                top,
                bottom: top + 30.0,
            })
            .collect()
    }

    #[test]
    fn the_index_counts_the_chips_before_the_pointer() {
        // three chips and the filler on one line
        let spots = line(&[20.0, 70.0, 120.0, 500.0], 0.0);
        assert_eq!(index_at(&spots, None, 5.0, 10.0), 0);
        assert_eq!(index_at(&spots, None, 60.0, 10.0), 1);
        assert_eq!(index_at(&spots, None, 100.0, 10.0), 2);
        assert_eq!(index_at(&spots, None, 400.0, 10.0), 3);
        // the drop chip at 1 does not count
        assert_eq!(index_at(&spots, Some(1), 400.0, 10.0), 2);
        assert_eq!(index_at(&[], None, 10.0, 10.0), 0);
        assert_eq!(
            index_at(&line(&[300.0], 0.0), None, 10.0, 10.0),
            0,
            "only the filler"
        );
    }

    #[test]
    fn on_a_wrapped_row_the_lines_above_count_whole() {
        let mut spots = line(&[20.0, 70.0], 0.0);
        spots.extend(line(&[20.0, 70.0], 36.0));
        spots.extend(line(&[500.0], 36.0));
        // on the second line, left of its first chip: both of the first line
        assert_eq!(index_at(&spots, None, 5.0, 45.0), 2);
        assert_eq!(index_at(&spots, None, 90.0, 45.0), 4);
        // on the first line, far right: the first line only
        assert_eq!(index_at(&spots, None, 400.0, 10.0), 2);
    }
}
