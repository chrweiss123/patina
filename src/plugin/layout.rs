// SPDX-License-Identifier: GPL-3.0-or-later
//! Free layout for plugin sidebars and plugin views (plugin API 5).
//!
//! An API 5 panel answer may carry a tree of nodes (`"layout"`) instead of the element list of
//! API 3 and 4 (`"panel"`), or updates to the tree it sent before (`"update"`). The tree is
//! plain data: rows, columns, grids, texts in a few styles, badges, chips, tiles, buttons,
//! inputs and keyed lists; colours and icons by name only, no markup, no images. Patina draws
//! it (`plugin_layout_view.rs`) and keeps what is the user's (open sections and items, typed
//! text, scroll positions) by id and key.
//!
//! This module is plain Rust (no iced), compiled in the fuzz crate as well.

// The skeleton of the P30 contract; the parser and the view fill it.
#![allow(dead_code, reason = "the P30 skeleton: the parser and the view use it")]

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use super::{form, ui};

/// Nodes of one tree, list item nodes and text spans counted too.
pub const MAX_NODES: usize = 100_000;
/// List items of one tree, all lists together.
pub const MAX_ITEMS: usize = 100_000;
/// How deep nodes may nest.
pub const MAX_DEPTH: usize = 24;
/// Spans of one text.
pub const MAX_SPANS: usize = 64;
/// Options of a select or multi.
pub const MAX_OPTIONS: usize = 1_000;
/// Options of a segment.
pub const SEGMENT_OPTIONS: std::ops::RangeInclusive<usize> = 2..=12;
/// Operations of one update.
pub const MAX_UPDATES: usize = 1_000;
/// Columns of a grid.
pub const GRID_COLUMNS: std::ops::RangeInclusive<u16> = 1..=12;
/// A size in logical pixels.
pub const MAX_PIXELS: f32 = 4096.0;
/// Spacing and padding in logical pixels.
pub const MAX_SPACING: f32 = 64.0;
/// Lines a text may be cut to.
pub const MAX_LINES: u16 = 100;
/// The pause after typing before a `change`, in milliseconds.
pub const MAX_DEBOUNCE_MS: u32 = 5_000;
/// The height of a closed list item, in logical pixels.
pub const ITEM_HEIGHT: std::ops::RangeInclusive<u16> = 24..=400;
/// The width of a panel from the manifest (`min_width`, `preferred_width`).
pub const PANEL_WIDTH: std::ops::RangeInclusive<u16> = 240..=1600;

/// The icons a layout may name: the header icons plus a few for toolbars and rows.
pub const ICONS: &[&str] = &[];

/// A checked layout tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub root: Node,
}

/// One node: its id, its size and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: Option<String>,
    pub size: Size,
    pub kind: Kind,
}

/// How wide or high a node is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Length {
    /// The node type's default (see the contract).
    #[default]
    Auto,
    /// A share of the room left (1 to 12).
    Fill(u16),
    /// As large as the content.
    Content,
    /// Logical pixels.
    Fixed(f32),
}

/// The sizes of a node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: Length,
    pub height: Length,
    pub min_width: Option<f32>,
    pub max_width: Option<f32>,
    pub min_height: Option<f32>,
    pub max_height: Option<f32>,
}

/// Alignment along the cross axis (or of a text).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

/// The look of a container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Frame {
    #[default]
    None,
    Card,
    Inset,
}

/// Room inside a container, in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Padding {
    pub vertical: f32,
    pub horizontal: f32,
}

/// Children side by side or one below the other.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub children: Vec<Node>,
    pub spacing: f32,
    pub padding: Padding,
    pub align: Align,
    pub frame: Frame,
}

/// How a text that does not fit is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wrap {
    #[default]
    Word,
    /// One line, cut at the end.
    None,
    /// One line, cut with "…".
    Ellipsis,
}

/// The style of a span (or of a text, a `since`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub dim: bool,
    pub mono: bool,
    pub small: bool,
    pub large: bool,
    pub color: ui::Color,
}

/// A piece of a text in one style.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// A text of one or more spans.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub spans: Vec<Span>,
    pub wrap: Wrap,
    pub max_lines: Option<u16>,
    pub align: Align,
}

/// How large an icon is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    Small,
    #[default]
    Normal,
    Large,
}

/// An option of a select, multi or segment.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub value: String,
    pub label: String,
    /// A dot before the label.
    pub color: Option<ui::Color>,
}

