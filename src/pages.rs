// SPDX-License-Identifier: GPL-3.0-or-later
//! The panes of one tab: a `patina_layout::Page` (the structure: tree, weights, focus, zoom)
//! and the content of every leaf, kept by pane id.
//!
//! The page is the single source of truth: the shell widgets (`src/shell/`) draw its tree and
//! their messages come back as the operations below.
//!
//! A pane id is the id of its leaf (`session::PaneId`), so a handle and `Pane::id` are the same
//! number. Ids are never reused within a session (the app counts them).

use std::collections::HashMap;

use patina_ids::{PaneId as LeafId, PaneKind, TabId};
pub use patina_layout::{Axis, Dir, Edge};
use patina_layout::{Geometry, Leaf, Node, Page, Size};

use crate::session::PaneId;

/// The kind of every pane in 3.0 so far: a terminal (a plugin view in a pane is one, too, until
/// the kinds of the shell are wired).
pub const TERMINAL: &str = "terminal";

fn leaf_id(id: PaneId) -> LeafId {
    LeafId(id)
}

pub fn leaf(id: PaneId) -> Leaf {
    Leaf::new(leaf_id(id), PaneKind(TERMINAL.to_owned()))
}

/// The panes of a tab: structure and content.
pub struct Panes<T> {
    page: Page,
    contents: HashMap<PaneId, T>,
}

/// A tree of panes written as binary splits (`ratio` is the share of `a`): what builders of
/// grids and of tmux layouts make. `Panes::from_shape` turns it into a page.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape<T> {
    Pane(T),
    Split {
        axis: Axis,
        ratio: f32,
        a: Box<Shape<T>>,
        b: Box<Shape<T>>,
    },
}

impl<T> Panes<T> {
    /// One pane, focused. The page id is set by the tab (`set_tab`).
    pub fn new(id: PaneId, content: T) -> Self {
        Self::from_page(
            Page::new(TabId(0), leaf(id)),
            HashMap::from([(id, content)]),
        )
    }

    /// A tree of panes. `None` unless the tree holds exactly the panes of `contents`, each once,
    /// and the focus is one of them (a page that fails `validate` is refused, too).
    pub fn from_tree(
        tab: TabId,
        root: Node,
        focus: PaneId,
        zoom: Option<PaneId>,
        contents: HashMap<PaneId, T>,
    ) -> Option<Self> {
        let page = Page {
            id: tab,
            title: None,
            root,
            focus: leaf_id(focus),
            zoom: zoom.map(leaf_id),
        };
        Self::from_valid_page(page, contents)
    }

    /// A page (read from a file) and the contents of its leaves; see `from_tree`.
    pub fn from_valid_page(page: Page, contents: HashMap<PaneId, T>) -> Option<Self> {
        page.validate().ok()?;
        let leaves = page.panes();
        if leaves.len() != contents.len() || leaves.iter().any(|l| !contents.contains_key(&l.id.0))
        {
            return None;
        }
        Some(Self::from_page(page, contents))
    }

    fn from_page(page: Page, contents: HashMap<PaneId, T>) -> Self {
        Self { page, contents }
    }

    /// A tree from binary splits (builders of grids and of tmux layouts).
    pub fn from_shape(shape: Shape<T>, id_of: &dyn Fn(&T) -> PaneId) -> Option<Self> {
        let mut contents = HashMap::new();
        let root = node_of(shape, id_of, &mut contents)?;
        let focus = root.first_visible()?.0;
        Self::from_tree(TabId(0), root, focus, None, contents)
    }

    pub fn set_tab(&mut self, id: u64) {
        self.page.id = TabId(id);
    }

    /// The page: the tree, the focus, the zoom.
    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn layout(&self) -> &Node {
        &self.page.root
    }

    pub fn len(&self) -> usize {
        self.contents.len()
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.contents.contains_key(&id)
    }

    pub fn get(&self, id: PaneId) -> Option<&T> {
        self.contents.get(&id)
    }

    pub fn get_mut(&mut self, id: PaneId) -> Option<&mut T> {
        self.contents.get_mut(&id)
    }

