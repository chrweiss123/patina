// SPDX-License-Identifier: GPL-3.0-or-later
//! The data types of the layout tree and the small queries on them.

use std::fmt;

use patina_ids::{DockId, PaneId, PaneKind, TabId, ViewId};
use serde::{Deserialize, Serialize};

/// Deepest tree of one page, counted in nodes from the root to a leaf (a lone leaf is 1).
/// The JSON reader of `serde_json` stops at 128 levels and every tree level takes three of
/// them, so 32 is what a saved file can always carry.
pub const MAX_DEPTH: usize = 32;
/// Most nodes (leaves, splits, stacks) in one window.
pub const MAX_NODES: usize = 4096;
/// Most tab pages in one window.
pub const MAX_PAGES: usize = 256;
/// Most views in one dock.
pub const MAX_DOCK_VIEWS: usize = 256;
/// Largest `state` of one leaf, as compact JSON.
pub const MAX_STATE_BYTES: usize = 64 * 1024;
/// Largest sum of all `state` values of a window.
pub const MAX_TOTAL_STATE_BYTES: usize = 4 * 1024 * 1024;
/// Largest saved file that is read.
pub const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
/// Longest page title in bytes.
pub const MAX_TITLE_BYTES: usize = 200;
/// Largest weight of a part (keeps every sum of weights finite).
pub const MAX_WEIGHT: f32 = 1.0e6;
/// The smallest share of a split a part keeps (a split of many parts keeps `0.5 / parts`), so
/// that no pane vanishes.
pub const MIN_SHARE: f32 = 0.05;
/// Narrowest and widest dock, in pixels.
pub const MIN_DOCK_WIDTH: f32 = 120.0;
pub const MAX_DOCK_WIDTH: f32 = 1600.0;

/// The direction in which the parts of a split lie. As in 2.x (and iced) the name is the
/// direction of the divider line: `Vertical` puts the parts side by side (left to right),
/// `Horizontal` on top of each other (top to bottom).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// A direction on the screen, for moving the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// Where a pane or view is dropped on a target: at one of its edges, or into it (a stack).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
    Into,
}

/// A pane: its id, its kind and the state its kind keeps (opaque to the layout).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leaf {
    pub id: PaneId,
    pub kind: PaneKind,
    /// Owned by the kind; limited to `MAX_STATE_BYTES` as compact JSON.
    #[serde(default)]
    pub state: serde_json::Value,
}

impl Leaf {
    /// A leaf without state.
    pub fn new(id: PaneId, kind: PaneKind) -> Self {
        Self {
            id,
            kind,
            state: serde_json::Value::Null,
        }
    }
}

/// One part of a split: a relative weight and what fills it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub weight: f32,
    pub node: Node,
}

/// A node of the tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Leaf(Leaf),
    /// Two or more parts along `axis`; the weights are relative and kept normalized (sum 1).
    Split {
        axis: Axis,
        parts: Vec<Part>,
    },
    /// Several items in the same area, one shown ("a plugin pane as a tab").
    Stack {
        items: Vec<Node>,
        active: usize,
    },
}

impl Node {
    /// A split of two with `ratio` for `a` (the 2.x binary split; the ratio is kept inside
    /// the share limits). A child split of the same axis is merged into the new one.
    pub fn binary(axis: Axis, ratio: f32, a: Node, b: Node) -> Node {
        let r = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let mut n = Node::Split {
            axis,
            parts: vec![
                Part { weight: r, node: a },
                Part {
                    weight: 1.0 - r,
                    node: b,
                },
            ],
        };
        crate::ops::normalize(&mut n);
        n
    }

    /// Splits with the given weights (`parts` must have at least two entries to stay a split).
    pub fn split(axis: Axis, parts: Vec<(f32, Node)>) -> Node {
        let mut n = Node::Split {
            axis,
            parts: parts
                .into_iter()
                .map(|(weight, node)| Part { weight, node })
                .collect(),
        };
        crate::ops::normalize(&mut n);
        n
    }

