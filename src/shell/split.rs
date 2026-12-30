// SPDX-License-Identifier: GPL-3.0-or-later
//! The n-ary split of a `Node::Split`: parts side by side or on top of each other, separated by
//! dividers of [`DIVIDER`] pixels (that is also their hit area). The pure part ([`lay_out`],
//! [`clamp_px`], [`key_resize`]) is the same arithmetic as `patina_layout::Geometry`, so the
//! widget and the model's hit tests agree; the widget draws the parts, highlights a divider on
//! hover, and turns a drag into [`ShellMsg::Resize`] and a double click into
//! [`ShellMsg::Equalize`]. The caller changes the model (`Window::resize`).

use std::rc::Rc;

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{tree, Operation, Tree};
use iced::advanced::{mouse, renderer, Clipboard, Shell, Widget};
use iced::{Background, Color, Element, Event, Length, Rectangle, Size};
use patina_ids::PaneId;
use patina_layout::{Axis, Dir, Geometry, DIVIDER};

use super::grip::{along, cursor_for, start_of, GripEvent, GripState};
use super::ShellMsg;

/// Where messages go.
pub type Sink<'a, M> = Rc<dyn Fn(ShellMsg) -> M + 'a>;

/// The arrangement of the parts of a split along its axis, relative to its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Lay {
    /// Start and size of each part.
    pub parts: Vec<(f32, f32)>,
    /// Start of each divider (`parts.len() - 1`).
    pub dividers: Vec<f32>,
    pub divider: f32,
    /// What the parts share: the extent without the dividers.
    pub span: f32,
}

/// Relative weights to shares that sum to 1 (a bad weight counts as 0; all bad: equal).
pub fn shares(weights: &[f32]) -> Vec<f32> {
    let clean: Vec<f32> = weights
        .iter()
        .map(|w| if w.is_finite() && *w > 0.0 { *w } else { 0.0 })
        .collect();
    let sum: f32 = clean.iter().sum();
    if sum <= 0.0 {
        return vec![1.0 / weights.len().max(1) as f32; weights.len()];
    }
    clean.iter().map(|w| w / sum).collect()
}

/// As `patina_layout` lays a split out: dividers shrink when there is no room for them, the
/// last part takes the rest, so that the parts tile exactly.
pub fn lay_out(extent: f32, weights: &[f32], divider: f32) -> Lay {
    let extent = if extent.is_finite() {
        extent.max(0.0)
    } else {
        0.0
    };
    let n = weights.len();
    let gaps = n.saturating_sub(1) as f32;
    let d = if gaps > 0.0 {
        divider.max(0.0).min(extent / gaps)
    } else {
        0.0
    };
    let span = extent - d * gaps;
    let mut parts = Vec::with_capacity(n);
    let mut dividers = Vec::new();
    let mut pos = 0.0;
    for (i, share) in shares(weights).iter().enumerate() {
        let size = if i + 1 == n {
            extent - pos
        } else {
            span * share
        };
        parts.push((pos, size));
        pos += size;
        if i + 1 < n {
            dividers.push(pos);
            pos += d;
        }
    }
    Lay {
        parts,
        dividers,
        divider: d,
        span,
    }
}

/// `delta` pixels for the divider after part `index`, cut so that neither neighbour gets smaller
/// than its minimum (or smaller than it is, when it already is).
pub fn clamp_px(lay: &Lay, index: usize, delta: f32, mins: &[f32]) -> f32 {
    let (Some(&(_, a)), Some(&(_, b))) = (lay.parts.get(index), lay.parts.get(index + 1)) else {
        return 0.0;
    };
    if !delta.is_finite() {
        return 0.0;
    }
    let min_a = mins.get(index).copied().unwrap_or(0.0).min(a);
    let min_b = mins.get(index + 1).copied().unwrap_or(0.0).min(b);
    (a + delta).clamp(min_a, (a + b - min_b).max(min_a)) - a
}