/// The value of a multi.
#[derive(Clone, Debug, PartialEq)]
pub enum MultiValue {
    /// The chosen options.
    Set(Vec<String>),
    /// Tri-state: on (`true`), off (`false`); missing options are neutral.
    Tri(BTreeMap<String, bool>),
}

/// One item of a keyed list.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub node: Node,
    /// Shown below `node` while the item is open.
    pub expand: Option<Node>,
    /// Whether it is open at first (`None`: closed, or what the user chose).
    pub open: Option<bool>,
    /// A coloured stripe at the item's start.
    pub color: Option<ui::Color>,
}

/// A keyed, virtualised list.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub items: Vec<Item>,
    /// The height of a closed item.
    pub item_height: f32,
    pub spacing: f32,
    pub empty: Option<String>,
    pub toggle_events: bool,
    /// The index of each key in `items`.
    pub index: HashMap<String, usize>,
}

/// What a node is.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Row {
        stack: Stack,
        wrap: bool,
    },
    Column(Stack),
    Grid {
        children: Vec<Node>,
        columns: u16,
        min_column_width: Option<f32>,
        spacing: f32,
        frame: Frame,
    },
    Scroll(Box<Node>),
    Section {
        title: Option<String>,
        children: Vec<Node>,
        collapsible: bool,
        open: bool,
        toggle_events: bool,
    },
    Spacer,
    Separator,
    Text(Text),
    Badge {
        text: String,
        color: ui::Color,
    },
    Chip {
        label: String,
        color: ui::Color,
        active: bool,
        dashed: bool,
        removable: bool,
    },
    Tile {
        label: String,
        value: String,
        color: ui::Color,
        active: bool,
        dim: bool,
    },
    Icon {
        name: &'static str,
        color: ui::Color,
        size: IconSize,
    },
    Button {
        label: Option<String>,
        icon: Option<&'static str>,
        style: ui::ButtonStyle,
        look: ui::Look,
    },
    Since {
        at: i64,
        prefix: Option<String>,
        style: Style,
    },
    Input {
        value: String,
        placeholder: Option<String>,
        icon: Option<&'static str>,
        debounce_ms: u32,
    },
    Select {
        options: Vec<Choice>,
        value: Option<String>,
        placeholder: Option<String>,
    },
    Multi {
        options: Vec<Choice>,
        value: MultiValue,
    },
    Segment {
        options: Vec<Choice>,
        value: Option<String>,
    },
    List(List),
    /// A table of API 4, inside a layout.
    Table(Box<ui::Table>),
    /// A form, inside a layout.
    Form(Box<form::Form>),
}

/// One operation of an `update`.
#[derive(Clone, Debug, PartialEq)]
pub enum Patch {
    /// Replace the node with the same id (outside list items).
    Replace(Node),
    /// Change the items of a list: remove, then upsert, then reorder.
    List {
        id: String,
        upsert: Vec<Item>,
        remove: Vec<String>,
        order: Option<Vec<String>>,
    },
}

/// What an API 5 answer asks for the tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A new tree.
    Full(Box<Layout>),
    /// Updates to the tree shown now.
    Update(Vec<Patch>),
}

/// The list item an event comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRef {
    pub list: String,
    pub key: String,
}

/// What the user did in a layout (the `event` of a `panel` call).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutEvent {
    /// A button, a chip, a tile or badge with an id, or an item of a list without `expand`.
    Click { id: String, item: Option<ItemRef> },
    /// The ✕ of a chip.
    Remove { id: String, item: Option<ItemRef> },
    /// The value of an input, select, multi or segment.
    Change {
        id: String,
        item: Option<ItemRef>,
        value: Value,
    },
    /// A section or item was opened or closed (only with `toggle_events`).
    Toggle {
        id: String,
        item: Option<ItemRef>,
        open: bool,
    },
}

impl LayoutEvent {
    /// The event as the plugin reads it.
    pub fn to_json(&self) -> Value {
        Value::Null
    }

    /// Whether the user started it on purpose (a click or a remove).
    pub fn user_started(&self) -> bool {
        false
    }

    /// Whether this event replaces `older` while that one waits (a newer change of the same
    /// input, a newer toggle of the same section or item).
    pub fn replaces(&self, older: &LayoutEvent) -> bool {
        let _ = older;
        false
    }
}

/// Applies `patches` to `layout`, all or nothing: on an error the layout stays as it was. The
/// tree rules and limits are checked again afterwards.
pub fn apply(layout: &mut Layout, patches: Vec<Patch>) -> Result<(), String> {
    let _ = (layout, patches);
    Err("updates are not read yet".to_owned())
}