    /// The leaves in reading order: all items of a stack, also the hidden ones.
    pub fn leaves(&self) -> Vec<&Leaf> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a Leaf>) {
        match self {
            Node::Leaf(l) => out.push(l),
            Node::Split { parts, .. } => parts.iter().for_each(|p| p.node.collect(out)),
            Node::Stack { items, .. } => items.iter().for_each(|n| n.collect(out)),
        }
    }

    /// The pane with this id.
    pub fn find(&self, id: PaneId) -> Option<&Leaf> {
        match self {
            Node::Leaf(l) => (l.id == id).then_some(l),
            Node::Split { parts, .. } => parts.iter().find_map(|p| p.node.find(id)),
            Node::Stack { items, .. } => items.iter().find_map(|n| n.find(id)),
        }
    }

    /// Number of nodes in this subtree.
    pub fn count(&self) -> usize {
        1 + match self {
            Node::Leaf(_) => 0,
            Node::Split { parts, .. } => parts.iter().map(|p| p.node.count()).sum(),
            Node::Stack { items, .. } => items.iter().map(Node::count).sum(),
        }
    }

    /// Depth in nodes (a leaf is 1).
    pub fn depth(&self) -> usize {
        1 + match self {
            Node::Leaf(_) => 0,
            Node::Split { parts, .. } => parts.iter().map(|p| p.node.depth()).max().unwrap_or(0),
            Node::Stack { items, .. } => items.iter().map(Node::depth).max().unwrap_or(0),
        }
    }

    /// The child at `index` of a split or stack.
    pub fn child(&self, index: usize) -> Option<&Node> {
        match self {
            Node::Leaf(_) => None,
            Node::Split { parts, .. } => parts.get(index).map(|p| &p.node),
            Node::Stack { items, .. } => items.get(index),
        }
    }

    pub(crate) fn child_mut(&mut self, index: usize) -> Option<&mut Node> {
        match self {
            Node::Leaf(_) => None,
            Node::Split { parts, .. } => parts.get_mut(index).map(|p| &mut p.node),
            Node::Stack { items, .. } => items.get_mut(index),
        }
    }

    /// The node at `path` (child indexes from this node).
    pub fn at(&self, path: &[usize]) -> Option<&Node> {
        path.iter().try_fold(self, |n, i| n.child(*i))
    }

    pub(crate) fn at_mut(&mut self, path: &[usize]) -> Option<&mut Node> {
        path.iter().try_fold(self, |n, i| n.child_mut(*i))
    }

    /// The path of child indexes to a pane.
    pub fn path_to(&self, id: PaneId) -> Option<Vec<usize>> {
        fn walk(n: &Node, id: PaneId, path: &mut Vec<usize>) -> bool {
            match n {
                Node::Leaf(l) => l.id == id,
                Node::Split { parts, .. } => parts.iter().enumerate().any(|(i, p)| {
                    path.push(i);
                    walk(&p.node, id, path) || {
                        path.pop();
                        false
                    }
                }),
                Node::Stack { items, .. } => items.iter().enumerate().any(|(i, n)| {
                    path.push(i);
                    walk(n, id, path) || {
                        path.pop();
                        false
                    }
                }),
            }
        }
        let mut path = Vec::new();
        walk(self, id, &mut path).then_some(path)
    }

    /// The first pane that is shown (the active item of every stack on the way).
    pub fn first_visible(&self) -> Option<PaneId> {
        match self {
            Node::Leaf(l) => Some(l.id),
            Node::Split { parts, .. } => parts.first().and_then(|p| p.node.first_visible()),
            Node::Stack { items, active } => items.get(*active).and_then(Node::first_visible),
        }
    }
}

/// A tab page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub id: TabId,
    #[serde(default)]
    pub title: Option<String>,
    pub root: Node,
    /// The focused pane (one of the page's panes).
    pub focus: PaneId,
    /// Shown alone and as large as the page ("maximised"); the tree stays as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<PaneId>,
}

impl Page {
    /// A page of one pane.
    pub fn new(id: TabId, leaf: Leaf) -> Self {
        Self {
            id,
            title: None,
            focus: leaf.id,
            root: Node::Leaf(leaf),
            zoom: None,
        }
    }

    /// The panes of the page in reading order.
    pub fn panes(&self) -> Vec<&Leaf> {
        self.root.leaves()
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.root.find(id).is_some()
    }
}

/// A dock beside the pages: stacked views, one shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dock {
    pub visible: bool,
    pub width: f32,
    pub views: Vec<ViewId>,
    pub active: usize,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            visible: false,
            width: 280.0,
            views: Vec::new(),
            active: 0,
        }
    }
}

/// A window: tab pages and two docks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub pages: Vec<Page>,
    pub active: usize,
    pub left: Dock,
    pub right: Dock,
    /// The next pane id to give out; larger than every id in the window. Saved, so that an id
    /// is not reused after a restart.
    #[serde(default)]
    pub next_pane: u64,
    /// The same for tab pages.
    #[serde(default)]
    pub next_tab: u64,
}

/// What an operation can refuse. A failed operation leaves the window unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    NoSuchPane(PaneId),
    NoSuchPage(TabId),
    NoSuchView(ViewId),
    NoSuchDock(DockId),
    DuplicatePane(PaneId),
    DuplicatePage(TabId),
    DuplicateView(ViewId),
    /// A pane cannot be moved or swapped onto itself.
    SamePane,
    /// Both panes must be on the same page.
    DifferentPages,
    /// The last pane of the last page cannot be closed (close the window instead).
    LastPane,
    /// A path or index names no split, or no divider of it.
    BadPath,
    /// A number is not finite or out of range.
    BadNumber,
    /// The tree would get deeper than `MAX_DEPTH`.
    TooDeep,
    /// A limit (named) would be exceeded.
    TooMany(&'static str),
    /// A text that is no valid id.
    BadId(String),
    /// The saved text is too large (named part).
    TooLarge(&'static str),
    /// The saved text is no valid JSON of a layout.
    Json(String),
    /// The saved text has another format number.
    Format(u64),
    /// A rule of `validate` is broken (what).
    Invalid(String),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchPane(id) => write!(f, "no pane {id}"),
            Self::NoSuchPage(id) => write!(f, "no page {id}"),
            Self::NoSuchView(id) => write!(f, "no docked view {id}"),
            Self::NoSuchDock(id) => write!(f, "no dock {id}"),
            Self::DuplicatePane(id) => write!(f, "pane {id} exists twice"),
            Self::DuplicatePage(id) => write!(f, "page {id} exists twice"),
            Self::DuplicateView(id) => write!(f, "view {id} is docked twice"),
            Self::SamePane => f.write_str("the panes are the same"),
            Self::DifferentPages => f.write_str("the panes are on different pages"),
            Self::LastPane => f.write_str("the last pane cannot be closed"),
            Self::BadPath => f.write_str("no such split or divider"),
            Self::BadNumber => f.write_str("a number is not finite or out of range"),
            Self::TooDeep => write!(f, "the tree would be deeper than {MAX_DEPTH}"),
            Self::TooMany(what) => write!(f, "too many {what}"),
            Self::BadId(s) => write!(f, "not a valid id: {s:?}"),
            Self::TooLarge(what) => write!(f, "{what} is too large"),
            Self::Json(e) => write!(f, "not a layout: {e}"),
            Self::Format(n) => write!(f, "unknown layout format {n}"),
            Self::Invalid(what) => write!(f, "invalid layout: {what}"),
        }
    }
}

impl std::error::Error for LayoutError {}