/// Keyboard resizing: the divider on the `dir` side of `pane` moves by `step` pixels in that
/// direction (no divider there: nothing). The caller binds this to commands.
pub fn key_resize(g: &Geometry, pane: PaneId, dir: Dir, step: f32) -> Option<ShellMsg> {
    const EPS: f32 = 0.75;
    let r = g.rect(pane)?;
    let d = g.dividers.iter().find(|d| {
        let q = d.rect;
        match dir {
            Dir::Right => {
                d.axis == Axis::Vertical
                    && (q.x - r.right()).abs() < EPS
                    && q.y < r.bottom()
                    && q.bottom() > r.y
            }
            Dir::Left => {
                d.axis == Axis::Vertical
                    && (q.right() - r.x).abs() < EPS
                    && q.y < r.bottom()
                    && q.bottom() > r.y
            }
            Dir::Down => {
                d.axis == Axis::Horizontal
                    && (q.y - r.bottom()).abs() < EPS
                    && q.x < r.right()
                    && q.right() > r.x
            }
            Dir::Up => {
                d.axis == Axis::Horizontal
                    && (q.bottom() - r.y).abs() < EPS
                    && q.x < r.right()
                    && q.right() > r.x
            }
        }
    })?;
    if !step.is_finite() || d.span <= 0.0 {
        return None;
    }
    let sign = if matches!(dir, Dir::Left | Dir::Up) {
        -1.0
    } else {
        1.0
    };
    Some(ShellMsg::Resize {
        path: d.path.clone(),
        index: d.index,
        delta: sign * step.abs() / d.span,
    })
}

/// The widget: `children` in order, `weights` relative.
pub struct Split<'a, M> {
    axis: Axis,
    weights: Vec<f32>,
    children: Vec<Element<'a, M>>,
    path: Vec<usize>,
    mins: Vec<f32>,
    divider: f32,
    hover: Color,
    held: Color,
    sink: Sink<'a, M>,
}

#[derive(Default)]
struct State {
    grip: GripState,
    /// The divider being dragged.
    active: Option<usize>,
    last_click: Option<mouse::Click>,
}

/// Parts of `children` along `axis`; `path` names this split in the tree (for the messages).
pub fn split<'a, M: 'a>(
    axis: Axis,
    path: Vec<usize>,
    weights: Vec<f32>,
    children: Vec<Element<'a, M>>,
    sink: Sink<'a, M>,
    hover: Color,
    held: Color,
) -> Split<'a, M> {
    debug_assert_eq!(weights.len(), children.len());
    Split {
        axis,
        mins: vec![0.0; children.len()],
        weights,
        children,
        path,
        divider: DIVIDER,
        hover,
        held,
        sink,
    }
}

impl<'a, M> Split<'a, M> {
    /// The minimum size in pixels of each part along the axis (a drag does not go below).
    pub fn min_sizes(mut self, mins: Vec<f32>) -> Self {
        self.mins = mins;
        self
    }

    fn lay(&self, bounds: Rectangle) -> Lay {
        lay_out(
            extent(self.axis, bounds.size()),
            &self.weights,
            self.divider,
        )
    }

    fn divider_rect(&self, lay: &Lay, bounds: Rectangle, i: usize) -> Rectangle {
        let start = lay.dividers[i];
        match self.axis {
            Axis::Vertical => Rectangle::new(
                iced::Point::new(bounds.x + start, bounds.y),
                Size::new(lay.divider, bounds.height),
            ),
            Axis::Horizontal => Rectangle::new(
                iced::Point::new(bounds.x, bounds.y + start),
                Size::new(bounds.width, lay.divider),
            ),
        }
    }

    fn divider_at(&self, lay: &Lay, bounds: Rectangle, p: iced::Point) -> Option<usize> {
        (0..lay.dividers.len()).find(|i| self.divider_rect(lay, bounds, *i).contains(p))
    }
}