    /// The panes in reading order (see `order`).
    pub fn iter(&self) -> impl Iterator<Item = (PaneId, &T)> {
        self.order()
            .into_iter()
            .filter_map(|id| self.contents.get(&id).map(|content| (id, content)))
    }

    /// In no particular order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (PaneId, &mut T)> {
        self.contents.iter_mut().map(|(id, content)| (*id, content))
    }

    /// The contents in no particular order.
    pub fn into_values(self) -> impl Iterator<Item = T> {
        self.contents.into_values()
    }

    /// The pane ids in reading order: top to bottom, left to right as the tree is laid out (the
    /// order of `TabSnap::focus`).
    pub fn order(&self) -> Vec<PaneId> {
        self.page.panes().iter().map(|l| l.id.0).collect()
    }

    pub fn focus(&self) -> PaneId {
        self.page.focus.0
    }

    /// Focuses a pane of the tab. A zoom on another pane ends (the others come back).
    /// Returns whether the zoom ended.
    pub fn set_focus(&mut self, id: PaneId) -> bool {
        let zoomed = self.page.zoom.is_some();
        if !self.contains(id) || self.page.set_focus(leaf_id(id)).is_err() {
            return false;
        }
        zoomed && self.page.zoom.is_none()
    }

    /// The pane shown alone, if any.
    pub fn maximized(&self) -> Option<PaneId> {
        self.page.zoom.map(|id| id.0)
    }

    /// Shows `id` alone. A lone pane cannot be maximised.
    pub fn maximize(&mut self, id: PaneId) -> bool {
        if self.maximized().is_some() || self.len() < 2 || !self.contains(id) {
            return false;
        }
        self.page.toggle_zoom(leaf_id(id)).unwrap_or(false)
    }

    /// Shows all panes again; returns whether a pane was maximised.
    pub fn restore(&mut self) -> bool {
        self.page.zoom.take().is_some()
    }

    /// Puts `content` next to `target` (after it, or before it), halving the share of `target`.
    /// The focus stays where it is; a maximised pane is restored. `Err` gives the content back (no such
    /// target, the id is used, a limit of the layout).
    pub fn split_beside(
        &mut self,
        axis: Axis,
        target: PaneId,
        id: PaneId,
        content: T,
        after: bool,
    ) -> Result<(), T> {
        let focus = self.page.focus;
        if self.contents.contains_key(&id)
            || self
                .page
                .split(leaf_id(target), axis, leaf(id), after)
                .is_err()
        {
            return Err(content);
        }
        // The app moves the focus itself (it has more to do than the page knows).
        self.page.focus = focus;
        self.contents.insert(id, content);
        Ok(())
    }

    /// Whether the tree is nested as deeply as it may be at `target`: another split there is
    /// refused (see `patina_layout::MAX_DEPTH`).
    pub fn too_deep_to_split(&self, target: PaneId) -> bool {
        self.page
            .root
            .path_to(leaf_id(target))
            .is_some_and(|path| path.len() + 2 > patina_layout::MAX_DEPTH)
    }

    /// `split_beside` after the target.
    pub fn split(&mut self, axis: Axis, target: PaneId, id: PaneId, content: T) -> Result<(), T> {
        self.split_beside(axis, target, id, content, true)
    }

    /// Like `split`, and the target keeps `ratio` of the room of both (clamped to the layout's
    /// smallest share).
    pub fn split_ratio(
        &mut self,
        axis: Axis,
        target: PaneId,
        id: PaneId,
        content: T,
        ratio: f32,
    ) -> Result<(), T> {
        self.split(axis, target, id, content)?;
        // The new pane sits right after the target in the same split.
        if let Some((_, parent)) = self
            .page
            .root
            .path_to(leaf_id(id))
            .as_deref()
            .and_then(<[usize]>::split_last)
        {
            if let Some(Node::Split { parts, .. }) = self.page.root.at(parent) {
                let at = self
                    .page
                    .root
                    .path_to(leaf_id(target))
                    .and_then(|p| p.last().copied());
                if let Some(at) = at.filter(|at| at + 1 < parts.len()) {
                    let both = parts[at].weight + parts[at + 1].weight;
                    let delta = ratio.clamp(0.0, 1.0) * both - parts[at].weight;
                    let parent = parent.to_vec();
                    let _ = self.page.resize(&parent, at, delta);
                }
            }
        }
        Ok(())
    }

    /// Takes a pane out; its room goes to a neighbour. Returns its content and the neighbour.
    /// `None` (nothing changes) if the pane is unknown or the last one.
    pub fn close(&mut self, id: PaneId) -> Option<(T, PaneId)> {
        let (_, sibling) = self.page.close(leaf_id(id)).ok()?;
        let content = self.contents.remove(&id)?;
        Some((content, sibling.0))
    }

    /// Moves `pane` to the `edge` of `target` (the target is split); the focus stays. `false` and
    /// nothing changed when the panes are the same or unknown.
    pub fn move_pane(&mut self, pane: PaneId, target: PaneId, edge: Edge) -> bool {
        let focus = self.page.focus;
        let moved = self
            .page
            .move_pane(leaf_id(pane), leaf_id(target), edge)
            .is_ok();
        if moved {
            self.page.focus = focus;
        }
        moved
    }

    /// Exchanges the places of two panes.
    pub fn swap(&mut self, a: PaneId, b: PaneId) -> bool {
        self.page.swap(leaf_id(a), leaf_id(b)).is_ok()
    }

    /// Replaces the whole tree (a layout that comes from outside, as tmux's). Every leaf must be
    /// a pane of the tab or in `fresh` (taken from it); panes the tree leaves out are returned.
    /// The focus stays if its pane stays, else it goes to the first pane; the zoom ends.
    /// `None`, and nothing changed, if the tree is not valid or names an unknown pane.
    pub fn replace_tree(&mut self, root: Node, fresh: &mut HashMap<PaneId, T>) -> Option<Vec<T>> {
        let ids: Vec<PaneId> = root.leaves().iter().map(|l| l.id.0).collect();
        if ids
            .iter()
            .any(|id| !self.contents.contains_key(id) && !fresh.contains_key(id))
        {
            return None;
        }
        let focus = ids
            .iter()
            .copied()
            .find(|id| leaf_id(*id) == self.page.focus)
            .or(ids.first().copied())?;
        let page = Page {
            id: self.page.id,
            title: self.page.title.clone(),
            root,
            focus: leaf_id(focus),
            zoom: None,
        };
        page.validate().ok()?;
        for id in &ids {
            if !self.contents.contains_key(id) {
                let content = fresh.remove(id)?;
                self.contents.insert(*id, content);
            }
        }
        let gone: Vec<PaneId> = self
            .contents
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        let dropped = gone
            .iter()
            .filter_map(|id| self.contents.remove(id))
            .collect();
        self.page = page;
        Some(dropped)
    }

    /// The pane that lies next to `from` in `dir`, by the layout.
    pub fn adjacent(&self, from: PaneId, dir: Dir) -> Option<PaneId> {
        self.geometry(Size {
            width: 1000.0,
            height: 1000.0,
        })
        .neighbour(leaf_id(from), dir)
        .map(|id| id.0)
    }

    /// The rectangles of the panes in an area (the zoom is not honoured: every pane has one).
    pub fn geometry(&self, area: Size) -> Geometry {
        self.page.geometry(area, patina_layout::DIVIDER, false)
    }

    /// Gives the parts of the split at `path` the same share. `false`: no such split.
    pub fn equalize_at(&mut self, path: &[usize]) -> bool {
        self.page.equalize_at(path).is_ok()
    }

    /// A divider moved: part `index` of the split at `path` grows by `delta`, a fraction of the
    /// whole split (the layout keeps every part above its smallest share). `false`: nothing
    /// changed.
    pub fn resize(&mut self, path: &[usize], index: usize, delta: f32) -> bool {
        self.page.resize(path, index, delta).is_ok()
    }
}

