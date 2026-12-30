// SPDX-License-Identifier: GPL-3.0-or-later
//! The drop zones shown while a pane or a dock view is dragged over a pane: left, right, top,
//! bottom and "into" (the stack). [`edge_at`] and [`target_at`] are the pure hit tests,
//! [`preview`] the highlighted rectangle, [`resolve`] the model message of a drop, and
//! [`DropOverlay`] the widget that draws all of it (lay it over the layout area in a `stack`).

use iced::advanced::layout::{self, Layout};
use iced::advanced::{mouse, renderer, Widget};
use iced::{Background, Border, Element, Length, Point, Rectangle, Size};
use patina_ids::PaneId;
use patina_layout::Edge;
use patina_tokens::Tokens;

use super::style::with_alpha;
use super::{Payload, ShellMsg};

/// The share of the width (height) of a pane that an edge zone takes; the middle is "into".
pub const EDGE: f32 = 0.25;

/// The zone of `rect` that `p` is in (`rect` and `p` in the same coordinates); `None` outside.
/// In a corner the nearer edge wins.
pub fn edge_at(rect: Rectangle, p: Point) -> Option<Edge> {
    if !rect.contains(p) || rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let (u, v) = ((p.x - rect.x) / rect.width, (p.y - rect.y) / rect.height);
    let (l, r, t, b) = (u, 1.0 - u, v, 1.0 - v);
    let nearest = l.min(r).min(t).min(b);
    if nearest >= EDGE {
        return Some(Edge::Into);
    }
    // Distances are compared in pixels, so a wide pane does not favour the sides.
    let d = [
        (l * rect.width, Edge::Left),
        (r * rect.width, Edge::Right),
        (t * rect.height, Edge::Top),
        (b * rect.height, Edge::Bottom),
    ];
    d.into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, e)| e)
}

/// The pane under `p` and the zone in it.
pub fn target_at(panes: &[(PaneId, Rectangle)], p: Point) -> Option<(PaneId, Edge)> {
    panes
        .iter()
        .find(|(_, r)| r.contains(p))
        .and_then(|(id, r)| edge_at(*r, p).map(|e| (*id, e)))
}

/// What a drop at `edge` would fill: half of the pane at an edge, all of it for "into".
pub fn preview(rect: Rectangle, edge: Edge) -> Rectangle {
    let (w, h) = (rect.width, rect.height);
    match edge {
        Edge::Into => rect,
        Edge::Left => Rectangle::new(rect.position(), Size::new(w / 2.0, h)),
        Edge::Right => Rectangle::new(Point::new(rect.x + w / 2.0, rect.y), Size::new(w / 2.0, h)),
        Edge::Top => Rectangle::new(rect.position(), Size::new(w, h / 2.0)),
        Edge::Bottom => Rectangle::new(Point::new(rect.x, rect.y + h / 2.0), Size::new(w, h / 2.0)),
    }
}

/// The model change of dropping `payload` on `target`: `None` when it is the pane itself
/// (a pane dropped on itself changes nothing).
pub fn resolve(payload: &Payload, target: Option<(PaneId, Edge)>) -> Option<ShellMsg> {
    let (target, edge) = target?;
    match payload {
        Payload::Pane(pane) if *pane == target => None,
        Payload::Pane(pane) => Some(ShellMsg::MovePane {
            pane: *pane,
            target,
            edge,
        }),
        Payload::View(view) => Some(ShellMsg::ViewToPane {
            view: view.clone(),
            target: Some(target),
            edge,
        }),
        Payload::Item(_) => None,
    }
}

/// Draws the five zones of the pane `rect` faintly and `active` strongly. `rect` is relative to
/// the overlay's own top left corner.
pub struct DropOverlay {
    rect: Rectangle,
    active: Option<Edge>,
    t: Tokens,
}

pub fn drop_overlay(rect: Rectangle, active: Option<Edge>, t: Tokens) -> DropOverlay {
    DropOverlay { rect, active, t }
}

const ZONES: [Edge; 5] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom, Edge::Into];

/// The area of a zone as drawn (the strips overlap in the corners, which `edge_at` splits).
pub fn zone_rect(rect: Rectangle, edge: Edge) -> Rectangle {
    let (w, h) = (rect.width * EDGE, rect.height * EDGE);
    match edge {
        Edge::Left => Rectangle::new(rect.position(), Size::new(w, rect.height)),
        Edge::Right => Rectangle::new(
            Point::new(rect.x + rect.width - w, rect.y),
            Size::new(w, rect.height),
        ),
        Edge::Top => Rectangle::new(rect.position(), Size::new(rect.width, h)),
        Edge::Bottom => Rectangle::new(
            Point::new(rect.x, rect.y + rect.height - h),
            Size::new(rect.width, h),
        ),
        Edge::Into => Rectangle::new(
            Point::new(rect.x + w, rect.y + h),
            Size::new(rect.width - 2.0 * w, rect.height - 2.0 * h),
        ),
    }
}

