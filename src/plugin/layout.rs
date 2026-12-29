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

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value};

use super::api::OutputError;
use super::form;
use super::ui::{self, At};
use crate::i18n::{fill, tr};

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
#[allow(dead_code, reason = "P30: the manifest reads it")]
pub const PANEL_WIDTH: std::ops::RangeInclusive<u16> = 240..=1600;

/// The width of the narrowest grid column (`min_column_width`), in logical pixels.
pub const MIN_COLUMN_WIDTH: std::ops::RangeInclusive<u16> = 40..=1200;
/// How far a `since` may lie from now, either way, in seconds (100 years).
pub const MAX_SINCE_SECS: u64 = 3_155_760_000;
/// The weight of one tree, in bytes (it may grow by updates beyond one answer): the bytes of
/// all its texts, ids and keys, plus [`PART_WEIGHT`] for each part of a table or form. Nodes,
/// spans, options and list items have budgets of their own ([`MAX_NODES`], [`MAX_ITEMS`]); a
/// table or form is one node however many parts it has, so without the weight of its parts
/// a few small updates could pile up millions of them. With it, what a tree keeps is bounded
/// after any sequence of updates: at most 16 MiB / 64 B = 262,144 parts of tables and forms
/// (the largest, a form field, takes about 180 bytes) next to the nodes and items.
pub const MAX_TEXT_BYTES: usize = ui::MAX_ANSWER;
/// What each part of a table or form weighs in [`MAX_TEXT_BYTES`] besides its texts: a form
/// field, a field option or segment colour, a list entry and each value in it, a table column,
/// row, cell, detail line and row action (about what such a part takes in memory).
pub const PART_WEIGHT: usize = 64;
/// The spacing of rows, columns and grids unless they set one.
pub const DEFAULT_SPACING: f32 = 8.0;
/// The spacing of list items unless the list sets one.
pub const DEFAULT_LIST_SPACING: f32 = 6.0;
/// The height of a closed list item unless the list sets one.
pub const DEFAULT_ITEM_HEIGHT: f32 = 56.0;
/// The pause after typing unless the input sets one, in milliseconds.
pub const DEFAULT_DEBOUNCE_MS: u32 = 300;

/// The icons a layout may name: the header icons ([`super::display::ICONS`]) plus those of the
/// contract's extras that Patina has a glyph for (`plugin_display::glyph`; `filter`,
/// `chevron-right`, `link` and `user` it cannot draw, so they are refused). Sorted.
pub const ICONS: &[&str] = &[
    "alert",
    "arrow-down",
    "arrow-up",
    "battery",
    "bell",
    "bolt",
    "check",
    "chevron-down",
    "clock",
    "close",
    "copy",
    "cpu",
    "disk",
    "eye",
    "fan",
    "gauge",
    "gear",
    "hourglass",
    "keyboard",
    "list",
    "lock",
    "memory",
    "pencil",
    "pin",
    "plus",
    "prompt",
    "refresh",
    "rule",
    "search",
    "server",
    "shield",
    "sparkle",
    "swap",
    "terminal",
    "thermometer",
    "tunnel",
];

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
#[allow(dead_code, reason = "P30: the layout view sends them")]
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

#[allow(dead_code, reason = "P30: for the layout view")]
impl Layout {
    /// The node with the id `id` outside list items.
    pub fn find(&self, id: &str) -> Option<&Node> {
        find(&self.root, id)
    }
}

#[allow(dead_code, reason = "P30: for the layout view")]
impl List {
    /// The item with the key `key`.
    pub fn item(&self, key: &str) -> Option<&Item> {
        self.index.get(key).and_then(|&at| self.items.get(at))
    }

    /// Builds [`List::index`] again from `items`.
    pub fn reindex(&mut self) {
        self.index = self
            .items
            .iter()
            .enumerate()
            .map(|(at, item)| (item.key.clone(), at))
            .collect();
    }
}

impl LayoutEvent {
    /// The event as the plugin reads it.
    pub fn to_json(&self) -> Value {
        let (event, id, item) = match self {
            LayoutEvent::Click { id, item } => ("click", id, item),
            LayoutEvent::Remove { id, item } => ("remove", id, item),
            LayoutEvent::Change { id, item, .. } => ("change", id, item),
            LayoutEvent::Toggle { id, item, .. } => ("toggle", id, item),
        };
        let mut out = Map::new();
        out.insert("event".into(), event.into());
        out.insert("id".into(), id.as_str().into());
        if let Some(item) = item {
            out.insert("list".into(), item.list.as_str().into());
            out.insert("key".into(), item.key.as_str().into());
        }
        match self {
            LayoutEvent::Change { value, .. } => {
                out.insert("value".into(), value.clone());
            }
            LayoutEvent::Toggle { open, .. } => {
                out.insert("open".into(), (*open).into());
            }
            LayoutEvent::Click { .. } | LayoutEvent::Remove { .. } => {}
        }
        Value::Object(out)
    }

    /// Whether the user started it on purpose (a click or a remove).
    pub fn user_started(&self) -> bool {
        matches!(self, LayoutEvent::Click { .. } | LayoutEvent::Remove { .. })
    }