fn extent(axis: Axis, s: Size) -> f32 {
    match axis {
        Axis::Vertical => s.width,
        Axis::Horizontal => s.height,
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for Split<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        tree.state.downcast_mut::<State>().grip.relayout();
        let size = limits.resolve(Length::Fill, Length::Fill, Size::ZERO);
        let lay = lay_out(extent(self.axis, size), &self.weights, self.divider);
        let nodes = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(&lay.parts)
            .map(|((child, t), (start, len))| {
                let (w, h) = match self.axis {
                    Axis::Vertical => (*len, size.height),
                    Axis::Horizontal => (size.width, *len),
                };
                let s = Size::new(w, h);
                let node = child
                    .as_widget_mut()
                    .layout(t, renderer, &layout::Limits::new(s, s));
                match self.axis {
                    Axis::Vertical => node.move_to(iced::Point::new(*start, 0.0)),
                    Axis::Horizontal => node.move_to(iced::Point::new(0.0, *start)),
                }
            })
            .collect();
        layout::Node::with_children(size, nodes)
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
            self.children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((child, state), layout)| {
                    child
                        .as_widget_mut()
                        .operate(state, layout, renderer, operation);
                });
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
        let bounds = layout.bounds();
        let lay = self.lay(bounds);
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(p) = cursor.position() {
                    if let Some(i) = self.divider_at(&lay, bounds, p) {
                        let click = mouse::Click::new(p, mouse::Button::Left, state.last_click);
                        state.last_click = Some(click);
                        let double = click.kind() == mouse::click::Kind::Double;
                        let origin = start_of(self.axis, self.divider_rect(&lay, bounds, i));
                        match state.grip.press(along(self.axis, p), origin, double) {
                            GripEvent::Double => shell.publish((self.sink)(ShellMsg::Equalize {
                                path: self.path.clone(),
                            })),
                            _ => state.active = Some(i),
                        }
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(i) = state.active {
                    let origin = start_of(self.axis, self.divider_rect(&lay, bounds, i));
                    if let Some(GripEvent::Drag(px)) =
                        state.grip.moved(along(self.axis, *position), origin)
                    {
                        // `lay` still shows the model before what was reported since.
                        let before = state.grip.pending() - px;
                        let given = clamp_px(&lay, i, before + px, &self.mins) - before;
                        state.grip.confirm(px, given);
                        if given.abs() > f32::EPSILON && lay.span > 0.0 {
                            shell.publish((self.sink)(ShellMsg::Resize {
                                path: self.path.clone(),
                                index: i,
                                delta: given / lay.span,
                            }));
                        }
                    }
                    shell.capture_event();
                    return;
                }
                if self.divider_at(&lay, bounds, *position).is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.active.take().is_some() {
                    state.grip.release();
                    shell.capture_event();
                    shell.request_redraw();
                    return;
                }
            }
            _ => {}
        }
        // While a divider is held the parts see no mouse (no selection in a terminal under it).
        if state.active.is_some() && matches!(event, Event::Mouse(_)) {
            return;
        }
        for ((child, tree), layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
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
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let lay = self.lay(bounds);
        if state.active.is_some()
            || cursor
                .position()
                .is_some_and(|p| self.divider_at(&lay, bounds, p).is_some())
        {
            return cursor_for(self.axis);
        }
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, tree), layout)| {
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        for ((child, tree), layout) in self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            child
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
        let lay = self.lay(bounds);
        for i in 0..lay.dividers.len() {
            let rect = self.divider_rect(&lay, bounds, i);
            let c = if state.active == Some(i) {
                self.held
            } else if cursor.is_over(rect) && state.active.is_none() {
                self.hover
            } else {
                continue;
            };
            renderer.fill_quad(
                renderer::Quad {
                    bounds: rect,
                    ..renderer::Quad::default()
                },
                Background::Color(c),
            );
        }
    }
}