impl<M> Widget<M, iced::Theme, iced::Renderer> for DropOverlay {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _: &mut iced::advanced::widget::Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn draw(
        &self,
        _: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let origin = layout.bounds().position();
        let at =
            |r: Rectangle| Rectangle::new(Point::new(origin.x + r.x, origin.y + r.y), r.size());
        let accent = self.t.color.accent;
        let radius = self.t.radius.m;
        let mut quad = |r: Rectangle, fill: f32, line: f32| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: at(r),
                    border: Border {
                        color: with_alpha(accent, line),
                        width: 1.0,
                        radius: radius.into(),
                    },
                    ..renderer::Quad::default()
                },
                Background::Color(with_alpha(accent, fill)),
            );
        };
        // Faint guides first; edge strips are inset so that neighbours do not merge.
        for e in ZONES {
            if Some(e) != self.active {
                quad(zone_rect(self.rect, e).shrink(2.0), 0.06, 0.25);
            }
        }
        if let Some(e) = self.active {
            quad(preview(self.rect, e).shrink(2.0), 0.28, 0.9);
        }
    }
}

impl<'a, M: 'a> From<DropOverlay> for Element<'a, M> {
    fn from(d: DropOverlay) -> Self {
        Element::new(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::ViewId;

    fn r() -> Rectangle {
        Rectangle::new(Point::new(100.0, 50.0), Size::new(400.0, 200.0))
    }

    fn at(u: f32, v: f32) -> Point {
        Point::new(100.0 + 400.0 * u, 50.0 + 200.0 * v)
    }

    #[test]
    fn the_five_zones() {
        assert_eq!(edge_at(r(), at(0.5, 0.5)), Some(Edge::Into));
        assert_eq!(edge_at(r(), at(0.05, 0.5)), Some(Edge::Left));
        assert_eq!(edge_at(r(), at(0.95, 0.5)), Some(Edge::Right));
        assert_eq!(edge_at(r(), at(0.5, 0.05)), Some(Edge::Top));
        assert_eq!(edge_at(r(), at(0.5, 0.95)), Some(Edge::Bottom));
    }

    #[test]
    fn corners_go_to_the_nearer_edge_in_pixels() {
        // 400x200: 10 px from the left is nearer than 10 px (of 200) = same, so use clear cases
        assert_eq!(edge_at(r(), at(0.02, 0.2)), Some(Edge::Left)); // 8 px vs 40 px
        assert_eq!(edge_at(r(), at(0.2, 0.02)), Some(Edge::Top)); // 80 px vs 4 px
        assert_eq!(edge_at(r(), at(0.98, 0.9)), Some(Edge::Right)); // 8 vs 20
    }

    #[test]
    fn the_borders_of_the_middle() {
        assert_eq!(edge_at(r(), at(0.25, 0.5)), Some(Edge::Into));
        assert_eq!(edge_at(r(), at(0.2499, 0.5)), Some(Edge::Left));
        assert_eq!(edge_at(r(), at(0.5, 0.75)), Some(Edge::Into));
    }

    #[test]
    fn outside_and_degenerate_rectangles_hit_nothing() {
        assert_eq!(edge_at(r(), Point::new(99.0, 60.0)), None);
        assert_eq!(edge_at(r(), Point::new(500.0, 60.0)), None); // half open: the right edge is out
        let flat = Rectangle::new(Point::new(0.0, 0.0), Size::new(0.0, 10.0));
        assert_eq!(edge_at(flat, Point::new(0.0, 5.0)), None);
    }

    #[test]
    fn every_point_of_a_pane_has_exactly_one_zone_and_the_preview_contains_it() {
        let rect = Rectangle::new(Point::new(10.0, 20.0), Size::new(333.0, 177.0));
        for i in 0..=100 {
            for j in 0..=100 {
                let p = Point::new(
                    10.0 + 333.0 * i as f32 / 100.0 * 0.9999,
                    20.0 + 177.0 * j as f32 / 100.0 * 0.9999,
                );
                let e = edge_at(rect, p).expect("inside");
                assert!(preview(rect, e).contains(p), "{p:?} {e:?}");
            }
        }
    }

    #[test]
    fn the_pane_under_the_pointer() {
        let panes = [
            (
                PaneId(1),
                Rectangle::new(Point::new(0.0, 0.0), Size::new(100.0, 100.0)),
            ),
            (
                PaneId(2),
                Rectangle::new(Point::new(104.0, 0.0), Size::new(100.0, 100.0)),
            ),
        ];
        assert_eq!(
            target_at(&panes, Point::new(110.0, 50.0)),
            Some((PaneId(2), Edge::Left))
        );
        assert_eq!(target_at(&panes, Point::new(102.0, 50.0)), None); // on the divider
    }

    #[test]
    fn resolving_a_drop() {
        let pane = Payload::Pane(PaneId(1));
        assert_eq!(resolve(&pane, None), None);
        assert_eq!(resolve(&pane, Some((PaneId(1), Edge::Left))), None);
        assert_eq!(
            resolve(&pane, Some((PaneId(2), Edge::Into))),
            Some(ShellMsg::MovePane {
                pane: PaneId(1),
                target: PaneId(2),
                edge: Edge::Into
            })
        );
        let view = Payload::View(ViewId("files.tree".into()));
        assert_eq!(
            resolve(&view, Some((PaneId(2), Edge::Right))),
            Some(ShellMsg::ViewToPane {
                view: ViewId("files.tree".into()),
                target: Some(PaneId(2)),
                edge: Edge::Right
            })
        );
    }

    #[test]
    fn previews_are_half_a_pane_or_all_of_it() {
        let p = preview(r(), Edge::Left);
        assert_eq!((p.x, p.width, p.height), (100.0, 200.0, 200.0));
        let p = preview(r(), Edge::Bottom);
        assert_eq!((p.y, p.height), (150.0, 100.0));
        assert_eq!(preview(r(), Edge::Into), r());
    }
}