    /// Whether this event replaces `older` while that one waits (a newer change of the same
    /// input, a newer toggle of the same section or item).
    pub fn replaces(&self, older: &LayoutEvent) -> bool {
        match (self, older) {
            (
                LayoutEvent::Change { id, item, .. },
                LayoutEvent::Change {
                    id: old_id,
                    item: old_item,
                    ..
                },
            )
            | (
                LayoutEvent::Toggle { id, item, .. },
                LayoutEvent::Toggle {
                    id: old_id,
                    item: old_item,
                    ..
                },
            ) => id == old_id && item == old_item,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// A refusal at `at` with a translated `problem` (the form of the v4 checks).
fn fail(at: &At<'_>, problem: &str) -> OutputError {
    OutputError::Invalid(fill(
        tr("{problem} (at {place})"),
        &[("problem", problem), ("place", &at.to_string())],
    ))
}

/// The problem of a tree over [`MAX_TEXT_BYTES`].
fn too_heavy() -> &'static str {
    tr("the layout weighs more than 16 MiB (its texts, plus 64 bytes for each part of a table or form)")
}

fn detail(error: OutputError) -> String {
    match error {
        OutputError::Invalid(detail) | OutputError::Reported(detail) => detail,
    }
}

/// What an update without a layout tree to change gets (the view says it: only it knows
/// whether a tree is shown).
#[allow(dead_code, reason = "P30: the layout view says it")]
pub fn update_without_layout() -> OutputError {
    fail(&At::root("update"), tr("update without a layout"))
}

/// The time now in unix seconds.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Counts what a tree (or an update) holds while it is read, before the big vectors are built.
struct Reader {
    nodes: usize,
    items: usize,
    /// The weight of the tables and forms read (as [`check`] counts it), so that an answer
    /// with too many of their parts is refused as soon as they are read.
    weight: usize,
    /// The keys named by the `order`s of an update (each costs a pass through its list).
    ordered: usize,
    /// The rows of tables and the ids outside list items (shared with the v4 table parser).
    v4: ui::Budget,
    /// The ids of the list item being read.
    item_ids: Option<HashSet<String>>,
    now: i64,
}

impl Reader {
    fn new() -> Reader {
        Reader {
            nodes: 0,
            items: 0,
            weight: 0,
            ordered: 0,
            v4: ui::Budget {
                v4: true,
                ..ui::Budget::default()
            },
            item_ids: None,
            now: now(),
        }
    }

    fn count(&mut self, nodes: usize, at: &At<'_>) -> Result<(), OutputError> {
        self.nodes = self.nodes.saturating_add(nodes);
        if self.nodes > MAX_NODES {
            return Err(fail(at, tr("the layout has more than 100000 nodes")));
        }
        Ok(())
    }

    fn weigh(&mut self, weight: usize, at: &At<'_>) -> Result<(), OutputError> {
        self.weight = self.weight.saturating_add(weight);
        if self.weight > MAX_TEXT_BYTES {
            return Err(fail(at, too_heavy()));
        }
        Ok(())
    }

    fn count_items(&mut self, items: usize, at: &At<'_>) -> Result<(), OutputError> {
        self.items = self.items.saturating_add(items);
        if self.items > MAX_ITEMS {
            return Err(fail(at, tr("the layout has more than 100000 list items")));
        }
        Ok(())
    }
}

/// Reads and checks the `layout` of an API 5 answer: a whole new tree.
pub fn parse_layout(value: &Value) -> Result<Layout, OutputError> {
    let at = At::root("layout");
    let mut reader = Reader::new();
    let layout = Layout {
        root: node(value, &at, 0, &mut reader)?,
    };
    check(&layout).map_err(|problem| fail(&at, problem))?;
    Ok(layout)
}

/// Reads and checks the `update` of an API 5 answer. Each node is checked on its own here;
/// [`apply`] checks the tree they make.
pub fn parse_update(value: &Value) -> Result<Vec<Patch>, OutputError> {
    let root = At::root("update");
    let Value::Array(ops) = value else {
        return Err(ui::bad(&root, "a list was expected"));
    };
    if ops.len() > MAX_UPDATES {
        return Err(fail(&root, tr("an update has at most 1000 operations")));
    }
    let mut reader = Reader::new();
    let mut patches = Vec::with_capacity(ops.len());
    for (index, op) in ops.iter().enumerate() {
        let at = root.index(index);
        let map = ui::object(op, &at)?;
        // Ids are unique within one operation's nodes; the tree they make is checked by `apply`.
        reader.v4.ids.clear();
        patches.push(match (ui::field(map, "replace"), ui::field(map, "list")) {
            (Some(value), None) => {
                let at = at.key("replace");
                let node = node(value, &at, 0, &mut reader)?;
                if node.id.is_none() {
                    return Err(ui::bad(&at.key("id"), "the element needs an id"));
                }
                Patch::Replace(node)
            }
            (None, Some(Value::String(id))) if ui::valid_id(id) => {
                list_patch(id, map, &at, &mut reader)?
            }
            (None, Some(_)) => {
                return Err(ui::bad(
                    &at.key("list"),
                    "an id has 1 to 64 letters, digits or -_.:",
                ))
            }
            _ => return Err(fail(&at, tr("an operation is either replace or list"))),
        });
    }
    Ok(patches)
}

fn list_patch(
    id: &str,
    map: &Map<String, Value>,
    at: &At<'_>,
    reader: &mut Reader,
) -> Result<Patch, OutputError> {
    let raw = ui::list_of(map, "upsert", at)?;
    let upsert_at = at.key("upsert");
    reader.count_items(raw.len(), &upsert_at)?;
    let mut keys = HashSet::with_capacity(raw.len());
    let mut upsert = Vec::with_capacity(raw.len());
    for (index, value) in raw.iter().enumerate() {
        let at = upsert_at.index(index);
        let item = item(value, &at, 1, reader)?;
        if !keys.insert(item.key.clone()) {
            return Err(fail(&at.key("key"), tr("two items have the same key")));
        }
        upsert.push(item);
    }
    let keys = |key: &'static str| -> Result<Vec<String>, OutputError> {
        let raw = ui::list_of(map, key, at)?;
        let at = at.key(key);
        if raw.len() > MAX_ITEMS {
            return Err(fail(&at, tr("the layout has more than 100000 list items")));
        }
        raw.iter()
            .enumerate()
            .map(|(index, value)| item_key(Some(value), &at.index(index)))
            .collect()
    };
    let remove = keys("remove")?;
    let order = match ui::field(map, "order") {
        None => None,
        Some(_) => {
            let order = keys("order")?;
            // An order is a pass through the whole list: one per list and update is all a
            // plugin needs, so all of them together name at most as many keys as a tree has.
            reader.ordered = reader.ordered.saturating_add(order.len());
            if reader.ordered > MAX_ITEMS {
                return Err(fail(
                    &at.key("order"),
                    tr("the orders of an update name more than 100000 keys"),
                ));
            }
            let mut seen = HashSet::with_capacity(order.len());
            if let Some(index) = order.iter().position(|key| !seen.insert(key.as_str())) {
                return Err(fail(
                    &at.key("order").index(index),
                    tr("order names every key of the list exactly once"),
                ));
            }
            Some(order)
        }
    };
    Ok(Patch::List {
        id: id.to_owned(),
        upsert,
        remove,
        order,
    })
}

/// The node types that send events, which need an id.
fn needs_id(kind: &str) -> bool {
    matches!(
        kind,
        "button" | "chip" | "input" | "select" | "multi" | "segment" | "list" | "table" | "form"
    )
}

/// The node's id: checked, and unique outside list items or within its list item.
fn node_id(
    map: &Map<String, Value>,
    at: &At<'_>,
    required: bool,
    reader: &mut Reader,
) -> Result<Option<String>, OutputError> {
    if !required && ui::field(map, "id").is_none() {
        return Ok(None);
    }
    let id = ui::id_of(map, at)?;
    let fresh = match &mut reader.item_ids {
        Some(ids) => ids.insert(id.clone()),
        None => reader.v4.ids.insert(id.clone()),
    };
    if !fresh {
        return Err(match reader.item_ids {
            Some(_) => fail(
                &at.key("id"),
                tr("two nodes of one list item have the same id"),
            ),
            None => ui::bad(&at.key("id"), "two elements have the same id"),
        });
    }
    Ok(Some(id))
}

fn node(
    value: &Value,
    at: &At<'_>,
    depth: usize,
    reader: &mut Reader,
) -> Result<Node, OutputError> {
    reader.count(1, at)?;
    if depth >= MAX_DEPTH {
        return Err(fail(at, tr("the layout nests deeper than 24 levels")));
    }
    let map = ui::object(value, at)?;
    let kind = ui::field(map, "type")
        .and_then(Value::as_str)
        .ok_or_else(|| fail(&at.key("type"), tr("the node has no type")))?;
    if reader.item_ids.is_some() && matches!(kind, "list" | "table" | "form") {
        return Err(fail(
            &at.key("type"),
            tr("no list, table or form inside a list item"),
        ));
    }
    let size = size(map, at)?;
    if kind == "table" {
        // The v4 table: its id goes into the same set as the other ids outside list items.
        let table = ui::table(map, at, &mut reader.v4)?;
        reader.weigh(table_weight(&table), at)?;
        return Ok(Node {
            id: Some(table.id.clone()),
            size,
            kind: Kind::Table(Box::new(table)),
        });
    }
    if kind == "form" {
        // The node's id is the form's: `form::parse` reads the same key.
        let id = ui::unique_id(map, at, &mut reader.v4)?;
        let form = form::parse(value, 4).map_err(|error| fail(at, &error))?;
        reader.weigh(form_weight(&form), at)?;
        return Ok(Node {
            id: Some(id),
            size,
            kind: Kind::Form(Box::new(form)),
        });
    }
    let required = needs_id(kind) || (kind == "section" && ui::flag(map, "collapsible", at)?);
    let id = node_id(map, at, required, reader)?;
    let kind = match kind {
        "row" => Kind::Row {
            stack: stack(map, at, depth, reader, Align::Center)?,
            wrap: ui::flag(map, "wrap", at)?,
        },
        "column" => Kind::Column(stack(map, at, depth, reader, Align::Start)?),
        "grid" => Kind::Grid {
            children: children(map, at, depth, reader)?,
            columns: match ui::field(map, "columns") {
                None => 2,
                Some(value) => value
                    .as_u64()
                    .and_then(|columns| u16::try_from(columns).ok())
                    .filter(|columns| GRID_COLUMNS.contains(columns))
                    .ok_or_else(|| fail(&at.key("columns"), tr("a grid has 1 to 12 columns")))?,
            },
            min_column_width: match ui::field(map, "min_column_width") {
                None => None,
                Some(value) => Some(
                    value
                        .as_f64()
                        .filter(|width| {
                            (f64::from(*MIN_COLUMN_WIDTH.start())
                                ..=f64::from(*MIN_COLUMN_WIDTH.end()))
                                .contains(width)
                        })
                        .map(|width| width as f32)
                        .ok_or_else(|| {
                            fail(
                                &at.key("min_column_width"),
                                tr("a minimum column width is 40 to 1200 pixels"),
                            )
                        })?,
                ),
            },
            spacing: spacing(map, "spacing", at, DEFAULT_SPACING)?,
            frame: frame(map, at)?,
        },
        "scroll" => match ui::field(map, "child") {
            Some(child) => {
                Kind::Scroll(Box::new(node(child, &at.key("child"), depth + 1, reader)?))
            }
            None => return Err(fail(&at.key("child"), tr("a scroll needs one child node"))),
        },
        "section" => Kind::Section {
            title: ui::optional_text(map, "title", at)?,
            children: children(map, at, depth, reader)?,
            collapsible: ui::flag(map, "collapsible", at)?,
            open: ui::field(map, "open").is_none() || ui::flag(map, "open", at)?,
            toggle_events: ui::flag(map, "toggle_events", at)?,
        },
        "spacer" => Kind::Spacer,
        "separator" => Kind::Separator,
        "text" => Kind::Text(text(map, at, reader)?),
        "badge" => Kind::Badge {
            text: ui::required_text(map, "text", at)?,
            color: ui::color(map, at, true)?,
        },
        "chip" => Kind::Chip {
            label: ui::required_text(map, "label", at)?,
            color: ui::color(map, at, true)?,
            active: ui::flag(map, "active", at)?,
            dashed: ui::flag(map, "dashed", at)?,
            removable: ui::flag(map, "removable", at)?,
        },
        "tile" => Kind::Tile {
            label: ui::optional_text(map, "label", at)?.unwrap_or_default(),
            value: ui::required_text(map, "value", at)?,
            color: ui::color(map, at, true)?,
            active: ui::flag(map, "active", at)?,
            dim: ui::flag(map, "dim", at)?,
        },
        "icon" => Kind::Icon {
            name: match icon(map, "name", at)? {
                Some(name) => name,
                None => return Err(ui::bad(&at.key("name"), "a required text is missing")),
            },
            color: ui::color(map, at, true)?,
            size: match ui::field(map, "size") {
                None => IconSize::Normal,
                Some(value) => match value.as_str() {
                    Some("small") => IconSize::Small,
                    Some("normal") => IconSize::Normal,
                    Some("large") => IconSize::Large,
                    _ => return Err(fail(&at.key("size"), tr("an unknown size"))),
                },
            },
        },
        "button" => {
            let label = ui::optional_text(map, "label", at)?;
            let icon = icon(map, "icon", at)?;
            if label.is_none() && icon.is_none() {
                return Err(fail(
                    &at.key("label"),
                    tr("a button needs a label or an icon"),
                ));
            }
            Kind::Button {
                label,
                icon,
                style: ui::button_style(map, at)?,
                look: ui::look(map, at, true)?,
            }
        }
        "since" => Kind::Since {
            at: ui::field(map, "at")
                .and_then(Value::as_i64)
                .filter(|at| at.abs_diff(reader.now) <= MAX_SINCE_SECS)
                .ok_or_else(|| {
                    fail(
                        &at.key("at"),
                        tr("a time is unix seconds at most 100 years from now"),
                    )
                })?,
            prefix: ui::optional_text(map, "prefix", at)?,
            style: style(map, at, Style::default())?,
        },
        "input" => Kind::Input {
            value: ui::optional_text(map, "value", at)?.unwrap_or_default(),
            placeholder: ui::optional_text(map, "placeholder", at)?,
            icon: icon(map, "icon", at)?,
            debounce_ms: match ui::field(map, "debounce_ms") {
                None => DEFAULT_DEBOUNCE_MS,
                Some(value) => value
                    .as_u64()
                    .and_then(|ms| u32::try_from(ms).ok())
                    .filter(|ms| *ms <= MAX_DEBOUNCE_MS)
                    .ok_or_else(|| {
                        fail(
                            &at.key("debounce_ms"),
                            tr("a pause is 0 to 5000 milliseconds"),
                        )
                    })?,
            },
        },
        "select" => {
            let options = choices(map, at, 1..=MAX_OPTIONS, reader)?;
            Kind::Select {
                value: chosen(map, at, &options)?,
                options,
                placeholder: ui::optional_text(map, "placeholder", at)?,
            }
        }
        "segment" => {
            let options = choices(map, at, SEGMENT_OPTIONS, reader)?;
            Kind::Segment {
                value: chosen(map, at, &options)?,
                options,
            }
        }
        "multi" => {
            let options = choices(map, at, 1..=MAX_OPTIONS, reader)?;
            Kind::Multi {
                value: multi_value(map, at, &options)?,
                options,
            }
        }
        "list" => Kind::List(list(map, at, depth, reader)?),
        _ => return Err(ui::bad(&at.key("type"), "an unknown element type")),
    };
    Ok(Node { id, size, kind })
}

fn children(
    map: &Map<String, Value>,
    at: &At<'_>,
    depth: usize,
    reader: &mut Reader,
) -> Result<Vec<Node>, OutputError> {
    let at = at.key("children");
    let raw = match ui::field(map, "children") {
        None => return Ok(Vec::new()),
        Some(Value::Array(raw)) => raw,
        Some(_) => return Err(fail(&at, tr("a list of nodes was expected"))),
    };
    let mut out = Vec::with_capacity(raw.len().min(MAX_NODES.saturating_sub(reader.nodes)));
    for (index, value) in raw.iter().enumerate() {
        out.push(node(value, &at.index(index), depth + 1, reader)?);
    }
    Ok(out)
}

fn stack(
    map: &Map<String, Value>,
    at: &At<'_>,
    depth: usize,
    reader: &mut Reader,
    align: Align,
) -> Result<Stack, OutputError> {
    Ok(Stack {
        children: children(map, at, depth, reader)?,
        spacing: spacing(map, "spacing", at, DEFAULT_SPACING)?,
        padding: padding(map, at)?,
        align: alignment(map, at, align)?,
        frame: frame(map, at)?,
    })
}

/// A number of pixels from 0 to `max`.
fn pixels(value: &Value, max: f32) -> Option<f32> {
    value
        .as_f64()
        .filter(|pixels| pixels.is_finite() && (0.0..=f64::from(max)).contains(pixels))
        .map(|pixels| pixels as f32)
}

fn length(map: &Map<String, Value>, key: &'static str, at: &At<'_>) -> Result<Length, OutputError> {
    let length = match ui::field(map, key) {
        None => Some(Length::Auto),
        Some(Value::String(name)) => match name.as_str() {
            "fill" => Some(Length::Fill(1)),
            "content" => Some(Length::Content),
            _ => None,
        },
        Some(Value::Object(share)) => share
            .get("fill")
            .and_then(Value::as_u64)
            .filter(|share| (1..=12).contains(share))
            .map(|share| Length::Fill(share as u16)),
        Some(value) => pixels(value, MAX_PIXELS).map(Length::Fixed),
    };
    length.ok_or_else(|| {
        fail(
            &at.key(key),
            tr("a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels"),
        )
    })
}

fn bound(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<Option<f32>, OutputError> {
    ui::field(map, key)
        .map(|value| {
            pixels(value, MAX_PIXELS)
                .ok_or_else(|| fail(&at.key(key), tr("a size is 0 to 4096 pixels")))
        })
        .transpose()
}

fn size(map: &Map<String, Value>, at: &At<'_>) -> Result<Size, OutputError> {
    let size = Size {
        width: length(map, "width", at)?,
        height: length(map, "height", at)?,
        min_width: bound(map, "min_width", at)?,
        max_width: bound(map, "max_width", at)?,
        min_height: bound(map, "min_height", at)?,
        max_height: bound(map, "max_height", at)?,
    };
    for (min, max, key) in [
        (size.min_width, size.max_width, "max_width"),
        (size.min_height, size.max_height, "max_height"),
    ] {
        if let (Some(min), Some(max)) = (min, max) {
            if min > max {
                return Err(fail(
                    &at.key(key),
                    tr("the minimum is larger than the maximum"),
                ));
            }
        }
    }
    Ok(size)
}

fn spacing(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
    default: f32,
) -> Result<f32, OutputError> {
    match ui::field(map, key) {
        None => Ok(default),
        Some(value) => pixels(value, MAX_SPACING)
            .ok_or_else(|| fail(&at.key(key), tr("a spacing is 0 to 64 pixels"))),
    }
}

fn padding(map: &Map<String, Value>, at: &At<'_>) -> Result<Padding, OutputError> {
    let padding = match ui::field(map, "padding") {
        None => Some(Padding::default()),
        Some(Value::Array(pair)) => match pair.as_slice() {
            [vertical, horizontal] => pixels(vertical, MAX_SPACING)
                .zip(pixels(horizontal, MAX_SPACING))
                .map(|(vertical, horizontal)| Padding {
                    vertical,
                    horizontal,
                }),
            _ => None,
        },
        Some(value) => pixels(value, MAX_SPACING).map(|all| Padding {
            vertical: all,
            horizontal: all,
        }),
    };
    padding.ok_or_else(|| {
        fail(
            &at.key("padding"),
            tr("a padding is a number or a pair of numbers from 0 to 64"),
        )
    })
}

fn alignment(map: &Map<String, Value>, at: &At<'_>, default: Align) -> Result<Align, OutputError> {
    match ui::field(map, "align") {
        None => Ok(default),
        Some(value) => match value.as_str() {
            Some("start") => Ok(Align::Start),
            Some("center") => Ok(Align::Center),
            Some("end") => Ok(Align::End),
            _ => Err(ui::bad(&at.key("align"), "an unknown alignment")),
        },
    }
}

fn frame(map: &Map<String, Value>, at: &At<'_>) -> Result<Frame, OutputError> {
    match ui::field(map, "frame") {
        None => Ok(Frame::None),
        Some(value) => match value.as_str() {
            Some("none") => Ok(Frame::None),
            Some("card") => Ok(Frame::Card),
            Some("inset") => Ok(Frame::Inset),
            _ => Err(fail(&at.key("frame"), tr("an unknown frame"))),
        },
    }
}

/// An icon by name from [`ICONS`], or `None` when `key` is left out.
fn icon(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<Option<&'static str>, OutputError> {
    match ui::field(map, key) {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .and_then(|name| ICONS.iter().copied().find(|known| *known == name))
            .map(Some)
            .ok_or_else(|| fail(&at.key(key), tr("an icon Patina does not have"))),
    }
}

/// The style keys of `map`; what it leaves out comes from `base`.
fn style(map: &Map<String, Value>, at: &At<'_>, base: Style) -> Result<Style, OutputError> {
    let flag = |key: &'static str, base: bool| -> Result<bool, OutputError> {
        match ui::field(map, key) {
            None => Ok(base),
            Some(_) => ui::flag(map, key, at),
        }
    };
    let style = Style {
        bold: flag("bold", base.bold)?,
        dim: flag("dim", base.dim)?,
        mono: flag("mono", base.mono)?,
        small: flag("small", base.small)?,
        large: flag("large", base.large)?,
        color: match ui::field(map, "color") {
            None => base.color,
            Some(_) => ui::color(map, at, true)?,
        },
    };
    if style.small && style.large {
        return Err(fail(
            &at.key("large"),
            tr("small and large exclude each other"),
        ));
    }
    Ok(style)
}

fn text(map: &Map<String, Value>, at: &At<'_>, reader: &mut Reader) -> Result<Text, OutputError> {
    let base = style(map, at, Style::default())?;
    let spans = match (ui::field(map, "text"), ui::field(map, "spans")) {
        (Some(value), None) => vec![Span {
            text: span_text(value, &at.key("text"))?,
            style: base,
        }],
        (None, Some(Value::Array(raw))) => {
            let at = at.key("spans");
            if raw.is_empty() || raw.len() > MAX_SPANS {
                return Err(fail(&at, tr("a text has 1 to 64 spans")));
            }
            reader.count(raw.len(), &at)?;
            let mut spans = Vec::with_capacity(raw.len());
            for (index, value) in raw.iter().enumerate() {
                let at = at.index(index);
                let map = ui::object(value, &at)?;
                spans.push(Span {
                    text: match ui::field(map, "text") {
                        Some(value) => span_text(value, &at.key("text"))?,
                        None => return Err(ui::bad(&at.key("text"), "a required text is missing")),
                    },
                    style: style(map, &at, base)?,
                });
            }
            spans
        }
        (None, Some(_)) => return Err(ui::bad(&at.key("spans"), "a list was expected")),
        (Some(_), Some(_)) => {
            return Err(fail(
                &at.key("spans"),
                tr("a text has either text or spans"),
            ))
        }
        (None, None) => return Err(ui::bad(&at.key("text"), "a required text is missing")),
    };
    Ok(Text {
        spans,
        wrap: match ui::field(map, "wrap") {
            None => Wrap::Word,
            Some(value) => match value.as_str() {
                Some("word") => Wrap::Word,
                Some("none") => Wrap::None,
                Some("ellipsis") => Wrap::Ellipsis,
                _ => return Err(fail(&at.key("wrap"), tr("an unknown wrap"))),
            },
        },
        max_lines: match ui::field(map, "max_lines") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .and_then(|lines| u16::try_from(lines).ok())
                    .filter(|lines| (1..=MAX_LINES).contains(lines))
                    .ok_or_else(|| fail(&at.key("max_lines"), tr("a line count is 1 to 100")))?,
            ),
        },
        align: alignment(map, at, Align::Start)?,
    })
}

