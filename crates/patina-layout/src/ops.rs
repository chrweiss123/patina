// SPDX-License-Identifier: GPL-3.0-or-later
//! The operations on a window. Each one checks everything first and changes the window only
//! when it cannot fail any more, so an `Err` leaves the window as it was.

use patina_ids::{valid_id, DockId, PaneId, PaneKind, TabId, ViewId};

use crate::geometry::Geometry;
use crate::model::*;

// ---- weights --------------------------------------------------------------------------------

/// The smallest share one of `n` parts keeps.
pub(crate) fn min_share(n: usize) -> f32 {
    MIN_SHARE.min(0.5 / n.max(1) as f32)
}

/// The shares (sum 1) the weights stand for: every part at least `min_share`. Weights that are
/// already normalized come back unchanged (so that normalizing twice changes nothing).
pub(crate) fn shares(ws: &[f32]) -> Vec<f32> {
    let n = ws.len();
    if n == 0 {
        return Vec::new();
    }
    let m = min_share(n);
    let clean: Vec<f32> = ws
        .iter()
        .map(|w| if w.is_finite() && *w > 0.0 { *w } else { 0.0 })
        .collect();
    let sum: f32 = clean.iter().sum();
    if !sum.is_finite() || sum <= 0.0 {
        return vec![1.0 / n as f32; n];
    }
    if (sum - 1.0).abs() < 1e-6 && clean.iter().all(|w| *w >= m - 1e-6) {
        return clean;
    }
    let mut fixed = vec![false; n];
    let mut out = vec![0.0f32; n];
    loop {
        let free_sum: f32 = (0..n).filter(|i| !fixed[*i]).map(|i| clean[i]).sum();
        let remaining = 1.0 - m * fixed.iter().filter(|f| **f).count() as f32;
        let mut changed = false;
        for i in 0..n {
            if fixed[i] {
                out[i] = m;
            } else {
                out[i] = if free_sum > 0.0 {
                    clean[i] / free_sum * remaining
                } else {
                    0.0
                };
                if out[i] < m {
                    fixed[i] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            return out;
        }
    }
}

fn set_shares(parts: &mut [Part]) {
    let s = shares(&parts.iter().map(|p| p.weight).collect::<Vec<_>>());
    for (p, w) in parts.iter_mut().zip(s) {
        p.weight = w;
    }
}

fn take(node: &mut Node) -> Node {
    std::mem::replace(
        node,
        Node::Leaf(Leaf::new(PaneId(0), PaneKind(String::new()))),
    )
}

/// The normal form: no split of one part, no split directly inside a split of the same axis, no
/// stack of one item, no stack in a stack, weights normalized, `active` in range.
pub(crate) fn normalize(node: &mut Node) {
    match node {
        Node::Leaf(_) => {}
        Node::Split { axis, parts } => {
            let axis = *axis;
            parts.iter_mut().for_each(|p| normalize(&mut p.node));
            let outer = shares(&parts.iter().map(|p| p.weight).collect::<Vec<_>>());
            let mut out = Vec::with_capacity(parts.len());
            for (p, s) in std::mem::take(parts).into_iter().zip(outer) {
                match p.node {
                    Node::Split {
                        axis: a2,
                        parts: inner,
                    } if a2 == axis => {
                        let inner_shares =
                            shares(&inner.iter().map(|q| q.weight).collect::<Vec<_>>());
                        for (q, is) in inner.into_iter().zip(inner_shares) {
                            out.push(Part {
                                weight: s * is,
                                node: q.node,
                            });
                        }
                    }
                    other => out.push(Part {
                        weight: s,
                        node: other,
                    }),
                }
            }
            set_shares(&mut out);
            *parts = out;
            if parts.len() == 1 {
                if let Some(p) = parts.pop() {
                    *node = p.node;
                }
            }
        }
        Node::Stack { items, active } => {
            items.iter_mut().for_each(normalize);
            let mut out = Vec::with_capacity(items.len());
            let mut new_active = 0;
            for (i, it) in std::mem::take(items).into_iter().enumerate() {
                match it {
                    Node::Stack {
                        items: inner,
                        active: ia,
                    } => {
                        if i == *active {
                            new_active = out.len() + ia.min(inner.len().saturating_sub(1));
                        }
                        out.extend(inner);
                    }
                    other => {
                        if i == *active {
                            new_active = out.len();
                        }
                        out.push(other);
                    }
                }
            }
            *items = out;
            *active = new_active.min(items.len().saturating_sub(1));
            if items.len() == 1 {
                if let Some(n) = items.pop() {
                    *node = n;
                }
            }
        }
    }
}

/// Makes every stack on the way to `path` show the item that leads there.
fn reveal(root: &mut Node, path: &[usize]) {
    let mut node = root;
    for i in path {
        if let Node::Stack { active, .. } = node {
            *active = *i;
        }
        match node.child_mut(*i) {
            Some(n) => node = n,
            None => return,
        }
    }
}

fn equalize_node(node: &mut Node) {
    match node {
        Node::Leaf(_) => {}
        Node::Split { parts, .. } => {
            let w = 1.0 / parts.len() as f32;
            for p in parts.iter_mut() {
                p.weight = w;
                equalize_node(&mut p.node);
            }
        }
        Node::Stack { items, .. } => items.iter_mut().for_each(equalize_node),
    }
}

/// Takes the node at `path` out of the tree. A part's weight goes to its neighbour (the one
/// before, else the one after). The caller normalizes afterwards.
fn remove_at(root: &mut Node, path: &[usize]) -> Result<Node, LayoutError> {
    let (last, parent_path) = path.split_last().ok_or(LayoutError::BadPath)?;
    let parent = root.at_mut(parent_path).ok_or(LayoutError::BadPath)?;
    match parent {
        Node::Split { parts, .. } if parts.len() >= 2 && *last < parts.len() => {
            let removed = parts.remove(*last);
            parts[last.saturating_sub(1)].weight += removed.weight;
            Ok(removed.node)
        }
        Node::Stack { items, active } if items.len() >= 2 && *last < items.len() => {
            let removed = items.remove(*last);
            if *last < *active {
                *active -= 1;
            }
            *active = (*active).min(items.len() - 1);
            Ok(removed)
        }
        _ => Err(LayoutError::BadPath),
    }
}

fn wrap(old: Node, new: Node, edge: Edge, new_weight: f32) -> Node {
    let (axis, new_first) = match edge {
        Edge::Left => (Axis::Vertical, true),
        Edge::Right => (Axis::Vertical, false),
        Edge::Top => (Axis::Horizontal, true),
        Edge::Bottom => (Axis::Horizontal, false),
        Edge::Into => {
            return Node::Stack {
                items: vec![old, new],
                active: 1,
            };
        }
    };
    let (a, b) = if new_first {
        (
            Part {
                weight: new_weight,
                node: new,
            },
            Part {
                weight: 1.0 - new_weight,
                node: old,
            },
        )
    } else {
        (
            Part {
                weight: 1.0 - new_weight,
                node: old,
            },
            Part {
                weight: new_weight,
                node: new,
            },
        )
    };
    Node::Split {
        axis,
        parts: vec![a, b],
    }
}

/// Puts `new` at `edge` of the node at `path`. With `Edge::Into` it joins the stack the node is
/// an item of, else it makes one.
fn insert_at(
    root: &mut Node,
    path: &[usize],
    new: Node,
    edge: Edge,
    new_weight: f32,
) -> Result<(), LayoutError> {
    if edge == Edge::Into {
        if let Some((last, parent_path)) = path.split_last() {
            if let Some(Node::Stack { items, active }) = root.at_mut(parent_path) {
                items.insert(*last + 1, new);
                *active = *last + 1;
                return Ok(());
            }
        }
    }
    let slot = root.at_mut(path).ok_or(LayoutError::BadPath)?;
    let old = take(slot);
    *slot = wrap(old, new, edge, new_weight);
    Ok(())
}

fn check_leaf(l: &Leaf) -> Result<(), LayoutError> {
    if !valid_id(l.kind.as_str()) {
        return Err(LayoutError::BadId(l.kind.0.clone()));
    }
    if l.id.0 == u64::MAX {
        return Err(LayoutError::BadNumber);
    }
    if !l.state.is_null()
        && serde_json::to_string(&l.state).map_or(true, |s| s.len() > MAX_STATE_BYTES)
    {
        return Err(LayoutError::TooLarge("a pane state"));
    }
    Ok(())
}

// ---- the window -----------------------------------------------------------------------------

impl Window {
    /// A window of one page with one pane (`TabId(1)`, `PaneId` of the leaf), docks empty and
    /// hidden.
    pub fn new(leaf: Leaf) -> Window {
        let mut w = Window {
            pages: vec![Page::new(TabId(1), leaf)],
            active: 0,
            left: Dock::default(),
            right: Dock::default(),
            next_pane: 0,
            next_tab: 0,
        };
        w.raise_counters();
        w
    }

    /// A new leaf with a fresh id (state `null`).
    pub fn new_leaf(&mut self, kind: PaneKind) -> Leaf {
        self.raise_counters();
        let id = PaneId(self.next_pane);
        self.next_pane += 1;
        Leaf::new(id, kind)
    }

    /// The panes of all pages, in reading order.
    pub fn panes(&self) -> impl Iterator<Item = &Leaf> {
        self.pages.iter().flat_map(|p| p.root.leaves())
    }

    /// The pane with this id.
    pub fn pane(&self, id: PaneId) -> Option<&Leaf> {
        self.pages.iter().find_map(|p| p.root.find(id))
    }

    /// The index of the page that holds the pane.
    pub fn page_index_of(&self, pane: PaneId) -> Option<usize> {
        self.pages.iter().position(|p| p.contains(pane))
    }

    fn page_index(&self, tab: TabId) -> Result<usize, LayoutError> {
        self.pages
            .iter()
            .position(|p| p.id == tab)
            .ok_or(LayoutError::NoSuchPage(tab))
    }

    fn locate(&self, pane: PaneId) -> Result<(usize, Vec<usize>), LayoutError> {
        for (i, p) in self.pages.iter().enumerate() {
            if let Some(path) = p.root.path_to(pane) {
                return Ok((i, path));
            }
        }
        Err(LayoutError::NoSuchPane(pane))
    }

    fn node_count(&self) -> usize {
        self.pages.iter().map(|p| p.root.count()).sum()
    }

    /// Room for `extra` nodes below a node at depth `path_len + 1`.
    fn room(&self, path_len: usize, extra: usize) -> Result<(), LayoutError> {
        if path_len + 2 > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        if self.node_count() + extra > MAX_NODES {
            return Err(LayoutError::TooMany("nodes"));
        }
        Ok(())
    }

    fn bump(&mut self, id: PaneId) {
        self.next_pane = self.next_pane.max(id.0 + 1);
    }

    // ---- panes ----

    /// Puts `new` next to `pane` (after it, or before) in a split along `axis` and focuses it. In
    /// a split of the same axis it takes half of the share of `pane`. Leaves the zoom.
    pub fn split(
        &mut self,
        pane: PaneId,
        axis: Axis,
        new: Leaf,
        after: bool,
    ) -> Result<(), LayoutError> {
        if self.panes().any(|l| l.id == new.id) {
            return Err(LayoutError::DuplicatePane(new.id));
        }
        let (pi, path) = self.locate(pane)?;
        self.room(path.len(), 2)?;
        let id = new.id;
        self.pages[pi].split(pane, axis, new, after)?;
        self.bump(id);
        Ok(())
    }

    /// Closes a pane and gives its room to its neighbour. The focus moves to a neighbour when
    /// the pane had it. The last pane of a page closes the page; the last pane of the last page
    /// is refused (`LastPane`). Returns the closed leaf (its state is the caller's to keep or drop).
    pub fn close(&mut self, pane: PaneId) -> Result<Option<Leaf>, LayoutError> {
        let (pi, path) = self.locate(pane)?;
        if path.is_empty() {
            if self.pages.len() < 2 {
                return Err(LayoutError::LastPane);
            }
            let page = self.pages.remove(pi);
            self.active = if self.active > pi || self.active >= self.pages.len() {
                self.active.saturating_sub(1).min(self.pages.len() - 1)
            } else {
                self.active
            };
            return Ok(match page.root {
                Node::Leaf(l) => Some(l),
                _ => None,
            });
        }
        Ok(Some(self.pages[pi].close(pane)?.0))
    }

    /// Moves `pane` to an edge of `target` (the target is split) or, with `Edge::Into`, into the
    /// stack of `target`. Both must be on one page and differ. The moved pane gets the focus
    /// and is shown; the zoom ends.
    pub fn move_pane(
        &mut self,
        pane: PaneId,
        target: PaneId,
        edge: Edge,
    ) -> Result<(), LayoutError> {
        if pane == target {
            return Err(LayoutError::SamePane);
        }
        let (pi, ppath) = self.locate(pane)?;
        let (ti, tpath) = self.locate(target)?;
        if pi != ti {
            return Err(LayoutError::DifferentPages);
        }
        self.room(tpath.len().max(ppath.len()), 0)?;
        self.pages[pi].move_pane(pane, target, edge)
    }

    /// Exchanges the places of two panes of one page. The panes keep everything, so the focus
    /// stays with its pane. The zoom ends.
    pub fn swap(&mut self, a: PaneId, b: PaneId) -> Result<(), LayoutError> {
        if a == b {
            return Err(LayoutError::SamePane);
        }
        let (pa, _) = self.locate(a)?;
        let (pb, _) = self.locate(b)?;
        if pa != pb {
            return Err(LayoutError::DifferentPages);
        }
        self.pages[pa].swap(a, b)
    }

    /// Moves a divider: the part `index` of the split at `path` (child indexes from the root of
    /// the active page) grows by `delta` (a fraction of the whole split) and the part after it
    /// shrinks, as far as both keep their minimum share. A drag past the limit stops there.
    pub fn resize(&mut self, path: &[usize], index: usize, delta: f32) -> Result<(), LayoutError> {
        let page = self
            .pages
            .get_mut(self.active)
            .ok_or(LayoutError::BadPath)?;
        page.resize(path, index, delta)
    }

    /// Gives every part of every split of a page the same share.
    pub fn equalize(&mut self, tab: TabId) -> Result<(), LayoutError> {
        let i = self.page_index(tab)?;
        self.pages[i].equalize();
        Ok(())
    }

    /// Focuses a pane: its page does not change (use `activate_pane` for that), a stack shows it
    /// and a zoom on another pane ends.
    pub fn set_focus(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        let (pi, _) = self.locate(pane)?;
        self.pages[pi].set_focus(pane)
    }

    /// Focuses a pane and makes its page the active one.
    pub fn activate_pane(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        self.set_focus(pane)?;
        if let Some(i) = self.page_index_of(pane) {
            self.active = i;
        }
        Ok(())
    }

    /// Shows `pane` alone and page-sized, or ends the zoom if it is on. A lone pane cannot be
    /// zoomed. Returns whether a pane is zoomed afterwards.
    pub fn toggle_zoom(&mut self, pane: PaneId) -> Result<bool, LayoutError> {
        let (pi, _) = self.locate(pane)?;
        self.pages[pi].toggle_zoom(pane)
    }

    /// The neighbour of `from` in `dir`, by the rectangles of `geometry` (see `focus_dir` of
    /// `Geometry`). Use the geometry of the page that holds `from`.
    pub fn focus_dir(&self, from: PaneId, dir: Dir, geometry: &Geometry) -> Option<PaneId> {
        geometry.neighbour(from, dir)
    }

    // ---- pages ----

    /// Adds a page of one pane at the end and returns its id. The page does not become active.
    pub fn add_page(&mut self, leaf: Leaf, title: Option<String>) -> Result<TabId, LayoutError> {
        check_leaf(&leaf)?;
        if self.panes().any(|l| l.id == leaf.id) {
            return Err(LayoutError::DuplicatePane(leaf.id));
        }
        if self.pages.len() >= MAX_PAGES {
            return Err(LayoutError::TooMany("pages"));
        }
        if self.node_count() + 1 > MAX_NODES {
            return Err(LayoutError::TooMany("nodes"));
        }
        if title
            .as_ref()
            .is_some_and(|t| t.len() > MAX_TITLE_BYTES || t.chars().any(char::is_control))
        {
            return Err(LayoutError::Invalid("page title".to_owned()));
        }
        self.raise_counters();
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        self.bump(leaf.id);
        let mut page = Page::new(id, leaf);
        page.title = title;
        self.pages.push(page);
        Ok(id)
    }

    /// Closes a page with all its panes and returns them. The last page is refused.
    pub fn close_page(&mut self, tab: TabId) -> Result<Vec<Leaf>, LayoutError> {
        let i = self.page_index(tab)?;
        if self.pages.len() < 2 {
            return Err(LayoutError::LastPane);
        }
        let page = self.pages.remove(i);
        if self.active > i || self.active >= self.pages.len() {
            self.active = self.active.saturating_sub(1).min(self.pages.len() - 1);
        }
        let mut out = Vec::new();
        collect_owned(page.root, &mut out);
        Ok(out)
    }

    /// Moves a page to position `to` (counted after it is taken out); the active page stays the
    /// same page.
    pub fn move_page(&mut self, tab: TabId, to: usize) -> Result<(), LayoutError> {
        let i = self.page_index(tab)?;
        let active = self.pages[self.active].id;
        let page = self.pages.remove(i);
        self.pages.insert(to.min(self.pages.len()), page);
        self.active = self.pages.iter().position(|p| p.id == active).unwrap_or(0);
        Ok(())
    }

    /// Makes the page at `index` the active one.
    pub fn set_active(&mut self, index: usize) -> Result<(), LayoutError> {
        if index >= self.pages.len() {
            return Err(LayoutError::BadPath);
        }
        self.active = index;
        Ok(())
    }

    // ---- docks ----

    fn dock_mut(&mut self, id: DockId) -> Result<&mut Dock, LayoutError> {
        match id {
            DockId::LEFT => Ok(&mut self.left),
            DockId::RIGHT => Ok(&mut self.right),
            other => Err(LayoutError::NoSuchDock(other)),
        }
    }

    /// The dock with this id.
    pub fn dock(&self, id: DockId) -> Option<&Dock> {
        match id {
            DockId::LEFT => Some(&self.left),
            DockId::RIGHT => Some(&self.right),
            _ => None,
        }
    }

    /// Puts a view into a dock at position `at` (counted after it left its old place, clamped)
    /// and shows it there. A view is in one dock only; moving within or between docks is the same.
    pub fn dock_view(&mut self, view: ViewId, dock: DockId, at: usize) -> Result<(), LayoutError> {
        if !valid_id(view.as_str()) {
            return Err(LayoutError::BadId(view.0));
        }
        self.dock(dock).ok_or(LayoutError::NoSuchDock(dock))?;
        let d = if dock == DockId::LEFT {
            &self.left
        } else {
            &self.right
        };
        if !d.views.contains(&view) && d.views.len() >= MAX_DOCK_VIEWS {
            return Err(LayoutError::TooMany("dock views"));
        }
        self.undock_view(&view);
        let d = self.dock_mut(dock)?;
        let at = at.min(d.views.len());
        d.views.insert(at, view);
        d.active = at;
        Ok(())
    }

    /// Removes a view from both docks (a no-op if it is in none). Returns whether it was docked.
    pub fn undock_view(&mut self, view: &ViewId) -> bool {
        let mut was = false;
        for d in [&mut self.left, &mut self.right] {
            if let Some(i) = d.views.iter().position(|v| v == view) {
                d.views.remove(i);
                if i < d.active {
                    d.active -= 1;
                }
                d.active = d.active.min(d.views.len().saturating_sub(1));
                was = true;
            }
        }
        was
    }

    /// Shows the view `index` of a dock.
    pub fn dock_activate(&mut self, dock: DockId, index: usize) -> Result<(), LayoutError> {
        let d = self.dock_mut(dock)?;
        if index >= d.views.len() {
            return Err(LayoutError::BadPath);
        }
        d.active = index;
        Ok(())
    }

    pub fn set_dock_visible(&mut self, dock: DockId, visible: bool) -> Result<(), LayoutError> {
        self.dock_mut(dock)?.visible = visible;
        Ok(())
    }

    /// Sets the width of a dock, kept between `MIN_DOCK_WIDTH` and `MAX_DOCK_WIDTH`.
    pub fn set_dock_width(&mut self, dock: DockId, width: f32) -> Result<(), LayoutError> {
        if !width.is_finite() {
            return Err(LayoutError::BadNumber);
        }
        self.dock_mut(dock)?.width = width.clamp(MIN_DOCK_WIDTH, MAX_DOCK_WIDTH);
        Ok(())
    }

    /// Turns a docked view into a pane of `kind` on a page: at `edge` of the whole page (new
    /// pane takes 30 %), or with `Into` in the stack of the focused pane. The view leaves its dock.
    /// Returns the new pane's id; it gets the focus.
    pub fn view_to_pane(
        &mut self,
        view: &ViewId,
        kind: PaneKind,
        page: TabId,
        edge: Edge,
    ) -> Result<PaneId, LayoutError> {
        let held = self.left.views.contains(view) || self.right.views.contains(view);
        if !held {
            return Err(LayoutError::NoSuchView(view.clone()));
        }
        let pi = self.page_index(page)?;
        if !valid_id(kind.as_str()) {
            return Err(LayoutError::BadId(kind.0));
        }
        if self.pages[pi].root.depth() + 1 > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        if self.node_count() + 2 > MAX_NODES {
            return Err(LayoutError::TooMany("nodes"));
        }
        let leaf = self.new_leaf(kind);
        let id = leaf.id;
        self.undock_view(view);
        let p = &mut self.pages[pi];
        let target_path = if edge == Edge::Into {
            p.root.path_to(p.focus).unwrap_or_default()
        } else {
            Vec::new()
        };
        insert_at(&mut p.root, &target_path, Node::Leaf(leaf), edge, 0.3)?;
        normalize(&mut p.root);
        p.focus = id;
        p.zoom = None;
        if let Some(path) = p.root.path_to(id) {
            reveal(&mut p.root, &path);
        }
        Ok(id)
    }
}

fn collect_owned(n: Node, out: &mut Vec<Leaf>) {
    match n {
        Node::Leaf(l) => out.push(l),
        Node::Split { parts, .. } => parts.into_iter().for_each(|p| collect_owned(p.node, out)),
        Node::Stack { items, .. } => items.into_iter().for_each(|i| collect_owned(i, out)),
    }
}

impl Page {
    /// Moves a divider of this page (see `Window::resize`).
    pub fn resize(&mut self, path: &[usize], index: usize, delta: f32) -> Result<(), LayoutError> {
        if !delta.is_finite() {
            return Err(LayoutError::BadNumber);
        }
        let Some(Node::Split { parts, .. }) = self.root.at_mut(path) else {
            return Err(LayoutError::BadPath);
        };
        if index + 1 >= parts.len() {
            return Err(LayoutError::BadPath);
        }
        set_shares(parts);
        let m = min_share(parts.len());
        let total = parts[index].weight + parts[index + 1].weight;
        let a = (parts[index].weight + delta).clamp(m, (total - m).max(m));
        parts[index].weight = a;
        parts[index + 1].weight = total - a;
        Ok(())
    }

    /// Gives every part of every split the same share and ends nothing else.
    pub fn equalize(&mut self) {
        equalize_node(&mut self.root);
    }
}

impl Page {
    fn locate(&self, pane: PaneId) -> Result<Vec<usize>, LayoutError> {
        self.root.path_to(pane).ok_or(LayoutError::NoSuchPane(pane))
    }

    /// Like `Window::split`, within this page (the limits are those of one page).
    pub fn split(
        &mut self,
        pane: PaneId,
        axis: Axis,
        new: Leaf,
        after: bool,
    ) -> Result<(), LayoutError> {
        check_leaf(&new)?;
        if self.contains(new.id) {
            return Err(LayoutError::DuplicatePane(new.id));
        }
        let path = self.locate(pane)?;
        if path.len() + 2 > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        if self.root.count() + 2 > MAX_NODES {
            return Err(LayoutError::TooMany("nodes"));
        }
        let id = new.id;
        let edge = match (axis, after) {
            (Axis::Vertical, true) => Edge::Right,
            (Axis::Vertical, false) => Edge::Left,
            (Axis::Horizontal, true) => Edge::Bottom,
            (Axis::Horizontal, false) => Edge::Top,
        };
        insert_at(&mut self.root, &path, Node::Leaf(new), edge, 0.5)?;
        normalize(&mut self.root);
        self.focus = id;
        self.zoom = None;
        if let Some(p) = self.root.path_to(id) {
            reveal(&mut self.root, &p);
        }
        Ok(())
    }

    /// The pane that takes over the room of `pane` when it closes: the first shown pane of its
    /// neighbour (the part before it, else the one after it). `None` for a lone pane.
    pub fn neighbour_of(&self, pane: PaneId) -> Option<PaneId> {
        let path = self.root.path_to(pane)?;
        let (idx, parent_path) = path.split_last()?;
        let parent = self.root.at(parent_path)?;
        let n = if *idx > 0 { idx - 1 } else { 1 };
        parent.child(n).and_then(Node::first_visible)
    }

    /// Like `Window::close`, within this page: returns the closed leaf and the neighbour that
    /// took over its room. The last pane of the page is refused (`LastPane`: the caller closes
    /// the page).
    pub fn close(&mut self, pane: PaneId) -> Result<(Leaf, PaneId), LayoutError> {
        let path = self.locate(pane)?;
        if path.is_empty() {
            return Err(LayoutError::LastPane);
        }
        let sibling = self.neighbour_of(pane);
        let removed = remove_at(&mut self.root, &path)?;
        normalize(&mut self.root);
        let sibling = sibling.or_else(|| self.root.first_visible());
        if self.focus == pane {
            self.focus = sibling.unwrap_or(pane);
        }
        if self.zoom == Some(pane) || self.root.leaves().len() < 2 {
            self.zoom = None;
        }
        match (removed, sibling) {
            (Node::Leaf(l), Some(s)) => Ok((l, s)),
            _ => Err(LayoutError::BadPath),
        }
    }

    /// Like `Window::move_pane`, within this page.
    pub fn move_pane(
        &mut self,
        pane: PaneId,
        target: PaneId,
        edge: Edge,
    ) -> Result<(), LayoutError> {
        if pane == target {
            return Err(LayoutError::SamePane);
        }
        let ppath = self.locate(pane)?;
        let tpath = self.locate(target)?;
        if tpath.len().max(ppath.len()) + 2 > MAX_DEPTH {
            return Err(LayoutError::TooDeep);
        }
        let saved = self.root.clone();
        let result = (|| {
            let moved = remove_at(&mut self.root, &ppath)?;
            normalize(&mut self.root);
            let tpath = self.locate(target)?;
            insert_at(&mut self.root, &tpath, moved, edge, 0.5)?;
            normalize(&mut self.root);
            Ok(())
        })();
        if result.is_err() {
            self.root = saved;
            return result;
        }
        self.focus = pane;
        self.zoom = None;
        if let Some(p) = self.root.path_to(pane) {
            reveal(&mut self.root, &p);
        }
        Ok(())
    }

    /// Like `Window::swap`, within this page.
    pub fn swap(&mut self, a: PaneId, b: PaneId) -> Result<(), LayoutError> {
        if a == b {
            return Err(LayoutError::SamePane);
        }
        let path_a = self.locate(a)?;
        let path_b = self.locate(b)?;
        let (Some(Node::Leaf(la)), Some(Node::Leaf(lb))) =
            (self.root.at(&path_a), self.root.at(&path_b))
        else {
            return Err(LayoutError::BadPath);
        };
        let (la, lb) = (la.clone(), lb.clone());
        if let Some(Node::Leaf(x)) = self.root.at_mut(&path_a) {
            *x = lb;
        }
        if let Some(Node::Leaf(x)) = self.root.at_mut(&path_b) {
            *x = la;
        }
        self.zoom = None;
        let focus = self.focus;
        if let Some(p) = self.root.path_to(focus) {
            reveal(&mut self.root, &p);
        }
        Ok(())
    }

    /// Like `Window::set_focus`, within this page.
    pub fn set_focus(&mut self, pane: PaneId) -> Result<(), LayoutError> {
        let path = self.locate(pane)?;
        self.focus = pane;
        if self.zoom.is_some_and(|z| z != pane) {
            self.zoom = None;
        }
        reveal(&mut self.root, &path);
        Ok(())
    }

    /// Like `Window::toggle_zoom`, within this page.
    pub fn toggle_zoom(&mut self, pane: PaneId) -> Result<bool, LayoutError> {
        let path = self.locate(pane)?;
        if self.zoom.is_some() {
            self.zoom = None;
            return Ok(false);
        }
        if self.root.leaves().len() < 2 {
            return Ok(false);
        }
        self.zoom = Some(pane);
        self.focus = pane;
        reveal(&mut self.root, &path);
        Ok(true)
    }

    /// Gives the parts of the split at `path` the same share (not the splits inside them).
    pub fn equalize_at(&mut self, path: &[usize]) -> Result<(), LayoutError> {
        let Some(Node::Split { parts, .. }) = self.root.at_mut(path) else {
            return Err(LayoutError::BadPath);
        };
        let w = 1.0 / parts.len() as f32;
        parts.iter_mut().for_each(|p| p.weight = w);
        Ok(())
    }
}
