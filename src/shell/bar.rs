// SPDX-License-Identifier: GPL-3.0-or-later
//! A row of header or footer items that drops what does not fit instead of overflowing:
//! `left` items from the start, `right` items from the end, an optional "more" element
//! always at the very end. [`fit`] (pure) decides what is shown. Items that do not fit get an
//! empty layout and are neither drawn nor given events; the caller lists all of them in the
//! menu behind "more", so nothing is unreachable.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::{Element, Event, Length, Padding, Point, Rectangle, Size};

/// What is shown of `left`, then of `right` (counts of leading items), in `avail` pixels with
/// `gap` between items and `more` pixels (0: none) reserved at the end. The first left item is
/// always shown (the caller's limits clip it).
pub fn fit(left: &[f32], right: &[f32], more: f32, avail: f32, gap: f32) -> (usize, usize) {
    let mut room = avail - if more > 0.0 { more + gap } else { 0.0 };
    let mut l = 0;
    for (i, w) in left.iter().enumerate() {
        let need = w + if i > 0 { gap } else { 0.0 };
        if i == 0 || need <= room {
            room -= need;
            l += 1;
        } else {
            break;
        }
    }
    let mut r = 0;
    for w in right {
        let need = w + gap;
        if need <= room {
            room -= need;
            r += 1;
        } else {
            break;
        }
    }
    (l, r)
}

pub struct Bar<'a, M> {
    left: Vec<Element<'a, M>>,
    right: Vec<Element<'a, M>>,
    more: Option<Element<'a, M>>,
    gap: f32,
    padding: Padding,
    min_height: f32,
}

pub fn bar<'a, M>(
    left: Vec<Element<'a, M>>,
    right: Vec<Element<'a, M>>,
    more: Option<Element<'a, M>>,
    gap: f32,
    padding: Padding,
    min_height: f32,
) -> Bar<'a, M> {
    Bar {
        left,
        right,
        more,
        gap,
        padding,
        min_height,
    }
}

impl<'a, M> Bar<'a, M> {
    fn all(&self) -> impl Iterator<Item = &Element<'a, M>> {
        self.left.iter().chain(&self.right).chain(self.more.iter())
    }

    fn all_mut(&mut self) -> impl Iterator<Item = &mut Element<'a, M>> {
        self.left
            .iter_mut()
            .chain(self.right.iter_mut())
            .chain(self.more.iter_mut())
    }
}