/// The text of a text node or span: the checks of [`ui::text_of`] (at most [`ui::MAX_TEXT`]
/// characters, hidden characters removed) with line breaks kept, but spaces kept as they are
/// (spans are shown joined, so the space at the end of one is the gap before the next; a tab
/// is one space).
fn span_text(value: &Value, at: &At<'_>) -> Result<String, OutputError> {
    let text = match value {
        Value::String(text) => text.as_str(),
        Value::Number(_) | Value::Bool(_) | Value::Null => return ui::text_of(value, at, true),
        _ => return Err(ui::bad(at, "a text was expected")),
    };
    if text.chars().count() > ui::MAX_TEXT {
        return Err(ui::bad(at, "a text is longer than 8192 characters"));
    }
    Ok(text
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            c if c.is_whitespace() && c.is_control() => (c == '\t').then_some(' '),
            c if c.is_whitespace() => Some(' '),
            c if crate::cleantext::is_hidden(c) => None,
            c => Some(c),
        })
        .collect())
}

/// A key (of a list item, an option value): 1 to [`ui::MAX_KEY`] bytes, kept as it is (it is
/// sent back, not shown); a number is taken as its text.
fn key_of(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(key)) if !key.is_empty() && key.len() <= ui::MAX_KEY => {
            Some(key.clone())
        }
        Some(Value::Number(number)) => Some(number.to_string()),
        _ => None,
    }
}