impl<'a, M: 'a> From<Split<'a, M>> for Element<'a, M> {
    fn from(s: Split<'a, M>) -> Self {
        Element::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_layout::{Leaf, Node, Page, PaneKind, Size as LSize, TabId};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn parts_and_dividers_tile_the_extent() {
        for extent in [0.0, 3.0, 100.0, 1000.0, 2560.0] {
            for w in [
                vec![1.0, 1.0],
                vec![0.2, 0.3, 0.5],
                vec![1.0, 9.0, 1.0, 1.0],
            ] {
                let l = lay_out(extent, &w, 4.0);
                let end: f32 = l.parts.last().map(|(s, z)| s + z).unwrap();
                assert!(close(end, extent), "{extent} {w:?}: {l:?}");
                for i in 0..w.len() - 1 {
                    // a divider lies between its parts, with no gap and no overlap
                    assert!(close(l.parts[i].0 + l.parts[i].1, l.dividers[i]));
                    assert!(close(l.dividers[i] + l.divider, l.parts[i + 1].0));
                }
            }
        }
    }

    #[test]
    fn shares_follow_the_weights() {
        let l = lay_out(1004.0, &[1.0, 3.0], 4.0);
        assert!(close(l.parts[0].1, 250.0) && close(l.parts[1].1, 750.0));
        assert!(close(l.dividers[0], 250.0));
        assert!(close(l.span, 1000.0));
    }

    #[test]
    fn bad_weights_never_panic_or_poison_the_layout() {
        for w in [
            vec![f32::NAN, 1.0],
            vec![0.0, 0.0],
            vec![-1.0, 2.0],
            vec![f32::INFINITY, 1.0],
        ] {
            let l = lay_out(500.0, &w, 4.0);
            assert!(l
                .parts
                .iter()
                .all(|(s, z)| s.is_finite() && z.is_finite() && *z >= 0.0));
        }
        assert!(lay_out(f32::NAN, &[1.0, 1.0], 4.0)
            .parts
            .iter()
            .all(|(_, z)| *z == 0.0));
    }

    /// The widget's arithmetic and the model's geometry are the same.
    #[test]
    fn dividers_equal_those_of_the_layout_crate() {
        let a = Node::Leaf(Leaf::new(PaneId(1), PaneKind("terminal".into())));
        let b = Node::Leaf(Leaf::new(PaneId(2), PaneKind("terminal".into())));
        let c = Node::Leaf(Leaf::new(PaneId(3), PaneKind("terminal".into())));
        let root = Node::split(Axis::Vertical, vec![(0.2, a), (0.5, b), (0.3, c)]);
        let page = Page {
            id: TabId(1),
            title: None,
            root,
            focus: PaneId(1),
            zoom: None,
        };
        for w in [1000.0_f32, 1440.0, 2560.0, 333.3] {
            let g = page.geometry(
                LSize {
                    width: w,
                    height: 700.0,
                },
                DIVIDER,
                true,
            );
            let l = lay_out(w, &[0.2, 0.5, 0.3], DIVIDER);
            assert_eq!(g.dividers.len(), l.dividers.len());
            for (d, start) in g.dividers.iter().zip(&l.dividers) {
                assert!(close(d.rect.x, *start), "{w}: {} vs {start}", d.rect.x);
                assert!(close(d.span, l.span));
            }
        }
    }

    #[test]
    fn a_drag_keeps_the_minimum_of_both_neighbours() {
        let l = lay_out(1004.0, &[1.0, 1.0], 4.0); // 500 | 500
        let mins = [120.0, 80.0];
        assert!(close(clamp_px(&l, 0, 100.0, &mins), 100.0));
        assert!(close(clamp_px(&l, 0, 1e9, &mins), 500.0 - 80.0));
        assert!(close(clamp_px(&l, 0, -1e9, &mins), -(500.0 - 120.0)));
        assert_eq!(clamp_px(&l, 0, f32::NAN, &mins), 0.0);
        assert_eq!(clamp_px(&l, 5, 10.0, &mins), 0.0);
        // Already below its minimum: it does not grow by being pulled smaller, but may grow.
        let tight = lay_out(104.0, &[1.0, 1.0], 4.0); // 50 | 50
        assert!(close(clamp_px(&tight, 0, -10.0, &[120.0, 120.0]), 0.0));
    }

    #[test]
    fn every_delta_leaves_both_parts_at_their_minimum_or_more() {
        let l = lay_out(1204.0, &[0.1, 0.6, 0.3], 4.0);
        let mins = [90.0, 90.0, 90.0];
        for i in 0..2 {
            for k in -30..=30 {
                let d = clamp_px(&l, i, k as f32 * 50.0, &mins);
                assert!(l.parts[i].1 + d >= 90.0_f32.min(l.parts[i].1) - 0.01);
                assert!(l.parts[i + 1].1 - d >= 90.0_f32.min(l.parts[i + 1].1) - 0.01);
            }
        }
    }

    fn two_by_two() -> Page {
        let leaf = |n| Node::Leaf(Leaf::new(PaneId(n), PaneKind("terminal".into())));
        let right = Node::split(Axis::Horizontal, vec![(1.0, leaf(2)), (1.0, leaf(3))]);
        Page {
            id: TabId(1),
            title: None,
            root: Node::split(Axis::Vertical, vec![(1.0, leaf(1)), (1.0, right)]),
            focus: PaneId(1),
            zoom: None,
        }
    }

    #[test]
    fn keyboard_resize_moves_the_divider_on_that_side() {
        let page = two_by_two();
        let g = page.geometry(
            LSize {
                width: 1004.0,
                height: 604.0,
            },
            DIVIDER,
            true,
        );
        let Some(ShellMsg::Resize { path, index, delta }) =
            key_resize(&g, PaneId(1), Dir::Right, 50.0)
        else {
            panic!("pane 1 has a divider on its right");
        };
        assert!(path.is_empty() && index == 0);
        assert!(close(delta, 50.0 / 1000.0));
        // Left of pane 1 is the window edge.
        assert_eq!(key_resize(&g, PaneId(1), Dir::Left, 50.0), None);
        // Pane 3 (bottom right): the divider above it, and the one on its left.
        let Some(ShellMsg::Resize { path, index, delta }) =
            key_resize(&g, PaneId(3), Dir::Up, 30.0)
        else {
            panic!("a divider above pane 3");
        };
        assert_eq!((path, index), (vec![1], 0));
        assert!(close(delta, -30.0 / 600.0));
        let Some(ShellMsg::Resize { delta, .. }) = key_resize(&g, PaneId(3), Dir::Left, 10.0)
        else {
            panic!("a divider left of pane 3");
        };
        assert!(delta < 0.0);
        assert_eq!(key_resize(&g, PaneId(3), Dir::Down, 10.0), None);
        assert_eq!(key_resize(&g, PaneId(9), Dir::Down, 10.0), None);
        assert_eq!(key_resize(&g, PaneId(1), Dir::Right, f32::NAN), None);
    }

    /// The message a drag makes moves the model's divider where the pointer is.
    #[test]
    fn a_resize_message_moves_the_divider_by_the_dragged_pixels() {
        let mut win = patina_layout::Window::new(Leaf::new(PaneId(1), PaneKind("terminal".into())));
        let new = win.new_leaf(PaneKind("terminal".into()));
        win.split(PaneId(1), Axis::Vertical, new, true).unwrap();
        let tab = win.pages[0].id;
        let area = LSize {
            width: 1004.0,
            height: 600.0,
        };
        let before = win.geometry(tab, area).dividers[0].rect.x;
        let l = lay_out(area.width, &[1.0, 1.0], DIVIDER);
        let px = clamp_px(&l, 0, 120.0, &[60.0, 60.0]);
        win.resize(&[], 0, px / l.span).unwrap();
        let after = win.geometry(tab, area).dividers[0].rect.x;
        assert!(close(after - before, 120.0), "{before} -> {after}");
    }
}
