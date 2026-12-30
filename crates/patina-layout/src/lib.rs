// SPDX-License-Identifier: GPL-3.0-or-later
//! The layout tree: windows, tab pages, splits, docks.
//!
//! A [`Window`] holds tab [`Page`]s; a page holds a tree of [`Node`]s (leaves are panes, splits
//! lay out several parts, stacks show one item of several); two [`Dock`]s hold stacked views.
//! Everything is plain data: operations return a [`LayoutError`] and leave the window unchanged
//! when they fail, a hostile saved file is refused by [`Window::validate`] and never crashes.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//! Short description for users and plugin authors: `docs/layout-tree.md`.
#![forbid(unsafe_code)]

mod check;
mod geometry;
mod model;
mod ops;

pub use geometry::{Divider, Geometry, Rect, Size, StackArea, DIVIDER};
pub use model::{
    Axis, Dir, Dock, Edge, LayoutError, Leaf, Node, Page, Part, Window, MAX_DEPTH, MAX_DOCK_VIEWS,
    MAX_DOCK_WIDTH, MAX_JSON_BYTES, MAX_NODES, MAX_PAGES, MAX_STATE_BYTES, MAX_TITLE_BYTES,
    MAX_TOTAL_STATE_BYTES, MAX_WEIGHT, MIN_DOCK_WIDTH, MIN_SHARE,
};
pub use patina_ids::{DockId, PaneId, PaneKind, TabId, ViewId};

/// The format number written to and required from saved layouts.
pub const FORMAT: u32 = 1;