fn item_key(value: Option<&Value>, at: &At<'_>) -> Result<String, OutputError> {
    key_of(value).ok_or_else(|| fail(at, tr("a list item needs a key of 1 to 512 bytes")))
}

fn option_value(value: Option<&Value>, at: &At<'_>) -> Result<String, OutputError> {
    key_of(value).ok_or_else(|| fail(at, tr("an option value has 1 to 512 bytes")))
}

/// The options of a select, multi or segment (`count` of them); each counts as a node.
fn choices(
    map: &Map<String, Value>,
    at: &At<'_>,
    count: std::ops::RangeInclusive<usize>,
    reader: &mut Reader,
) -> Result<Vec<Choice>, OutputError> {
    let raw = ui::list_of(map, "options", at)?;
    let at = at.key("options");
    if !count.contains(&raw.len()) {
        return Err(fail(
            &at,
            if *count.end() == MAX_OPTIONS {
                tr("a select or multi has 1 to 1000 options")
            } else {
                tr("a segment has 2 to 12 options")
            },
        ));
    }
    reader.count(raw.len(), &at)?;
    let mut seen = HashSet::with_capacity(raw.len());
    let mut out = Vec::with_capacity(raw.len());
    for (index, value) in raw.iter().enumerate() {
        let at = at.index(index);
        let map = ui::object(value, &at)?;
        let value = option_value(ui::field(map, "value"), &at.key("value"))?;
        if !seen.insert(value.clone()) {
            return Err(fail(
                &at.key("value"),
                tr("two options have the same value"),
            ));
        }
        out.push(Choice {
            label: match ui::optional_text(map, "label", &at)? {
                Some(label) => label,
                None => crate::cleantext::one_line(&value),
            },
            color: match ui::field(map, "color") {
                None => None,
                Some(_) => Some(ui::color(map, &at, true)?),
            },
            value,
        });
    }
    Ok(out)
}