/// Visits every leaf of a tree (also the hidden ones of a stack).
pub fn map_leaves(node: &mut Node, f: &mut dyn FnMut(&mut Leaf)) {
    match node {
        Node::Leaf(l) => f(l),
        Node::Split { parts, .. } => parts.iter_mut().for_each(|p| map_leaves(&mut p.node, f)),
        Node::Stack { items, .. } => items.iter_mut().for_each(|n| map_leaves(n, f)),
    }
}

/// The tree of a shape: a split inside a split of the same axis becomes one part more
/// (`Node::binary` normalizes).
fn node_of<T>(
    config: Shape<T>,
    id_of: &dyn Fn(&T) -> PaneId,
    contents: &mut HashMap<PaneId, T>,
) -> Option<Node> {
    match config {
        Shape::Pane(content) => {
            let id = id_of(&content);
            contents
                .insert(id, content)
                .is_none()
                .then(|| Node::Leaf(leaf(id)))
        }
        Shape::Split { axis, ratio, a, b } => Some(Node::binary(
            axis,
            ratio,
            node_of(*a, id_of, contents)?,
            node_of(*b, id_of, contents)?,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weights(panes: &Panes<u64>) -> Vec<f32> {
        match panes.layout() {
            Node::Split { parts, .. } => parts.iter().map(|p| p.weight).collect(),
            _ => Vec::new(),
        }
    }

    /// Three panes side by side: 0 | 1 | 2.
    fn row() -> Panes<u64> {
        let mut panes = Panes::new(0, 0u64);
        panes.split(Axis::Vertical, 0, 1, 1).unwrap();
        panes.split(Axis::Vertical, 1, 2, 2).unwrap();
        panes
    }

    #[test]
    fn splits_keep_the_focus_and_read_in_order() {
        let panes = row();
        assert_eq!(panes.order(), vec![0, 1, 2]);
        assert_eq!(panes.focus(), 0, "the app moves the focus itself");
        assert_eq!(
            panes.iter().map(|(id, _)| id).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert!(matches!(panes.layout(), Node::Split { parts, .. } if parts.len() == 3));
    }

    #[test]
    fn a_used_id_or_an_unknown_target_gives_the_content_back() {
        let mut panes = row();
        assert_eq!(panes.split(Axis::Vertical, 0, 1, 77), Err(77));
        assert_eq!(panes.split(Axis::Vertical, 9, 5, 78), Err(78));
        assert_eq!(panes.len(), 3);
    }

    #[test]
    fn closing_names_the_neighbour_and_moves_the_focus_with_it() {
        let mut panes = row();
        panes.set_focus(2);
        assert_eq!(panes.close(2), Some((2, 1)));
        assert_eq!(panes.focus(), 1);
        assert_eq!(panes.close(9), None);
        assert_eq!(panes.close(0), Some((0, 1)));
        assert_eq!(
            panes.close(1),
            None,
            "the last pane stays; the tab closes instead"
        );
    }

    #[test]
    fn a_dragged_divider_changes_weights() {
        let mut panes = row();
        // 0.5 | 0.25 | 0.25. The first divider: pane 0 grows by 0.1 of the whole split.
        assert!(panes.resize(&[], 0, 0.1));
        let w = weights(&panes);
        assert!(
            (w[0] - 0.6).abs() < 1e-4 && (w.iter().sum::<f32>() - 1.0).abs() < 1e-5,
            "{w:?}"
        );
        // The second divider moves 1 and 2 against each other; pane 0 keeps its share.
        assert!(panes.resize(&[], 1, 0.05));
        let w2 = weights(&panes);
        assert!((w2[0] - w[0]).abs() < 1e-5, "{w2:?}");
        assert!(w2[1] > w[1] && w2[2] < w[2], "{w2:?}");
        // A divider far past the minimum stops at it; unknown dividers and paths do nothing.
        assert!(panes.resize(&[], 0, -5.0));
        assert!(weights(&panes)[0] >= patina_layout::MIN_SHARE - 1e-6);
        assert!(!panes.resize(&[], 7, 0.1));
        assert!(!panes.resize(&[4], 0, 0.1));
        assert!(!Panes::new(0, 0u64).resize(&[], 0, 0.1));
    }

    #[test]
    fn the_zoom_and_the_weights_are_in_the_page() {
        let mut panes = row();
        panes.split_ratio(Axis::Horizontal, 2, 3, 3, 0.25).unwrap();
        assert!(panes.maximize(3));
        assert_eq!(panes.maximized(), Some(3));
        assert_eq!(panes.page().zoom, Some(patina_ids::PaneId(3)));
        assert!(!panes.maximize(1), "one zoom at a time");
        assert!(panes.restore());
        assert_eq!(panes.page().zoom, None);
        // 3 sits below 2 with 25 % for 2.
        let (axis, w) = match panes.layout() {
            Node::Split { parts, .. } => match &parts[2].node {
                Node::Split { axis, parts } => (*axis, parts[0].weight),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        assert_eq!(axis, Axis::Horizontal);
        assert!((w - 0.25).abs() < 1e-5);
    }

    #[test]
    fn equalize_gives_every_part_the_same_share() {
        let mut panes = row();
        panes.resize(&[], 0, 0.3);
        assert!(panes.equalize_at(&[]));
        assert!(weights(&panes).iter().all(|w| (w - 1.0 / 3.0).abs() < 1e-5));
        panes.resize(&[], 1, 0.2);
        assert!(panes.equalize_at(&[]));
        assert!(weights(&panes).iter().all(|w| (w - 1.0 / 3.0).abs() < 1e-5));
        assert!(!panes.equalize_at(&[9]));
    }

    #[test]
    fn a_shape_becomes_a_tree_of_the_panes() {
        let shape = Shape::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(Shape::Pane(1u64)),
            b: Box::new(Shape::Split {
                axis: Axis::Vertical,
                ratio: 0.5,
                a: Box::new(Shape::Pane(2)),
                b: Box::new(Shape::Pane(3)),
            }),
        };
        let panes = Panes::from_shape(shape, &|v| *v).unwrap();
        assert_eq!(panes.order(), vec![1, 2, 3]);
        assert!(matches!(panes.layout(), Node::Split { parts, .. } if parts.len() == 3));
        let twice = Shape::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(Shape::Pane(1u64)),
            b: Box::new(Shape::Pane(1)),
        };
        assert!(Panes::from_shape(twice, &|v| *v).is_none());
    }

    #[test]
    fn a_tree_must_hold_each_pane_of_the_contents_once() {
        let mut contents = HashMap::from([(1u64, 1u64), (2, 2)]);
        let root = Node::binary(
            Axis::Vertical,
            0.5,
            Node::Leaf(leaf(1)),
            Node::Leaf(leaf(2)),
        );
        assert!(Panes::from_tree(TabId(1), root.clone(), 1, None, contents.clone()).is_some());
        assert!(
            Panes::from_tree(TabId(1), root.clone(), 3, None, contents.clone()).is_none(),
            "focus outside"
        );
        contents.insert(3, 3);
        assert!(
            Panes::from_tree(TabId(1), root, 1, None, contents).is_none(),
            "a pane without a leaf"
        );
        let twice = Node::binary(
            Axis::Vertical,
            0.5,
            Node::Leaf(leaf(1)),
            Node::Leaf(leaf(1)),
        );
        assert!(
            Panes::from_tree(TabId(1), twice, 1, None, HashMap::from([(1u64, 1u64)])).is_none()
        );
    }

    #[test]
    fn a_neighbour_is_found_by_the_layout() {
        let mut panes = row();
        panes.split(Axis::Horizontal, 1, 3, 3).unwrap();
        assert_eq!(panes.adjacent(0, Dir::Right), Some(1));
        assert_eq!(panes.adjacent(1, Dir::Down), Some(3));
        assert_eq!(panes.adjacent(3, Dir::Up), Some(1));
        assert_eq!(panes.adjacent(2, Dir::Right), None);
    }
}
