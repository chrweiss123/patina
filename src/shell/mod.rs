// SPDX-License-Identifier: GPL-3.0-or-later
//! The shell of Patina 3.0: how the layout tree of `patina-layout` is drawn and handled.
//!
//! Self-contained iced widgets that know nothing of `App`: they take a [`patina_layout::Node`]
//! (or the data of a dock, a pane frame) and closures that render the content, and they answer
//! with [`ShellMsg`] values. The model change itself is the caller's: it applies the message to
//! its `patina_layout::Window` (`Window::resize`, `move_pane`, `view_to_pane`, ...).
//!
//! - [`split`]: n-ary split with draggable dividers (nested splits through [`tree`]).
//! - [`stack`]: the tab strip ([`stack::TabStrip`]) of a `Node::Stack`.
//! - [`dock`]: a side dock with stacked view tabs and a width handle.
//! - [`pane_frame`]: header, body, footer and focus ring of a pane.
//! - [`drop_overlay`]: the five drop zones while a pane or view is dragged.
//!
//! Colours, spacing and radii come from `patina-tokens` only ([`style`]).
// The app draws the tree of a tab with `tree::node_view` (see `pages_app.rs`); docks, pane
// frames and the drop overlay are wired in by the modules that need them. Until then the tests
// and the offscreen shots use them.
#![allow(
    dead_code,
    reason = "docks, pane frames and drop zones are wired in by later stages"
)]

pub mod bar;
pub mod dock;
pub mod drag;
pub mod drop_overlay;
pub mod grip;
pub mod pane_frame;
pub mod split;
pub mod stack;
pub mod style;
pub mod tree;

#[cfg(test)]
mod shots;

use iced::Point;
use patina_ids::{DockId, PaneId, ViewId};
use patina_layout::Edge;

/// What is being dragged across the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    /// A pane (by its header or its tab).
    Pane(PaneId),
    /// A view of a dock (by its tab).
    View(ViewId),
    /// A bar item in customise mode (`owner:item`); the drop is customise mode's own.
    Item(String),
}

/// Everything the shell widgets tell the app. Positions are in window coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum ShellMsg {
    /// A divider moved: part `index` of the split at `path` grows by `delta`, a fraction of the
    /// whole split, as `Window::resize` takes it.
    Resize {
        path: Vec<usize>,
        index: usize,
        delta: f32,
    },
    /// Double click on a divider: give the parts of the split at `path` the same share.
    Equalize {
        path: Vec<usize>,
    },
    /// A tab of the stack at `path` was picked, closed or moved.
    StackSelect {
        path: Vec<usize>,
        index: usize,
    },
    StackClose {
        path: Vec<usize>,
        index: usize,
    },
    StackReorder {
        path: Vec<usize>,
        from: usize,
        to: usize,
    },
    /// A view tab of a dock was picked or moved.
    DockSelect {
        dock: DockId,
        index: usize,
    },
    DockReorder {
        dock: DockId,
        from: usize,
        to: usize,
    },
    /// The handle of a dock moved to this width (already kept between the limits).
    DockResize {
        dock: DockId,
        width: f32,
    },
    /// Dragged to nothing, or double click: hide the dock.
    DockCollapse {
        dock: DockId,
    },
    /// The handle is held (the width readout shows) or let go.
    DockDragging {
        dock: DockId,
        on: bool,
    },
    /// Something is dragged; the app shows the drop zones and tracks the pointer.
    DragMove {
        payload: Payload,
        pos: Point,
    },
    /// Let go at `pos`: [`drop_overlay::resolve`] makes the model change of it.
    DragEnd {
        payload: Payload,
        pos: Point,
    },
    DragCancel,
    /// A pane is dropped at `edge` of `target` (an edge, or into its stack).
    MovePane {
        pane: PaneId,
        target: PaneId,
        edge: Edge,
    },
    /// A dock view is dropped as a pane: `Window::view_to_pane` at the page edge (`target` is
    /// `None`), or then `Window::move_pane` of the new pane to `target`.
    ViewToPane {
        view: ViewId,
        target: Option<PaneId>,
        edge: Edge,
    },
    /// The "more" button in the header of a pane.
    HeaderMore {
        pane: PaneId,
    },
}