/// The chosen value of a select or segment: one of the options, or none.
fn chosen(
    map: &Map<String, Value>,
    at: &At<'_>,
    options: &[Choice],
) -> Result<Option<String>, OutputError> {
    let Some(value) = ui::field(map, "value") else {
        return Ok(None);
    };
    let at = at.key("value");
    let value = option_value(Some(value), &at)?;
    if !options.iter().any(|option| option.value == value) {
        return Err(fail(&at, tr("no option has this value")));
    }
    Ok(Some(value))
}

fn multi_value(
    map: &Map<String, Value>,
    at: &At<'_>,
    options: &[Choice],
) -> Result<MultiValue, OutputError> {
    let tristate = ui::flag(map, "tristate", at)?;
    let at = at.key("value");
    let values: HashSet<&str> = options.iter().map(|option| option.value.as_str()).collect();
    let known = |value: String, at: &At<'_>| -> Result<String, OutputError> {
        if values.contains(value.as_str()) {
            Ok(value)
        } else {
            Err(fail(at, tr("no option has this value")))
        }
    };
    let value = ui::field(map, "value");
    if tristate {
        let mut out = BTreeMap::new();
        match value {
            None => {}
            Some(Value::Object(states)) => {
                if states.len() > options.len() {
                    return Err(fail(&at, tr("no option has this value")));
                }
                for (name, state) in states {
                    let value = known(name.clone(), &at)?;
                    let on = match state.as_str() {
                        Some("on") => true,
                        Some("off") => false,
                        _ => {
                            return Err(fail(
                                &at,
                                tr("a tri-state value maps option values to on or off"),
                            ))
                        }
                    };
                    out.insert(value, on);
                }
            }
            Some(_) => {
                return Err(fail(
                    &at,
                    tr("a tri-state value maps option values to on or off"),
                ))
            }
        }
        return Ok(MultiValue::Tri(out));
    }
    let raw = match value {
        None => return Ok(MultiValue::Set(Vec::new())),
        Some(Value::Array(raw)) if raw.len() <= options.len() => raw,
        Some(Value::Array(_)) => return Err(fail(&at, tr("a value is named twice"))),
        Some(_) => return Err(fail(&at, tr("a value is a list of option values"))),
    };
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    let mut seen = HashSet::with_capacity(raw.len());
    for (index, value) in raw.iter().enumerate() {
        let at = at.index(index);
        let value = known(option_value(Some(value), &at)?, &at)?;
        if !seen.insert(value.clone()) {
            return Err(fail(&at, tr("a value is named twice")));
        }
        out.push(value);
    }
    Ok(MultiValue::Set(out))
}

