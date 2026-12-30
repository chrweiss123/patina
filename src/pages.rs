// SPDX-License-Identifier: GPL-3.0-or-later
//! The panes of one tab: a `patina_layout::Page` (the structure: tree, weights, focus, zoom)
//! and the content of every leaf, kept by pane id.
//!
//! The page is the single source of truth. Until the shell widgets draw the tree (see
//! `src/shell/`), the tab is shown by iced's `pane_grid`; its state is derived from the page
//! after every change of the structure (`grid`), and a divider that the user drags is mapped
//! back to weights (`on_resize`). No other code touches the grid.
//!
//! A pane id is the id of its leaf (`session::PaneId`), so a handle and `Pane::id` are the same
//! number. Ids are never reused within a session (the app counts them).

use std::collections::HashMap;

use iced::widget::pane_grid::{self, Configuration};
use patina_ids::{PaneId as LeafId, PaneKind, TabId};
pub use patina_layout::{Axis, Dir, Edge};
use patina_layout::{Geometry, Leaf, Node, Page, Part, Size};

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
    /// What `pane_grid` draws; rebuilt from `page` by `sync`.
    grid: pane_grid::State<PaneId>,
    /// The dividers of `grid`: (path of the split in the tree, index of the divider in it).
    dividers: HashMap<pane_grid::Split, (Vec<usize>, usize)>,
}

impl<T> Panes<T> {
    /// One pane, focused. The page id is set by the tab (`set_tab`).
    pub fn new(id: PaneId, content: T) -> Self {
        let mut panes = Self::from_page(
            Page::new(TabId(0), leaf(id)),
            HashMap::from([(id, content)]),
        );
        panes.sync();
        panes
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
        let mut panes = Self::from_page(page, contents);
        panes.sync();
        Some(panes)
    }

    fn from_page(page: Page, contents: HashMap<PaneId, T>) -> Self {
        Self {
            page,
            contents,
            grid: pane_grid::State::new(0).0,
            dividers: HashMap::new(),
        }
    }

    /// A tree from the binary configuration of iced (builders of grids and of tmux layouts).
    pub fn from_configuration(
        config: Configuration<T>,
        id_of: &dyn Fn(&T) -> PaneId,
    ) -> Option<Self> {
        let mut contents = HashMap::new();
        let root = node_of(config, id_of, &mut contents)?;
        let focus = root.first_visible()?.0;
        Self::from_tree(TabId(0), root, focus, None, contents)
    }

    pub fn set_tab(&mut self, id: u64) {
        self.page.id = TabId(id);
    }

