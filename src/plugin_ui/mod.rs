// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(
    dead_code,
    unused_imports,
    reason = "wired in by the plugin app layer"
)]
//! The UI tree of plugin API 7 on the GUI thread: what a plugin returns from `view` and `pane`
//! (`TreeChange` of the WIT file), what the user does in it, and how it is drawn.
//!
//! The model has three parts that do not know each other's insides:
//!
//! * [`UiState`] (`state.rs`) owns one plugin tree. The flat list of nodes of the WIT file
//!   becomes an arena with stable slots: children and list items name slots, so a `replace`
//!   patch or a `list-update` frees and fills only the slots of the parts it changes. Every
//!   change is checked structurally before the first slot is touched (indexes in range, every
//!   node used exactly once, no cycles, depth, node and item limits, unique ids and keys), so
//!   a bad tree or patch is an `Err` and the old tree stays. A list of patches is applied to a
//!   copy that replaces the tree only when all of them worked. All plugin text is cleaned of
//!   control, invisible and bidi characters when it enters the arena.
//! * What the user did lives beside the tree, by node id (and by list and key inside list
//!   items): typed text not yet sent, open sections and list items, the last value picked in a
//!   select, segment or multi. It survives new trees and patches as long as the node exists;
//!   when the plugin sends a node with another value than before, the plugin's value wins and
//!   the user's choice is dropped.
//! * [`view`] (`view.rs`) draws the arena as iced widgets and answers with [`UiMsg`]. Colours
//!   are the colour names of the WIT file mapped to design tokens, sizes go through the
//!   interface scale, texts through `present_view`. At most [`MAX_DRAWN_ITEMS`] items per list
//!   and [`MAX_DRAWN_NODES`] nodes per view are built; the rest of a list is one "N more" row.
//!
//! The way of an interaction: the view emits a [`UiMsg`]; the app hands it to
//! [`UiState::update`], which records what the user did and returns the WIT `ui-event` for the
//! plugin (or `None`: a purely local change such as opening a section without
//! `toggle-events`). [`UiMsg::to_event`] is the same mapping without recording. An input's
//! messages carry the node's `debounce-ms`: the app sends the newest `change` after that
//! pause. The `value` of the `change` of a `multi` is JSON: a list of the chosen option values,
//! or, for the tri-state, an object of option value to `"on"` or `"off"` (neutral options are
//! missing), like the layout events of API 5.

mod state;
mod view;

#[cfg(test)]
mod tests;

pub use state::{
    Applied, Item, Node, Pick, Slot, UiState, MAX_DRAWN_ITEMS, MAX_DRAWN_NODES,
};
pub use view::{view, UiMsg, ViewCtx};