fn list(
    map: &Map<String, Value>,
    at: &At<'_>,
    depth: usize,
    reader: &mut Reader,
) -> Result<List, OutputError> {
    let raw = ui::list_of(map, "items", at)?;
    let items_at = at.key("items");
    reader.count_items(raw.len(), &items_at)?;
    let mut items = Vec::with_capacity(raw.len());
    let mut index = HashMap::with_capacity(raw.len());
    for (position, value) in raw.iter().enumerate() {
        let at = items_at.index(position);
        let item = item(value, &at, depth + 1, reader)?;
        if index.insert(item.key.clone(), position).is_some() {
            return Err(fail(&at.key("key"), tr("two items have the same key")));
        }
        items.push(item);
    }
    Ok(List {
        items,
        item_height: match ui::field(map, "item_height") {
            None => DEFAULT_ITEM_HEIGHT,
            Some(value) => value
                .as_u64()
                .and_then(|height| u16::try_from(height).ok())
                .filter(|height| ITEM_HEIGHT.contains(height))
                .map(f32::from)
                .ok_or_else(|| {
                    fail(
                        &at.key("item_height"),
                        tr("an item height is 24 to 400 pixels"),
                    )
                })?,
        },
        spacing: spacing(map, "spacing", at, DEFAULT_LIST_SPACING)?,
        empty: ui::optional_text(map, "empty", at)?,
        toggle_events: ui::flag(map, "toggle_events", at)?,
        index,
    })
}

/// One list item; its nodes have ids of their own scope.
fn item(
    value: &Value,
    at: &At<'_>,
    depth: usize,
    reader: &mut Reader,
) -> Result<Item, OutputError> {
    let map = ui::object(value, at)?;
    let key = item_key(ui::field(map, "key"), &at.key("key"))?;
    reader.item_ids = Some(HashSet::new());
    let shown = match ui::field(map, "node") {
        Some(value) => node(value, &at.key("node"), depth, reader)?,
        None => return Err(fail(&at.key("node"), tr("a list item needs a node"))),
    };
    let expand = match ui::field(map, "expand") {
        Some(value) => Some(node(value, &at.key("expand"), depth, reader)?),
        None => None,
    };
    reader.item_ids = None;
    Ok(Item {
        key,
        node: shown,
        expand,
        open: match ui::field(map, "open") {
            None => None,
            Some(_) => Some(ui::flag(map, "open", at)?),
        },
        color: match ui::field(map, "color") {
            None => None,
            Some(_) => Some(ui::color(map, at, true)?),
        },
    })
}

// ---------------------------------------------------------------------------
// The rules of a whole tree (after reading and after every update)
// ---------------------------------------------------------------------------

/// What a whole tree holds.
#[derive(Default)]
struct Census<'a> {
    nodes: usize,
    items: usize,
    rows: usize,
    /// Texts, ids and keys in bytes, plus the parts of tables and forms ([`MAX_TEXT_BYTES`]).
    weight: usize,
    ids: HashSet<&'a str>,
}

/// Checks the rules of a whole tree: node, item, row and text counts, nesting, ids (unique
/// outside list items, and within each list item), no list, table or form in a list item, and
/// the index of every list. Gives the translated problem.
fn check(layout: &Layout) -> Result<(), &'static str> {
    let mut census = Census::default();
    census_of(&layout.root, 0, None, &mut census)?;
    if census.nodes > MAX_NODES {
        return Err(tr("the layout has more than 100000 nodes"));
    }
    if census.items > MAX_ITEMS {
        return Err(tr("the layout has more than 100000 list items"));
    }
    if census.rows > ui::MAX_ROWS {
        return Err(tr("the panel has more than 100000 rows"));
    }
    if census.weight > MAX_TEXT_BYTES {
        return Err(too_heavy());
    }
    Ok(())
}

fn census_of<'a>(
    node: &'a Node,
    depth: usize,
    mut item: Option<&mut HashSet<&'a str>>,
    census: &mut Census<'a>,
) -> Result<(), &'static str> {
    census.nodes += 1;
    if depth >= MAX_DEPTH {
        return Err(tr("the layout nests deeper than 24 levels"));
    }
    if let Some(id) = &node.id {
        census.weight += id.len();
        let fresh = match item.as_deref_mut() {
            Some(ids) => ids.insert(id),
            None => census.ids.insert(id),
        };
        if !fresh {
            return Err(match item {
                Some(_) => tr("two nodes of one list item have the same id"),
                None => tr("two elements have the same id"),
            });
        }
    }
    // A table or form goes by its own id (its events name it): the node's id is the same.
    let own = match &node.kind {
        Kind::Table(table) => Some(table.id.as_str()),
        Kind::Form(form) => Some(form.id.as_str()),
        _ => None,
    };
    if own.is_some() && own != node.id.as_deref() {
        return Err(tr("the element needs an id"));
    }
    if item.is_some() && matches!(node.kind, Kind::List(_) | Kind::Table(_) | Kind::Form(_)) {
        return Err(tr("no list, table or form inside a list item"));
    }
    let texts = |census: &mut Census<'a>, texts: &[&str]| {
        census.weight += texts.iter().map(|text| text.len()).sum::<usize>();
    };
    let options = |census: &mut Census<'a>, options: &[Choice]| {
        census.nodes += options.len();
        census.weight += options
            .iter()
            .map(|option| option.value.len() + option.label.len())
            .sum::<usize>();
    };
    let mut children: &'a [Node] = &[];
    match &node.kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => children = &stack.children,
        Kind::Grid { children: own, .. } => children = own,
        Kind::Section {
            title,
            children: own,
            ..
        } => {
            texts(census, &[title.as_deref().unwrap_or_default()]);
            children = own;
        }
        Kind::Scroll(child) => children = std::slice::from_ref(child.as_ref()),
        Kind::Spacer | Kind::Separator | Kind::Icon { .. } => {}
        Kind::Text(text) => {
            census.nodes += text.spans.len();
            census.weight += text.spans.iter().map(|span| span.text.len()).sum::<usize>();
        }
        Kind::Badge { text, .. } => texts(census, &[text]),
        Kind::Chip { label, .. } => texts(census, &[label]),
        Kind::Tile { label, value, .. } => texts(census, &[label, value]),
        Kind::Button { label, .. } => texts(census, &[label.as_deref().unwrap_or_default()]),
        Kind::Since { prefix, .. } => texts(census, &[prefix.as_deref().unwrap_or_default()]),
        Kind::Input {
            value, placeholder, ..
        } => texts(census, &[value, placeholder.as_deref().unwrap_or_default()]),
        Kind::Select {
            options: own,
            placeholder,
            ..
        } => {
            options(census, own);
            texts(census, &[placeholder.as_deref().unwrap_or_default()]);
        }
        Kind::Multi { options: own, .. } | Kind::Segment { options: own, .. } => {
            options(census, own)
        }
        Kind::Table(table) => {
            census.rows += table.rows.len();
            census.weight += table_weight(table);
        }
        Kind::Form(form) => census.weight += form_weight(form),
        Kind::List(list) => {
            census.items += list.items.len();
            texts(census, &[list.empty.as_deref().unwrap_or_default()]);
            if list.index.len() != list.items.len()
                || list
                    .items
                    .iter()
                    .enumerate()
                    .any(|(at, item)| list.index.get(&item.key) != Some(&at))
            {
                return Err(tr("two items have the same key"));
            }
            for item in &list.items {
                census.weight += item.key.len();
                let mut ids = HashSet::new();
                census_of(&item.node, depth + 1, Some(&mut ids), census)?;
                if let Some(expand) = &item.expand {
                    census_of(expand, depth + 1, Some(&mut ids), census)?;
                }
            }
        }
    }
    for child in children {
        census_of(child, depth + 1, item.as_deref_mut(), census)?;
    }
    Ok(())
}

