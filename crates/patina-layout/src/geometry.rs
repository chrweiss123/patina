// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the panes of a page lie for a given area.

use patina_ids::{PaneId, TabId};

use crate::model::*;
use crate::ops::shares;

/// The thickness of a divider in pixels that `Window::geometry` uses.
pub const DIVIDER: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
}

/// The divider between part `index` and `index + 1` of the split at `path`.
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    pub path: Vec<usize>,
    pub index: usize,
    pub axis: Axis,
    pub rect: Rect,
    /// The length along the axis that the weights share (the split without its dividers): a
    /// drag of `px` pixels is `px / span` for `Window::resize`.
    pub span: f32,
}

/// The area a stack covers (the active item fills all of it); the tab strip is drawn inside.
#[derive(Clone, Debug, PartialEq)]
pub struct StackArea {
    pub path: Vec<usize>,
    pub rect: Rect,
    pub items: usize,
    pub active: usize,
}

/// The rectangles of one page. Panes, dividers and the area of nothing else tile `area`
/// exactly (up to rounding of `f32`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    pub area: Size,
    /// The shown panes (the active item of every stack; only the zoomed pane under a zoom).
    pub panes: Vec<(PaneId, Rect)>,
    pub dividers: Vec<Divider>,
    pub stacks: Vec<StackArea>,
}

fn clean(v: f32) -> f32 {
    if v.is_finite() {
        v.max(0.0)
    } else {
        0.0
    }
}

impl Window {
    /// The geometry of a page with dividers of `DIVIDER` pixels; empty for an unknown page.
    pub fn geometry(&self, page: TabId, area: Size) -> Geometry {
        self.page(page)
            .map(|p| p.geometry(area, DIVIDER, true))
            .unwrap_or_default()
    }
}

impl Page {
    /// The geometry with dividers of `divider` pixels. With `honour_zoom` false the zoom is
    /// ignored (the layout as it is under a zoom, for finding the neighbour of a zoomed pane).
    pub fn geometry(&self, area: Size, divider: f32, honour_zoom: bool) -> Geometry {
        let area = Size {
            width: clean(area.width),
            height: clean(area.height),
        };
        let full = Rect {
            x: 0.0,
            y: 0.0,
            width: area.width,
            height: area.height,
        };
        let mut g = Geometry {
            area,
            ..Geometry::default()
        };
        if let (true, Some(z)) = (honour_zoom, self.zoom) {
            if self.contains(z) {
                g.panes.push((z, full));
                return g;
            }
        }
        lay(&self.root, full, clean(divider), &mut Vec::new(), &mut g);
        g
    }
}

fn lay(node: &Node, rect: Rect, d: f32, path: &mut Vec<usize>, g: &mut Geometry) {
    match node {
        Node::Leaf(l) => g.panes.push((l.id, rect)),
        Node::Stack { items, active } => {
            g.stacks.push(StackArea {
                path: path.clone(),
                rect,
                items: items.len(),
                active: *active,
            });
            if let Some(n) = items.get(*active) {
                path.push(*active);
                lay(n, rect, d, path, g);
                path.pop();
            }
        }
        Node::Split { axis, parts } => {
            let side = *axis == Axis::Vertical; // parts left to right
            let (start, extent) = if side {
                (rect.x, rect.width)
            } else {
                (rect.y, rect.height)
            };
            let gaps = (parts.len() - 1) as f32;
            // Dividers shrink when there is no room for them, so that the parts still tile.
            let d = d.min(extent / gaps);
            let avail = extent - d * gaps;
            let s = shares(&parts.iter().map(|p| p.weight).collect::<Vec<_>>());
            let end = start + extent;
            let mut pos = start;
            for (i, (p, share)) in parts.iter().zip(&s).enumerate() {
                let size = if i + 1 == parts.len() {
                    end - pos
                } else {
                    avail * share
                };
                let r = if side {
                    Rect {
                        x: pos,
                        y: rect.y,
                        width: size,
                        height: rect.height,
                    }
                } else {
                    Rect {
                        x: rect.x,
                        y: pos,
                        width: rect.width,
                        height: size,
                    }
                };
                path.push(i);
                lay(&p.node, r, d, path, g);
                path.pop();
                pos += size;
                if i + 1 < parts.len() {
                    let dr = if side {
                        Rect {
                            x: pos,
                            y: rect.y,
                            width: d,
                            height: rect.height,
                        }
                    } else {
                        Rect {
                            x: rect.x,
                            y: pos,
                            width: rect.width,
                            height: d,
                        }
                    };
                    g.dividers.push(Divider {
                        path: path.clone(),
                        index: i,
                        axis: *axis,
                        rect: dr,
                        span: avail,
                    });
                    pos += d;
                }
            }
        }
    }
}

impl Geometry {
    /// The rectangle of a shown pane.
    pub fn rect(&self, pane: PaneId) -> Option<Rect> {
        self.panes
            .iter()
            .find(|(id, _)| *id == pane)
            .map(|(_, r)| *r)
    }

    /// The shown pane at a point.
    pub fn pane_at(&self, x: f32, y: f32) -> Option<PaneId> {
        self.panes
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(id, _)| *id)
    }

    /// The divider within `grab` pixels of a point (the nearest one).
    pub fn divider_at(&self, x: f32, y: f32, grab: f32) -> Option<&Divider> {
        self.dividers
            .iter()
            .filter_map(|d| {
                let r = d.rect;
                let dx = (r.x - x).max(x - r.right()).max(0.0);
                let dy = (r.y - y).max(y - r.bottom()).max(0.0);
                (dx <= grab && dy <= grab).then_some((dx.max(dy), d))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, d)| d)
    }

    /// The shown pane next to `from` in `dir`: of those that lie beyond its edge and overlap it
    /// across, the nearest, then the one that overlaps most, then the first in reading order.
    pub fn neighbour(&self, from: PaneId, dir: Dir) -> Option<PaneId> {
        const EPS: f32 = 0.01;
        let r = self.rect(from)?;
        let mut best: Option<(f32, f32, PaneId)> = None;
        for (id, c) in &self.panes {
            if *id == from {
                continue;
            }
            let (gap, overlap) = match dir {
                Dir::Left => (r.x - c.right(), span(r.y, r.bottom(), c.y, c.bottom())),
                Dir::Right => (c.x - r.right(), span(r.y, r.bottom(), c.y, c.bottom())),
                Dir::Up => (r.y - c.bottom(), span(r.x, r.right(), c.x, c.right())),
                Dir::Down => (c.y - r.bottom(), span(r.x, r.right(), c.x, c.right())),
            };
            if gap < -EPS || overlap <= EPS {
                continue;
            }
            let better =
                best.is_none_or(|(g, o, _)| gap < g - EPS || (gap <= g + EPS && overlap > o + EPS));
            if better {
                best = Some((gap, overlap, *id));
            }
        }
        best.map(|(_, _, id)| id)
    }
}

/// The length two ranges share.
fn span(a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    a1.min(b1) - a0.max(b0)
}