    /// The page: the tree, the focus, the zoom.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "read by the session code of the next step")
    )]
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
        let ended = zoomed && self.page.zoom.is_none();
        self.sync();
        ended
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
        let shown = self.page.toggle_zoom(leaf_id(id)).unwrap_or(false);
        self.sync();
        shown
    }

    /// Shows all panes again; returns whether a pane was maximised.
    pub fn restore(&mut self) -> bool {
        let was = self.page.zoom.take().is_some();
        if was {
            self.sync();
        }
        was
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
        self.sync();
        Ok(())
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
                    if self.page.resize(&parent, at, delta).is_ok() {
                        self.sync();
                    }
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
        self.sync();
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
            self.sync();
        }
        moved
    }

    /// Exchanges the places of two panes.
    pub fn swap(&mut self, a: PaneId, b: PaneId) -> bool {
        let swapped = self.page.swap(leaf_id(a), leaf_id(b)).is_ok();
        if swapped {
            self.sync();
        }
        swapped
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
        self.sync();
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

    /// Gives every part of every split the same share (the shell widgets' "equalize").
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "used by the shell widgets (stage 2)")
    )]
    pub fn equalize(&mut self) {
        self.page.equalize();
        self.sync_ratios();
    }

    // ---- the grid of iced ----

    /// What `pane_grid` shows: the content of a handle is the pane id.
    pub fn grid(&self) -> &pane_grid::State<PaneId> {
        &self.grid
    }

    /// The tree as iced lays it out (for the canvas behind see-through panes).
    pub fn grid_layout(&self) -> &pane_grid::Node {
        self.grid.layout()
    }

    /// A divider was dragged to `ratio` (the share of the part before it among the parts from
    /// there on). Maps it to weights; `false` if the divider is unknown.
    pub fn on_resize(&mut self, split: pane_grid::Split, ratio: f32) -> bool {
        let Some((path, index)) = self.dividers.get(&split).cloned() else {
            return false;
        };
        let Some(Node::Split { parts, .. }) = self.page.root.at(&path) else {
            return false;
        };
        let rest: f32 = parts[index..].iter().map(|p| p.weight).sum();
        let delta = ratio.clamp(0.0, 1.0) * rest - parts[index].weight;
        if self.page.resize(&path, index, delta).is_err() {
            return false;
        }
        self.sync_ratios();
        true
    }

    /// Rebuilds the grid after a change of the structure.
    fn sync(&mut self) {
        let mut grid = pane_grid::State::with_configuration(configuration(&self.page.root));
        self.dividers.clear();
        index_dividers(
            &self.page.root,
            grid.layout(),
            &mut Vec::new(),
            &mut self.dividers,
        );
        if let Some(zoom) = self.page.zoom {
            if let Some(handle) = handle_of(&grid, zoom.0) {
                grid.maximize(handle);
            }
        }
        self.grid = grid;
    }

    /// Brings the ratios of the grid in line with the weights (a drag changes no structure and
    /// the grid keeps its dividers, so one that is being dragged stays the same).
    fn sync_ratios(&mut self) {
        for (split, (path, index)) in &self.dividers {
            if let Some(Node::Split { parts, .. }) = self.page.root.at(path) {
                let rest: f32 = parts[*index..].iter().map(|p| p.weight).sum();
                if rest > 0.0 {
                    self.grid.resize(*split, parts[*index].weight / rest);
                }
            }
        }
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

fn handle_of(grid: &pane_grid::State<PaneId>, id: PaneId) -> Option<pane_grid::Pane> {
    grid.iter()
        .find(|(_, content)| **content == id)
        .map(|(h, _)| *h)
}

/// The binary configuration iced draws: the parts of a split are a chain, every divider cuts
/// the part before it from the rest. A stack shows its active item.
fn configuration(node: &Node) -> Configuration<PaneId> {
    match node {
        Node::Leaf(l) => Configuration::Pane(l.id.0),
        Node::Stack { items, active } => items
            .get(*active)
            .or_else(|| items.first())
            .map_or(Configuration::Pane(0), configuration),
        Node::Split { axis, parts } => chain(axis_of(*axis), parts),
    }
}

fn chain(axis: pane_grid::Axis, parts: &[Part]) -> Configuration<PaneId> {
    match parts {
        [] => Configuration::Pane(0),
        [only] => configuration(&only.node),
        [first, rest @ ..] => {
            let all: f32 = parts.iter().map(|p| p.weight).sum();
            Configuration::Split {
                axis,
                ratio: if all > 0.0 { first.weight / all } else { 0.5 },
                a: Box::new(configuration(&first.node)),
                b: Box::new(chain(axis, rest)),
            }
        }
    }
}

fn axis_of(axis: Axis) -> pane_grid::Axis {
    match axis {
        Axis::Horizontal => pane_grid::Axis::Horizontal,
        Axis::Vertical => pane_grid::Axis::Vertical,
    }
}

/// Walks the tree and the grid built from it together and names every grid divider.
fn index_dividers(
    node: &Node,
    drawn: &pane_grid::Node,
    path: &mut Vec<usize>,
    out: &mut HashMap<pane_grid::Split, (Vec<usize>, usize)>,
) {
    match node {
        Node::Leaf(_) => {}
        Node::Stack { items, active } => {
            if let Some(item) = items.get(*active) {
                path.push(*active);
                index_dividers(item, drawn, path, out);
                path.pop();
            }
        }
        Node::Split { parts, .. } => {
            let mut cur = drawn;
            for (index, part) in parts.iter().enumerate() {
                path.push(index);
                if index + 1 < parts.len() {
                    if let pane_grid::Node::Split { id, a, b, .. } = cur {
                        out.insert(*id, (path[..path.len() - 1].to_vec(), index));
                        index_dividers(&part.node, a, path, out);
                        cur = b;
                    }
                } else {
                    index_dividers(&part.node, cur, path, out);
                }
                path.pop();
            }
        }
    }
}

/// The tree of a binary configuration: a split inside a split of the same axis becomes one part
/// more (`Node::binary` normalizes).
fn node_of<T>(
    config: Configuration<T>,
    id_of: &dyn Fn(&T) -> PaneId,
    contents: &mut HashMap<PaneId, T>,
) -> Option<Node> {
    match config {
        Configuration::Pane(content) => {
            let id = id_of(&content);
            contents
                .insert(id, content)
                .is_none()
                .then(|| Node::Leaf(leaf(id)))
        }
        Configuration::Split { axis, ratio, a, b } => {
            let axis = match axis {
                pane_grid::Axis::Horizontal => Axis::Horizontal,
                pane_grid::Axis::Vertical => Axis::Vertical,
            };
            Some(Node::binary(
                axis,
                ratio,
                node_of(*a, id_of, contents)?,
                node_of(*b, id_of, contents)?,
            ))
        }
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
    fn a_dragged_divider_changes_weights_and_keeps_the_grid_dividers() {
        let mut panes = row();
        let dividers: Vec<_> = panes.grid().layout().splits().copied().collect();
        assert_eq!(dividers.len(), 2);
        // The first divider of the chain: the share of pane 0 among all three.
        let first = *panes.dividers.iter().find(|(_, (_, i))| *i == 0).unwrap().0;
        assert!(panes.on_resize(first, 0.6));
        let w = weights(&panes);
        assert!(
            (w[0] - 0.6).abs() < 1e-5 && (w.iter().sum::<f32>() - 1.0).abs() < 1e-5,
            "{w:?}"
        );
        // The grid kept its split ids, so a drag in progress goes on, and shows the new share.
        let after: Vec<_> = panes.grid().layout().splits().copied().collect();
        assert_eq!(dividers, after);
        // The second divider: the share of pane 1 among panes 1 and 2.
        let second = *panes.dividers.iter().find(|(_, (_, i))| *i == 1).unwrap().0;
        assert!(panes.on_resize(second, 0.25));
        let w = weights(&panes);
        assert!((w[1] / (w[1] + w[2]) - 0.25).abs() < 1e-4, "{w:?}");
        assert!((w[0] - 0.6).abs() < 1e-4, "pane 0 keeps its share: {w:?}");
        // A divider far past the minimum stops at it; an unknown one does nothing.
        assert!(panes.on_resize(first, 0.0));
        assert!(weights(&panes)[0] >= patina_layout::MIN_SHARE - 1e-6);
        let mut other = row();
        let foreign = *other.dividers.keys().next().unwrap();
        let mut single = Panes::new(0, 0u64);
        assert!(!single.on_resize(foreign, 0.5));
        other.restore();
    }

    #[test]
    fn the_grid_shows_the_zoom_and_the_weights() {
        let mut panes = row();
        panes.split_ratio(Axis::Horizontal, 2, 3, 3, 0.25).unwrap();
        assert!(panes.maximize(3));
        assert_eq!(panes.maximized(), Some(3));
        let shown = panes
            .grid()
            .maximized()
            .and_then(|h| panes.grid().get(h))
            .copied();
        assert_eq!(shown, Some(3));
        assert!(!panes.maximize(1), "one zoom at a time");
        assert!(panes.restore());
        assert_eq!(panes.grid().maximized(), None);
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
        let first = *panes.dividers.iter().find(|(_, (_, i))| *i == 0).unwrap().0;
        panes.on_resize(first, 0.7);
        panes.equalize();
        assert!(weights(&panes).iter().all(|w| (w - 1.0 / 3.0).abs() < 1e-5));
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