/// The weight of a table ([`MAX_TEXT_BYTES`]): its texts (the lower-case copies for sorting and
/// filtering too), [`PART_WEIGHT`] for each column, row, cell, detail line and row action, and
/// the action indexes of the rows.
fn table_weight(table: &ui::Table) -> usize {
    let cell = |cell: &ui::Cell| -> usize {
        PART_WEIGHT
            + cell.text.len()
            + cell.sub.as_ref().map_or(0, String::len)
            + match &cell.sort {
                ui::SortKey::Text(text) => text.len(),
                ui::SortKey::Number(_) => 0,
            }
    };
    let row = |row: &ui::Row| -> usize {
        PART_WEIGHT
            + row.key.len()
            + row.haystack.len()
            + row.group.as_ref().map_or(0, String::len)
            + row
                .actions
                .as_ref()
                .map_or(0, |actions| actions.len() * std::mem::size_of::<usize>())
            + row.cells.iter().map(cell).sum::<usize>()
            + row
                .detail
                .iter()
                .map(|property| PART_WEIGHT + property.label.len() + property.value.len())
                .sum::<usize>()
    };
    table.id.len()
        + [&table.selected, &table.empty, &table.placeholder]
            .into_iter()
            .map(|text| text.as_ref().map_or(0, String::len))
            .sum::<usize>()
        + table
            .columns
            .iter()
            .map(|column| PART_WEIGHT + column.id.len() + column.title.len())
            .sum::<usize>()
        + table
            .actions
            .iter()
            .map(|action| PART_WEIGHT + action.id.len() + action.label.len())
            .sum::<usize>()
        + table.rows.iter().map(row).sum::<usize>()
}

/// The weight of a form ([`MAX_TEXT_BYTES`]): its texts, and [`PART_WEIGHT`] for each field
/// (those of list entries too), option, segment colour, list entry and value in an entry.
fn form_weight(form: &form::Form) -> usize {
    fn fields(fields: &[form::Field]) -> usize {
        fields.iter().map(field).sum()
    }
    fn options(options: &[(String, String)]) -> usize {
        options
            .iter()
            .map(|(value, label)| PART_WEIGHT + value.len() + label.len())
            .sum()
    }
    fn field(field: &form::Field) -> usize {
        PART_WEIGHT
            + field.id.len()
            + field.label.len()
            + field.hint.len()
            + value(&field.initial)
            + match &field.kind {
                form::Kind::Text { placeholder, .. } => placeholder.len(),
                form::Kind::Select { options: own } | form::Kind::Multi { options: own } => {
                    options(own)
                }
                form::Kind::Segment {
                    options: own,
                    colors,
                } => {
                    options(own)
                        + colors
                            .iter()
                            .map(|color| PART_WEIGHT + color.len())
                            .sum::<usize>()
                }
                form::Kind::List {
                    item, add_label, ..
                } => fields(item) + add_label.len(),
                form::Kind::Label
                | form::Kind::Number { .. }
                | form::Kind::Switch
                | form::Kind::Date(_) => 0,
            }
    }
    /// A value's own bytes (the value itself is part of its field or entry).
    fn value(own: &form::Value) -> usize {
        match own {
            form::Value::Text(text) => text.len(),
            form::Value::Multi(flags) => flags.len(),
            form::Value::List(entries) => entries
                .iter()
                .map(|entry| {
                    PART_WEIGHT
                        + entry
                            .values
                            .iter()
                            .map(|own| PART_WEIGHT + value(own))
                            .sum::<usize>()
                })
                .sum(),
            form::Value::None | form::Value::Switch(_) | form::Value::Select(_) => 0,
        }
    }
    form.id.len()
        + form.title.len()
        + form.submit.as_ref().map_or(0, String::len)
        + form.cancel.as_ref().map_or(0, String::len)
        + fields(&form.fields)
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

/// The children of a container node; none for the others (list items are not children).
fn child_nodes(node: &Node) -> &[Node] {
    match &node.kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => &stack.children,
        Kind::Grid { children, .. } | Kind::Section { children, .. } => children,
        Kind::Scroll(child) => std::slice::from_ref(child.as_ref()),
        _ => &[],
    }
}

fn child_nodes_mut(node: &mut Node) -> &mut [Node] {
    match &mut node.kind {
        Kind::Row { stack, .. } | Kind::Column(stack) => &mut stack.children,
        Kind::Grid { children, .. } | Kind::Section { children, .. } => children,
        Kind::Scroll(child) => std::slice::from_mut(child.as_mut()),
        _ => &mut [],
    }
}

fn find<'a>(node: &'a Node, id: &str) -> Option<&'a Node> {
    if node.id.as_deref() == Some(id) {
        return Some(node);
    }
    child_nodes(node).iter().find_map(|child| find(child, id))
}

/// How many levels a node reaches below itself (a list item's nodes are one below the list).
fn height(node: &Node) -> usize {
    fn deepest<'a>(nodes: impl Iterator<Item = &'a Node>) -> usize {
        nodes.map(|node| 1 + height(node)).max().unwrap_or(0)
    }
    match &node.kind {
        Kind::List(list) => deepest(
            list.items
                .iter()
                .flat_map(|item| std::iter::once(&item.node).chain(&item.expand)),
        ),
        _ => deepest(child_nodes(node).iter()),
    }
}

/// Where a node is: its position among its parent's children on each level below the root.
type Place = Vec<usize>;

/// Where the nodes with an id outside list items are in the tree [`apply`] works on, so that
/// an operation finds its node without a walk through the tree. While the operations run, an
/// id may stand at more than one place (a later operation may take one away; [`check`] refuses
/// what is left at the end); the first in tree order counts, as in [`find`].
#[derive(Default)]
struct Places(HashMap<String, Vec<Place>>);