fn shown(layout: Layout<'_>) -> bool {
    let b = layout.bounds();
    b.width > 0.0 || b.height > 0.0
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Bar<'_, M> {
    fn children(&self) -> Vec<Tree> {
        self.all().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let all: Vec<&Element<'_, M>> = self.all().collect();
        // `diff_children` takes a slice of elements; the three groups are one list for the tree.
        tree.diff_children_custom(
            &all,
            |t, e| t.diff(e.as_widget()),
            |e| Tree::new(e.as_widget()),
        );
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max = limits.max();
        let width = if max.width.is_finite() {
            max.width
        } else {
            0.0
        };
        let inner_w = (width - self.padding.x()).max(0.0);
        let inner_h = if max.height.is_finite() {
            (max.height - self.padding.y()).max(0.0)
        } else {
            f32::INFINITY
        };
        let (nl, nr) = (self.left.len(), self.right.len());
        // Measure everything loose; the first left item may be clipped to the room.
        let loose = layout::Limits::new(Size::ZERO, Size::new(inner_w, inner_h));
        let mut nodes: Vec<layout::Node> = self
            .all_mut()
            .zip(&mut tree.children)
            .map(|(e, t)| e.as_widget_mut().layout(t, renderer, &loose))
            .collect();
        let w = |n: &layout::Node| n.size().width;
        let more_w = if self.more.is_some() {
            w(&nodes[nl + nr])
        } else {
            0.0
        };
        let lw: Vec<f32> = nodes[..nl].iter().map(w).collect();
        let rw: Vec<f32> = nodes[nl..nl + nr].iter().map(w).collect();
        let (sl, sr) = fit(&lw, &rw, more_w, inner_w, self.gap);
        let height = nodes
            .iter()
            .map(|n| n.size().height)
            .fold(self.min_height - self.padding.y(), f32::max)
            .max(0.0);
        let mid = |n: layout::Node, x: f32| {
            let y = self.padding.top + (height - n.size().height) / 2.0;
            n.move_to(Point::new(x, y))
        };
        let hidden = || {
            layout::Node::new(Size::ZERO).move_to(Point::new(self.padding.left, self.padding.top))
        };
        let mut out: Vec<layout::Node> = Vec::with_capacity(nodes.len());
        let mut x = self.padding.left;
        for (i, n) in nodes.drain(..nl).enumerate() {
            if i < sl {
                let n = mid(n, x);
                x += n.size().width + self.gap;
                out.push(n);
            } else {
                out.push(hidden());
            }
        }
        // The right group ends at the "more" element, which ends at the padding.
        let mut end = self.padding.left + inner_w;
        let mut more_node = None;
        let mut rest: Vec<layout::Node> = nodes;
        if self.more.is_some() {
            let n = rest.pop().expect("measured");
            end -= n.size().width;
            more_node = Some(mid(n, end));
            end -= self.gap;
        }
        let mut right_out: Vec<layout::Node> = Vec::with_capacity(nr);
        for (i, n) in rest
            .drain(..)
            .enumerate()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            if i < sr {
                end -= n.size().width;
                right_out.push(mid(n, end));
                end -= self.gap;
            } else {
                right_out.push(hidden());
            }
        }
        right_out.reverse();
        out.extend(right_out);
        out.extend(more_node);
        layout::Node::with_children(Size::new(width, height + self.padding.y()), out)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            self.all_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .filter(|(_, l)| shown(*l))
                .for_each(|((e, t), l)| e.as_widget_mut().operate(t, l, renderer, operation));
        });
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
        for ((e, t), l) in self
            .all_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .filter(|(_, l)| shown(*l))
        {
            e.as_widget_mut()
                .update(t, event, l, cursor, renderer, clipboard, shell, viewport);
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
        self.all()
            .zip(&tree.children)
            .zip(layout.children())
            .filter(|(_, l)| shown(*l))
            .map(|((e, t), l)| {
                e.as_widget()
                    .mouse_interaction(t, l, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        use iced::advanced::Renderer as _;
        // Clipped to the bar: the first left item may be cut.
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        renderer.with_layer(clip, |renderer| {
            for ((e, t), l) in self
                .all()
                .zip(&tree.children)
                .zip(layout.children())
                .filter(|(_, l)| shown(*l))
            {
                e.as_widget()
                    .draw(t, renderer, theme, style, l, cursor, &clip);
            }
        });
    }
}

impl<'a, M: 'a> From<Bar<'a, M>> for Element<'a, M> {
    fn from(b: Bar<'a, M>) -> Self {
        Element::new(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits() {
        assert_eq!(fit(&[100.0, 80.0], &[60.0, 60.0], 30.0, 600.0, 6.0), (2, 2));
    }

    #[test]
    fn right_items_drop_first_and_in_order() {
        // 100 + 6 + 80 = 186 for the left; more takes 36 -> 240 - 36 = 204 -> 18 left over
        assert_eq!(fit(&[100.0, 80.0], &[60.0, 60.0], 30.0, 240.0, 6.0), (2, 0));
        // 300: 300 - 36 - 186 = 78 -> one right item (66), the second does not fit
        assert_eq!(fit(&[100.0, 80.0], &[60.0, 60.0], 30.0, 300.0, 6.0), (2, 1));
    }

    #[test]
    fn left_items_drop_from_the_end_but_the_first_stays() {
        assert_eq!(fit(&[100.0, 80.0, 90.0], &[], 30.0, 230.0, 6.0), (2, 0));
        assert_eq!(fit(&[300.0, 80.0], &[10.0], 30.0, 100.0, 6.0), (1, 0));
        assert_eq!(fit(&[300.0], &[], 0.0, 0.0, 6.0), (1, 0));
        assert_eq!(fit(&[], &[], 0.0, 0.0, 6.0), (0, 0));
    }

    #[test]
    fn never_claims_more_room_than_there_is() {
        for avail in (0..600).step_by(7) {
            let (l, r) = fit(
                &[90.0, 70.0, 50.0],
                &[40.0, 40.0, 40.0],
                24.0,
                avail as f32,
                6.0,
            );
            let used: f32 = [90.0, 70.0, 50.0][..l].iter().sum::<f32>()
                + [40.0f32; 3][..r].iter().sum::<f32>()
                + 6.0 * (l.saturating_sub(1) + r) as f32
                + 30.0;
            assert!(l >= 1);
            if l > 1 || r > 0 {
                assert!(used <= avail as f32 + 0.001, "{avail}: {l} {r} {used}");
            }
        }
    }
}
