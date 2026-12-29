//! A wrapper that keeps the widget state of a column's children with their keys.
//!
//! iced matches the state of a column's children (a text field's focus and cursor, a button
//! held down) by position. A virtualised list builds only the items in view, so after a scroll
//! or an update that removes an item above, every item sits at another position and would get
//! its neighbour's state: typing would go into another item's field, a release would click
//! another item. `iced::widget::keyed_column` only helps when the number of children changes.
//! [`Keyed`] moves each child's state to where its key is now before iced compares by position;
//! a key it has not seen starts with a fresh state.

use std::collections::HashMap;

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::tree::{self, Tree};
use iced::advanced::widget::{Operation, Widget};
use iced::advanced::{mouse, overlay, renderer, Clipboard, Shell};
use iced::{Element, Event, Length, Rectangle, Size, Vector};

/// `inner` (a column) whose children have the keys `keys`, in order.
pub struct Keyed<'a, Message, Theme = iced::Theme, Renderer = iced::Renderer> {
    keys: Vec<u64>,
    inner: Element<'a, Message, Theme, Renderer>,
}

/// The keys the children's states were laid out for.
struct State {
    keys: Vec<u64>,
}

/// `column` whose children keep their state by `keys` (one per child, in order, unique).
pub fn keyed<'a, Message, Theme, Renderer>(
    keys: Vec<u64>,
    column: impl Into<Element<'a, Message, Theme, Renderer>>,
) -> Keyed<'a, Message, Theme, Renderer> {
    Keyed {
        keys,
        inner: column.into(),
    }
}

/// Moves the states `children`, laid out for the keys `old`, to the places of the keys `new`;
/// a new key gets an empty state (iced builds it on the next diff).
pub fn reorder(children: &mut Vec<Tree>, old: &[u64], new: &[u64]) {
    if old == new {
        return;
    }
    let mut by_key: HashMap<u64, Tree> = HashMap::with_capacity(children.len());
    for (key, child) in old.iter().copied().zip(children.drain(..)) {
        by_key.entry(key).or_insert(child);
    }
    children.extend(
        new.iter()
            .map(|key| by_key.remove(key).unwrap_or_else(Tree::empty)),
    );
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Keyed<'_, Message, Theme, Renderer>
where
    Renderer: iced::advanced::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            keys: self.keys.clone(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.inner.as_widget())]
    }

    fn diff(&self, tree: &mut Tree) {
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        if children.is_empty() {
            children.push(Tree::new(self.inner.as_widget()));
        } else {
            reorder(&mut children[0].children, &state.keys, &self.keys);
            children[0].diff(self.inner.as_widget());
        }
        if state.keys != self.keys {
            state.keys.clone_from(&self.keys);
        }
    }

    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.inner.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.inner
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.inner
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.inner.as_widget_mut().update(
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

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.inner.as_widget().mouse_interaction(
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
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.inner.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.inner.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<Keyed<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: iced::advanced::Renderer + 'a,
{
    fn from(keyed: Keyed<'a, Message, Theme, Renderer>) -> Self {
        Element::new(keyed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state that says which item it belongs to.
    fn marked(key: u64) -> Tree {
        Tree {
            tag: tree::Tag::of::<u64>(),
            state: tree::State::new(key),
            children: Vec::new(),
        }
    }

    fn marks(children: &[Tree]) -> Vec<Option<u64>> {
        children
            .iter()
            .map(|child| match &child.state {
                tree::State::Some(state) => state.downcast_ref::<u64>().copied(),
                tree::State::None => None,
            })
            .collect()
    }

    #[test]
    fn states_follow_their_keys() {
        // Spacer above (0), items 10..14, spacer below (1).
        let old = [0, 10, 11, 12, 13, 1];
        let mut children: Vec<Tree> = old.iter().map(|&key| marked(key)).collect();
        // Scrolled by one item: as many children, each item one place up.
        let new = [0, 11, 12, 13, 14, 1];
        reorder(&mut children, &old, &new);
        assert_eq!(
            marks(&children),
            [Some(0), Some(11), Some(12), Some(13), None, Some(1)]
        );
        // An item above removed, another one inserted.
        let newer = [0, 12, 99, 13, 14, 1];
        reorder(&mut children, &new, &newer);
        assert_eq!(
            marks(&children),
            [Some(0), Some(12), None, Some(13), None, Some(1)]
        );
    }
}