impl Places {
    fn of(root: &Node) -> Places {
        let mut places = Places::default();
        places.add(root, &mut Vec::new());
        places
    }

    /// Notes the ids of `node` (at `place`) and of the nodes below it.
    fn add(&mut self, node: &Node, place: &mut Place) {
        if let Some(id) = &node.id {
            self.0.entry(id.clone()).or_default().push(place.clone());
        }
        for (at, child) in child_nodes(node).iter().enumerate() {
            place.push(at);
            self.add(child, place);
            place.pop();
        }
    }

    /// Forgets the ids of `node` (at `place`) and of the nodes below it.
    fn forget(&mut self, node: &Node, place: &mut Place) {
        if let Some(id) = &node.id {
            if let Some(places) = self.0.get_mut(id.as_str()) {
                places.retain(|known| known != place);
                if places.is_empty() {
                    self.0.remove(id.as_str());
                }
            }
        }
        for (at, child) in child_nodes(node).iter().enumerate() {
            place.push(at);
            self.forget(child, place);
            place.pop();
        }
    }

    /// The place of the first node with the id `id` in tree order (the smallest place: a
    /// node comes before the nodes below it and after those of its earlier siblings).
    fn first(&self, id: &str) -> Option<Place> {
        self.0.get(id)?.iter().min().cloned()
    }
}

fn node_at_mut<'a>(root: &'a mut Node, place: &[usize]) -> Option<&'a mut Node> {
    place
        .iter()
        .try_fold(root, |node, &at| child_nodes_mut(node).get_mut(at))
}

#[cfg(test)]
thread_local! {
    /// How often a list was gone through whole by [`apply`] (tests count it).
    static LIST_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Sets the position of every item in [`List::index`] after the items moved (the index holds
/// exactly the keys of the items).
fn reposition(list: &mut List) {
    #[cfg(test)]
    LIST_PASSES.with(|passes| passes.set(passes.get() + 1));
    for (at, item) in list.items.iter().enumerate() {
        if let Some(position) = list.index.get_mut(&item.key) {
            *position = at;
        }
    }
}

/// Drops the items list operations took out (they have an empty key, which a real one never
/// is) and puts each touched list's index right: once per list and update, not per operation.
fn compact(node: &mut Node) {
    if let Kind::List(list) = &mut node.kind {
        if list.items.len() != list.index.len() {
            list.items.retain(|item| !item.key.is_empty());
            reposition(list);
        }
        return;
    }
    for child in child_nodes_mut(node) {
        compact(child);
    }
}

/// Applies `patches` to `layout`, all or nothing: on an error the layout stays as it was. The
/// tree rules and limits are checked again afterwards. The error is the place and the problem
/// (`… (at update[1].list)`), as in [`OutputError::Invalid`].
///
/// It runs on the GUI thread, so an operation costs about its own size, not the size of the
/// tree or list it changes: nodes are found through [`Places`], removed items are only marked,
/// and each touched list is compacted once at the end. The tree is cloned and checked once
/// per update, and no operation lets it nest deeper than [`MAX_DEPTH`].
#[allow(dead_code, reason = "P30: the layout view applies updates")]
pub fn apply(layout: &mut Layout, patches: Vec<Patch>) -> Result<(), String> {
    let root = At::root("update");
    if patches.len() > MAX_UPDATES {
        return Err(detail(fail(
            &root,
            tr("an update has at most 1000 operations"),
        )));
    }
    let mut work = layout.clone();
    let mut places = Places::of(&work.root);
    for (index, patch) in patches.into_iter().enumerate() {
        patch_one(&mut work, &mut places, patch, &root.index(index)).map_err(detail)?;
    }
    compact(&mut work.root);
    check(&work).map_err(|problem| detail(fail(&root, problem)))?;
    *layout = work;
    Ok(())
}

fn too_deep(at: &At<'_>) -> OutputError {
    fail(at, tr("the layout nests deeper than 24 levels"))
}

fn patch_one(
    layout: &mut Layout,
    places: &mut Places,
    patch: Patch,
    at: &At<'_>,
) -> Result<(), OutputError> {
    match patch {
        Patch::Replace(node) => {
            let at = at.key("replace");
            let Some(id) = node.id.as_deref() else {
                return Err(ui::bad(&at.key("id"), "the element needs an id"));
            };
            let missing = || fail(&at.key("id"), tr("no node outside list items has this id"));
            let mut place = places.first(id).ok_or_else(missing)?;
            // Refused here, not only by the check at the end: replaces into replaces could
            // otherwise build a tree thousands of levels deep on the way.
            if place.len() + height(&node) >= MAX_DEPTH {
                return Err(too_deep(&at));
            }
            let target = node_at_mut(&mut layout.root, &place).ok_or_else(missing)?;
            places.forget(target, &mut place);
            places.add(&node, &mut place);
            *target = node;
        }
        Patch::List {
            id,
            upsert,
            remove,
            order,
        } => {
            let place = places.first(&id);
            let depth = place.as_ref().map_or(0, Vec::len);
            let list = match place.and_then(|place| node_at_mut(&mut layout.root, &place)) {
                Some(Node {
                    kind: Kind::List(list),
                    ..
                }) => list,
                _ => return Err(fail(&at.key("list"), tr("no list has this id"))),
            };
            // A removed item keeps its slot with an empty key until `compact`; unknown keys
            // are ignored.
            for key in &remove {
                if let Some(item) = list
                    .index
                    .remove(key.as_str())
                    .and_then(|position| list.items.get_mut(position))
                {
                    item.key = String::new();
                }
            }
            for (index, mut item) in upsert.into_iter().enumerate() {
                let below = std::iter::once(&item.node)
                    .chain(&item.expand)
                    .map(height)
                    .max()
                    .unwrap_or(0);
                if depth + 1 + below >= MAX_DEPTH {
                    return Err(too_deep(&at.key("upsert").index(index)));
                }
                match list
                    .index
                    .get(&item.key)
                    .and_then(|&position| list.items.get_mut(position))
                {
                    Some(old) => {
                        if item.open.is_none() {
                            item.open = old.open;
                        }
                        *old = item;
                    }
                    None => {
                        list.index.insert(item.key.clone(), list.items.len());
                        list.items.push(item);
                    }
                }
            }
            if let Some(order) = order {
                let at = at.key("order");
                let wrong = || fail(&at, tr("order names every key of the list exactly once"));
                // The index holds exactly the keys of the items not removed.
                if order.len() != list.index.len() {
                    return Err(wrong());
                }
                let mut slots: Vec<Option<Item>> = std::mem::take(&mut list.items)
                    .into_iter()
                    .map(Some)
                    .collect();
                let mut items = Vec::with_capacity(order.len());
                for key in &order {
                    let item = list
                        .index
                        .get(key)
                        .and_then(|&position| slots.get_mut(position))
                        .and_then(Option::take)
                        .ok_or_else(wrong)?;
                    items.push(item);
                }
                list.items = items;
                reposition(list);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
