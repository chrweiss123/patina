// SPDX-License-Identifier: MIT OR Apache-2.0
//! Free layout for sidebars (plugin API 5, Patina 2.3.1): instead of the element list of API 3
//! and 4 ([`crate::panel`]) a sidebar answer may carry a tree of [`Node`]s
//! ([`Response::layout`](crate::Response::layout)) or updates to the tree it sent before
//! ([`Response::update`](crate::Response::update)). Rows, columns and grids place texts, badges,
//! chips, tiles, buttons, inputs and keyed lists; Patina draws them in its own style, keeps what
//! is the user's (typed text, open items, the scroll position) by id and key, and sends what the
//! user does as a [`PanelEvent`](crate::panel::PanelEvent) (`Click`, `Remove`, `Change`,
//! `Toggle`). Plain text only, colours and icons by name.
//!
//! The builder methods take the node and give it back, so a tree reads like the sidebar:
//!
//! ```
//! use patina_plugin_sdk::layout::{Item, List, Node, Span, Update, Width};
//! use patina_plugin_sdk::panel::Color;
//! use patina_plugin_sdk::Response;
//!
//! let row = Node::row([
//!     Node::badge("4 · Critical", Color::Danger).width(Width::Px(96.0)),
//!     Node::spans([Span::new("db-01").bold(), Span::new(" disk").dim()]).width(Width::Fill),
//!     Node::since(1_767_225_600).dim(),
//! ]);
//! let details = Node::row([Node::button("connect", "Connect").primary()]);
//! let list = List::new("alarms").item(Item::new("a-17", row).expand(details));
//! let answer = Response::layout(Node::column([Node::text("Alarms").bold(), list.into()]));
//! assert!(serde_json::to_string(&answer).unwrap().contains(r#""type":"list""#));
//!
//! // Later: only what changed.
//! let update = Response::update(vec![Update::list("alarms").remove(["a-17"])]);
//! assert_eq!(serde_json::to_value(&update).unwrap()["update"][0]["remove"][0], "a-17");
//! ```
//!
//! A method that does not fit the node's type (`.bold()` on a button, `.placeholder()` on a
//! text) leaves the node as it is. Values out of range are clamped where the contract has a
//! range; Patina checks everything again and refuses a tree that breaks a rule, naming the place.
//! The chapter "Layout" of the plugin book describes every key.

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

use crate::panel::{ButtonStyle, Color, Look, Table, Variant};

/// The icons a layout may name besides the header icons of [`crate::display::ICONS`].
pub const ICONS: [&str; 10] = [
    "refresh",
    "close",
    "plus",
    "filter",
    "chevron-down",
    "chevron-right",
    "link",
    "user",
    "terminal",
    "copy",
];

/// Left out of the JSON: Patina takes the default.
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn not(value: &bool) -> bool {
    !*value
}

/// A pixel size: a whole number as an integer, never NaN, 0 to 4096.
fn pixels(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 4096.0)
    }
}

fn serialize_pixels<S: Serializer>(value: f32, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 {
        serializer.serialize_u64(value as u64)
    } else {
        serializer.serialize_f64(f64::from(value))
    }
}

fn serialize_some_pixels<S: Serializer>(
    value: &Option<f32>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => serialize_pixels(*value, serializer),
        None => serializer.serialize_none(),
    }
}

/// How wide (or high) a node is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Width {
    /// All the room left (`"fill"`).
    Fill,
    /// A share of the room left, 1 to 12 (`{"fill": n}`), like a column's share.
    FillPortion(u16),
    /// As large as the content (`"content"`).
    Content,
    /// Logical pixels, 0 to 4096.
    Px(f32),
}

// Pixel sizes are never NaN: the builder methods clamp them.
impl Eq for Width {}

impl Serialize for Width {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Width::Fill => serializer.serialize_str("fill"),
            Width::Content => serializer.serialize_str("content"),
            Width::FillPortion(share) => {
                let mut map = BTreeMap::new();
                map.insert("fill", share.clamp(1, 12));
                map.serialize(serializer)
            }
            Width::Px(value) => serialize_pixels(pixels(value), serializer),
        }
    }
}

/// The sizes of a node; every one left out takes the node type's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Size {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<Width>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<Width>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_some_pixels"
    )]
    pub min_width: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_some_pixels"
    )]
    pub max_width: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_some_pixels"
    )]
    pub min_height: Option<f32>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_some_pixels"
    )]
    pub max_height: Option<f32>,
}

// The builder methods clamp the pixel sizes, so they are never NaN.
impl Eq for Size {}

/// Alignment across a row or column (or of a text).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Start,
    Center,
    End,
}

/// The look of a container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Frame {
    #[default]
    None,
    /// Rounded, a raised background and a thin border, like Patina's cards.
    Card,
    /// Rounded, a slightly darker background, no border.
    Inset,
}

/// Room inside a container, 0 to 64 logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Padding {
    /// The same on every side.
    All(u16),
    /// `[vertical, horizontal]`.
    Axes([u16; 2]),
}

/// How a text that does not fit is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Wrap {
    /// Onto further lines at word borders (the default).
    Word,
    /// One line, cut at the end.
    None,
    /// One line, cut with "…".
    Ellipsis,
}

/// How large an icon is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IconSize {
    Small,
    Normal,
    Large,
}

/// The style of a text, a span or a `since`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Style {
    #[serde(skip_serializing_if = "not")]
    pub bold: bool,
    #[serde(skip_serializing_if = "not")]
    pub dim: bool,
    #[serde(skip_serializing_if = "not")]
    pub mono: bool,
    #[serde(skip_serializing_if = "not")]
    pub small: bool,
    #[serde(skip_serializing_if = "not")]
    pub large: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
}

/// A piece of a text in one style ([`Node::spans`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Span {
    pub text: String,
    #[serde(flatten)]
    pub style: Style,
}

impl Span {
    pub fn new(text: &str) -> Self {
        Span {
            text: text.to_owned(),
            style: Style::default(),
        }
    }

    pub fn bold(mut self) -> Self {
        self.style.bold = true;
        self
    }

    pub fn dim(mut self) -> Self {
        self.style.dim = true;
        self
    }

    pub fn mono(mut self) -> Self {
        self.style.mono = true;
        self
    }

    pub fn small(mut self) -> Self {
        self.style.small = true;
        self
    }

    pub fn large(mut self) -> Self {
        self.style.large = true;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.style.color = color;
        self
    }
}

/// A text: one string, or up to 64 spans in their own styles.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Text {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    /// The style of `text` (each span has its own).
    #[serde(flatten)]
    pub style: Style,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<Wrap>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

impl Text {
    /// A text of spans, each in its own style (as a node: `.into()` or [`Node::spans`]).
    pub fn spans(spans: impl IntoIterator<Item = Span>) -> Self {
        Text {
            spans: spans.into_iter().collect(),
            ..Text::default()
        }
    }
}

impl From<Text> for Node {
    fn from(text: Text) -> Self {
        Node::new(Kind::Text(text))
    }
}

/// An option of a select, multi or segment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    /// 1 to 512 bytes, unique among the options.
    pub value: String,
    pub label: String,
    /// A dot before the label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl Choice {
    pub fn new(value: &str, label: &str) -> Self {
        Choice {
            value: value.to_owned(),
            label: label.to_owned(),
            color: None,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

/// The state of an option of a tri-state multi.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tri {
    On,
    Off,
}

/// The value of a multi: the chosen options, or (tri-state) each option on or off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum MultiValue {
    Set(Vec<String>),
    /// Options left out are neutral.
    Tri(BTreeMap<String, Tri>),
}

/// One item of a keyed list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    /// 1 to 512 bytes, unique in the list: the events and updates name the item by it.
    pub key: String,
    /// What the item shows.
    pub node: Node,
    /// Shown below `node` while the item is open; a click on the item opens and closes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expand: Option<Node>,
    /// Open at first (afterwards the user's choice stays while the key stays).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    /// A coloured stripe at the item's start.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

impl Item {
    pub fn new(key: &str, node: Node) -> Self {
        Item {
            key: key.to_owned(),
            node,
            expand: None,
            open: None,
            color: None,
        }
    }

    /// Shown below the item while it is open.
    pub fn expand(mut self, node: Node) -> Self {
        self.expand = Some(node);
        self
    }

    /// Open (`true`) or closed at first.
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

/// A keyed list: Patina builds only the items in view, so many thousand items are fine, and
/// keeps the scroll position and open items while the list's id stays. Make it a node with
/// `.into()` (or [`Node::list`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct List {
    /// The node's id (written as the node's `id`).
    #[serde(skip)]
    pub id: String,
    pub items: Vec<Item>,
    /// The height of a closed item, 24 to 400 (default 56).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_height: Option<u16>,
    /// Between items, 0 to 64 (default 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing: Option<u16>,
    /// Shown while the list has no items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    /// Opening and closing an item comes back as [`PanelEvent::Toggle`](crate::panel::PanelEvent).
    #[serde(skip_serializing_if = "not")]
    pub toggle_events: bool,
}

impl List {
    pub fn new(id: &str) -> Self {
        List {
            id: id.to_owned(),
            items: Vec::new(),
            item_height: None,
            spacing: None,
            empty: None,
            toggle_events: false,
        }
    }

    pub fn item(mut self, item: Item) -> Self {
        self.items.push(item);
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = Item>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn item_height(mut self, height: u16) -> Self {
        self.item_height = Some(height.clamp(24, 400));
        self
    }

    pub fn spacing(mut self, spacing: u16) -> Self {
        self.spacing = Some(spacing.min(64));
        self
    }

    pub fn empty(mut self, text: &str) -> Self {
        self.empty = Some(text.to_owned());
        self
    }

    pub fn toggle_events(mut self) -> Self {
        self.toggle_events = true;
        self
    }
}

impl From<List> for Node {
    fn from(list: List) -> Self {
        let id = list.id.clone();
        Node::new(Kind::List(list)).id(&id)
    }
}

/// What a node is: the `type` and its keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    /// Children side by side.
    Row {
        children: Vec<Node>,
        #[serde(skip_serializing_if = "Option::is_none")]
        spacing: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        padding: Option<Padding>,
        /// Vertical (default `center`).
        #[serde(skip_serializing_if = "Option::is_none")]
        align: Option<Align>,
        /// Children flow onto further lines when the room runs out.
        #[serde(skip_serializing_if = "not")]
        wrap: bool,
        #[serde(skip_serializing_if = "is_default")]
        frame: Frame,
    },
    /// Children one below the other.
    Column {
        children: Vec<Node>,
        #[serde(skip_serializing_if = "Option::is_none")]
        spacing: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        padding: Option<Padding>,
        /// Horizontal (default `start`).
        #[serde(skip_serializing_if = "Option::is_none")]
        align: Option<Align>,
        #[serde(skip_serializing_if = "is_default")]
        frame: Frame,
    },
    /// Cells row by row.
    Grid {
        children: Vec<Node>,
        /// 1 to 12 (default 2).
        #[serde(skip_serializing_if = "Option::is_none")]
        columns: Option<u16>,
        /// Fewer columns when the room is narrower (40 to 1200).
        #[serde(skip_serializing_if = "Option::is_none")]
        min_column_width: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        spacing: Option<u16>,
        #[serde(skip_serializing_if = "is_default")]
        frame: Frame,
    },
    /// One child, scrolled vertically.
    Scroll {
        child: Box<Node>,
    },
    /// Children below a title; collapsible ones need an id.
    Section {
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        children: Vec<Node>,
        #[serde(skip_serializing_if = "not")]
        collapsible: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        open: Option<bool>,
        #[serde(skip_serializing_if = "not")]
        toggle_events: bool,
    },
    List(List),
    /// Empty room (`.width(Width::Fill)` pushes the rest aside).
    Spacer,
    /// A line across (in a row: a vertical line).
    Separator,
    Text(Text),
    Badge {
        text: String,
        #[serde(skip_serializing_if = "is_default")]
        color: Color,
    },
    /// A rounded label: a filter, a tag; `remove` on its ✕.
    Chip {
        label: String,
        #[serde(skip_serializing_if = "is_default")]
        color: Color,
        #[serde(skip_serializing_if = "not")]
        active: bool,
        #[serde(skip_serializing_if = "not")]
        dashed: bool,
        #[serde(skip_serializing_if = "not")]
        removable: bool,
    },
    /// A label with a dot and a large value below it.
    Tile {
        label: String,
        value: String,
        #[serde(skip_serializing_if = "is_default")]
        color: Color,
        #[serde(skip_serializing_if = "not")]
        active: bool,
        #[serde(skip_serializing_if = "not")]
        dim: bool,
    },
    Icon {
        name: String,
        #[serde(skip_serializing_if = "is_default")]
        color: Color,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<IconSize>,
    },
    Button {
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(skip_serializing_if = "is_default")]
        style: ButtonStyle,
        #[serde(flatten)]
        look: Look,
    },
    /// The age of a moment, counted up by Patina ("12 s", "3 min", "1 h", "2 d").
    Since {
        at: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        prefix: Option<String>,
        #[serde(flatten)]
        style: Style,
    },
    Input {
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        debounce_ms: Option<u32>,
    },
    Select {
        options: Vec<Choice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
    },
    /// A chip group: several options on at once (or tri-state).
    Multi {
        options: Vec<Choice>,
        value: MultiValue,
        #[serde(skip_serializing_if = "not")]
        tristate: bool,
    },
    Segment {
        options: Vec<Choice>,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    /// A table of API 4 ([`crate::panel::Table`]); not inside list items.
    Table(Table),
    /// A form ([`crate::form`]) as its JSON; not inside list items.
    #[serde(untagged)]
    Form(serde_json::Value),
}

/// One node of a layout tree: what it is, its id and its size.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Node {
    #[serde(flatten)]
    pub kind: Kind,
    /// 1 to 64 bytes of `A-Za-z0-9-_.:`; needed by nodes that send events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(flatten)]
    pub size: Size,
}

fn nodes(children: impl IntoIterator<Item = Node>) -> Vec<Node> {
    children.into_iter().collect()
}

impl Node {
    /// A node of this kind, without id or sizes.
    pub fn new(kind: Kind) -> Self {
        Node {
            kind,
            id: None,
            size: Size::default(),
        }
    }

    /// Children side by side.
    pub fn row(children: impl IntoIterator<Item = Node>) -> Self {
        Node::new(Kind::Row {
            children: nodes(children),
            spacing: None,
            padding: None,
            align: None,
            wrap: false,
            frame: Frame::None,
        })
    }

    /// Children one below the other.
    pub fn column(children: impl IntoIterator<Item = Node>) -> Self {
        Node::new(Kind::Column {
            children: nodes(children),
            spacing: None,
            padding: None,
            align: None,
            frame: Frame::None,
        })
    }

    /// Cells row by row in `columns` columns (1 to 12).
    pub fn grid(columns: u16, children: impl IntoIterator<Item = Node>) -> Self {
        Node::new(Kind::Grid {
            children: nodes(children),
            columns: Some(columns.clamp(1, 12)),
            min_column_width: None,
            spacing: None,
            frame: Frame::None,
        })
    }

    /// One child, scrolled vertically.
    pub fn scroll(child: Node) -> Self {
        Node::new(Kind::Scroll {
            child: Box::new(child),
        })
    }

    /// Children below a title (`""`: none).
    pub fn section(title: &str, children: impl IntoIterator<Item = Node>) -> Self {
        Node::new(Kind::Section {
            title: (!title.is_empty()).then(|| title.to_owned()),
            children: nodes(children),
            collapsible: false,
            open: None,
            toggle_events: false,
        })
    }

    /// A keyed list (the same as `list.into()`).
    pub fn list(list: List) -> Self {
        list.into()
    }

    /// Empty room; `Node::spacer().width(Width::Fill)` pushes what follows to the end.
    pub fn spacer() -> Self {
        Node::new(Kind::Spacer)
    }

    pub fn separator() -> Self {
        Node::new(Kind::Separator)
    }

    pub fn text(text: &str) -> Self {
        Node::new(Kind::Text(Text {
            text: Some(text.to_owned()),
            ..Text::default()
        }))
    }

    /// A text of spans, each in its own style.
    pub fn spans(spans: impl IntoIterator<Item = Span>) -> Self {
        Text::spans(spans).into()
    }

    pub fn badge(text: &str, color: Color) -> Self {
        Node::new(Kind::Badge {
            text: text.to_owned(),
            color,
        })
    }

    pub fn chip(label: &str) -> Self {
        Node::new(Kind::Chip {
            label: label.to_owned(),
            color: Color::Default,
            active: false,
            dashed: false,
            removable: false,
        })
    }

    pub fn tile(label: &str, value: &str, color: Color) -> Self {
        Node::new(Kind::Tile {
            label: label.to_owned(),
            value: value.to_owned(),
            color,
            active: false,
            dim: false,
        })
    }

    /// An icon of [`crate::display::ICONS`] or [`ICONS`].
    pub fn icon(name: &str) -> Self {
        Node::new(Kind::Icon {
            name: name.to_owned(),
            color: Color::Default,
            size: None,
        })
    }

    /// A button; a click comes back as `PanelEvent::Click` with `id`.
    pub fn button(id: &str, label: &str) -> Self {
        Node::new(Kind::Button {
            label: Some(label.to_owned()),
            icon: None,
            style: ButtonStyle::Secondary,
            look: Look::default(),
        })
        .id(id)
    }

    /// A button with only an icon (a square one).
    pub fn icon_button(id: &str, icon: &str) -> Self {
        Node::new(Kind::Button {
            label: None,
            icon: Some(icon.to_owned()),
            style: ButtonStyle::Secondary,
            look: Look::default(),
        })
        .id(id)
    }

    /// The age of the moment `unix` (Unix seconds), counted up by Patina.
    pub fn since(unix: i64) -> Self {
        Node::new(Kind::Since {
            at: unix,
            prefix: None,
            style: Style::default(),
        })
    }

    /// A text field; what the user types comes back as `PanelEvent::Change` after a pause.
    pub fn input(id: &str) -> Self {
        Node::new(Kind::Input {
            value: None,
            placeholder: None,
            icon: None,
            debounce_ms: None,
        })
        .id(id)
    }

    /// A drop-down of `options`.
    pub fn select(id: &str, options: impl IntoIterator<Item = Choice>) -> Self {
        Node::new(Kind::Select {
            options: options.into_iter().collect(),
            value: None,
            placeholder: None,
        })
        .id(id)
    }

    /// A chip group of `options`, several on at once.
    pub fn multi(id: &str, options: impl IntoIterator<Item = Choice>) -> Self {
        Node::new(Kind::Multi {
            options: options.into_iter().collect(),
            value: MultiValue::Set(Vec::new()),
            tristate: false,
        })
        .id(id)
    }

    /// One of 2 to 12 `options`, side by side.
    pub fn segment(id: &str, options: impl IntoIterator<Item = Choice>) -> Self {
        Node::new(Kind::Segment {
            options: options.into_iter().collect(),
            value: None,
        })
        .id(id)
    }

    /// A table of API 4.
    pub fn table(table: Table) -> Self {
        Node::new(Kind::Table(table))
    }

    /// A form (its id is the form's).
    pub fn form(form: &crate::form::Form) -> Self {
        Node::new(Kind::Form(form.json()))
    }

    // Common keys.

    pub fn id(mut self, id: &str) -> Self {
        self.id = Some(id.to_owned());
        self
    }

    pub fn width(mut self, width: Width) -> Self {
        self.size.width = Some(width);
        self
    }

    pub fn height(mut self, height: Width) -> Self {
        self.size.height = Some(height);
        self
    }

    pub fn min_width(mut self, px: f32) -> Self {
        self.size.min_width = Some(pixels(px));
        self
    }

    pub fn max_width(mut self, px: f32) -> Self {
        self.size.max_width = Some(pixels(px));
        self
    }

    pub fn min_height(mut self, px: f32) -> Self {
        self.size.min_height = Some(pixels(px));
        self
    }

    pub fn max_height(mut self, px: f32) -> Self {
        self.size.max_height = Some(pixels(px));
        self
    }

    // Containers.

    /// Between the children (row, column, grid), 0 to 64.
    pub fn spacing(mut self, px: u16) -> Self {
        match &mut self.kind {
            Kind::Row { spacing, .. }
            | Kind::Column { spacing, .. }
            | Kind::Grid { spacing, .. } => *spacing = Some(px.min(64)),
            Kind::List(list) => list.spacing = Some(px.min(64)),
            _ => {}
        }
        self
    }

    /// Room inside a row or column on every side, 0 to 64.
    pub fn padding(mut self, px: u16) -> Self {
        self.set_padding(Padding::All(px.min(64)));
        self
    }

    /// Room inside a row or column: above and below, left and right.
    pub fn padding_axes(mut self, vertical: u16, horizontal: u16) -> Self {
        self.set_padding(Padding::Axes([vertical.min(64), horizontal.min(64)]));
        self
    }

    fn set_padding(&mut self, value: Padding) {
        if let Kind::Row { padding, .. } | Kind::Column { padding, .. } = &mut self.kind {
            *padding = Some(value);
        }
    }

    /// Across a row (vertical) or column (horizontal), or of a text.
    pub fn align(mut self, value: Align) -> Self {
        match &mut self.kind {
            Kind::Row { align, .. } | Kind::Column { align, .. } => *align = Some(value),
            Kind::Text(text) => text.align = Some(value),
            _ => {}
        }
        self
    }

    /// A row's children flow onto further lines; a text is cut ([`Wrap`]).
    pub fn wrap(mut self) -> Self {
        if let Kind::Row { wrap, .. } = &mut self.kind {
            *wrap = true;
        }
        self
    }

    /// How a text that does not fit is shown.
    pub fn text_wrap(mut self, value: Wrap) -> Self {
        if let Kind::Text(text) = &mut self.kind {
            text.wrap = Some(value);
        }
        self
    }

    /// One line, cut with "…".
    pub fn ellipsis(self) -> Self {
        self.text_wrap(Wrap::Ellipsis)
    }

    /// At most `lines` lines (1 to 100), the last cut with "…".
    pub fn max_lines(mut self, lines: u16) -> Self {
        if let Kind::Text(text) = &mut self.kind {
            text.max_lines = Some(lines.clamp(1, 100));
        }
        self
    }

    /// The look of a row, column or grid.
    pub fn frame(mut self, value: Frame) -> Self {
        match &mut self.kind {
            Kind::Row { frame, .. } | Kind::Column { frame, .. } | Kind::Grid { frame, .. } => {
                *frame = value;
            }
            _ => {}
        }
        self
    }

    /// Fewer grid columns when the room is narrower than this per column (40 to 1200).
    pub fn min_column_width(mut self, px: u16) -> Self {
        if let Kind::Grid {
            min_column_width, ..
        } = &mut self.kind
        {
            *min_column_width = Some(px.clamp(40, 1200));
        }
        self
    }

    /// A section the user can open and close (give it an id).
    pub fn collapsible(mut self) -> Self {
        if let Kind::Section { collapsible, .. } = &mut self.kind {
            *collapsible = true;
        }
        self
    }

    /// A collapsible section closed at first.
    pub fn closed(mut self) -> Self {
        if let Kind::Section { open, .. } = &mut self.kind {
            *open = Some(false);
        }
        self
    }

    /// Opening and closing comes back as `PanelEvent::Toggle` (sections and lists).
    pub fn toggle_events(mut self) -> Self {
        match &mut self.kind {
            Kind::Section { toggle_events, .. } => *toggle_events = true,
            Kind::List(list) => list.toggle_events = true,
            _ => {}
        }
        self
    }

    // Text styles (text, since; `dim` dims a tile too).

    fn style(&mut self) -> Option<&mut Style> {
        match &mut self.kind {
            Kind::Text(text) => Some(&mut text.style),
            Kind::Since { style, .. } => Some(style),
            _ => None,
        }
    }

    pub fn bold(mut self) -> Self {
        if let Some(style) = self.style() {
            style.bold = true;
        }
        self
    }

    /// A dimmed text, or a dimmed tile.
    pub fn dim(mut self) -> Self {
        if let Kind::Tile { dim, .. } = &mut self.kind {
            *dim = true;
        } else if let Some(style) = self.style() {
            style.dim = true;
        }
        self
    }

    /// A monospaced text (not for a `since`).
    pub fn mono(mut self) -> Self {
        if let Kind::Text(text) = &mut self.kind {
            text.style.mono = true;
        }
        self
    }

    pub fn small(mut self) -> Self {
        if let Some(style) = self.style() {
            style.small = true;
        }
        self
    }

    /// A large text (not for a `since`).
    pub fn large(mut self) -> Self {
        if let Kind::Text(text) = &mut self.kind {
            text.style.large = true;
        }
        self
    }

    /// The colour of a text, since, badge, chip, tile, icon or button.
    pub fn color(mut self, value: Color) -> Self {
        match &mut self.kind {
            Kind::Text(Text { style, .. }) | Kind::Since { style, .. } => style.color = value,
            Kind::Badge { color, .. }
            | Kind::Chip { color, .. }
            | Kind::Tile { color, .. }
            | Kind::Icon { color, .. } => *color = value,
            Kind::Button { look, .. } => look.color = Some(value),
            _ => {}
        }
        self
    }

    /// A text before the age of a `since` ("updated ").
    pub fn prefix(mut self, text: &str) -> Self {
        if let Kind::Since { prefix, .. } = &mut self.kind {
            *prefix = Some(text.to_owned());
        }
        self
    }

    // Chips, tiles, buttons, icons.

    /// A filled chip, a highlighted tile.
    pub fn active(mut self) -> Self {
        if let Kind::Chip { active, .. } | Kind::Tile { active, .. } = &mut self.kind {
            *active = true;
        }
        self
    }

    /// A chip with a dashed border (an "add" chip).
    pub fn dashed(mut self) -> Self {
        if let Kind::Chip { dashed, .. } = &mut self.kind {
            *dashed = true;
        }
        self
    }

    /// A chip with a ✕: a click on it comes back as `PanelEvent::Remove` (give it an id).
    pub fn removable(mut self) -> Self {
        if let Kind::Chip { removable, .. } = &mut self.kind {
            *removable = true;
        }
        self
    }

    fn button_style(mut self, value: ButtonStyle) -> Self {
        if let Kind::Button { style, .. } = &mut self.kind {
            *style = value;
        }
        self
    }

    pub fn primary(self) -> Self {
        self.button_style(ButtonStyle::Primary)
    }

    pub fn danger(self) -> Self {
        self.button_style(ButtonStyle::Danger)
    }

    /// How a button is filled.
    pub fn variant(mut self, value: Variant) -> Self {
        if let Kind::Button { look, .. } = &mut self.kind {
            look.variant = value;
        }
        self
    }

    /// A dimmed button; a click does nothing.
    pub fn disabled(mut self) -> Self {
        if let Kind::Button { look, .. } = &mut self.kind {
            look.disabled = true;
        }
        self
    }

    /// The icon of a button or input, the size of an icon.
    pub fn icon_name(mut self, name: &str) -> Self {
        match &mut self.kind {
            Kind::Button { icon, .. } | Kind::Input { icon, .. } => *icon = Some(name.to_owned()),
            Kind::Icon { name: own, .. } => *own = name.to_owned(),
            _ => {}
        }
        self
    }

    pub fn icon_size(mut self, value: IconSize) -> Self {
        if let Kind::Icon { size, .. } = &mut self.kind {
            *size = Some(value);
        }
        self
    }

    // Inputs.

    /// The text of an input while it is empty, of a select without a value.
    pub fn placeholder(mut self, text: &str) -> Self {
        if let Kind::Input { placeholder, .. } | Kind::Select { placeholder, .. } = &mut self.kind {
            *placeholder = Some(text.to_owned());
        }
        self
    }

    /// The value of an input, select or segment (an input keeps what the user typed until the
    /// plugin sends a different value).
    pub fn value(mut self, text: &str) -> Self {
        match &mut self.kind {
            Kind::Input { value, .. }
            | Kind::Select { value, .. }
            | Kind::Segment { value, .. } => *value = Some(text.to_owned()),
            _ => {}
        }
        self
    }

    /// The options of a multi that are on.
    pub fn values<S: Into<String>>(mut self, chosen: impl IntoIterator<Item = S>) -> Self {
        if let Kind::Multi {
            value, tristate, ..
        } = &mut self.kind
        {
            *value = MultiValue::Set(chosen.into_iter().map(Into::into).collect());
            *tristate = false;
        }
        self
    }

    /// A tri-state multi: each named option on or off, the others neutral.
    pub fn tristate<S: Into<String>>(mut self, states: impl IntoIterator<Item = (S, Tri)>) -> Self {
        if let Kind::Multi {
            value, tristate, ..
        } = &mut self.kind
        {
            *value = MultiValue::Tri(states.into_iter().map(|(k, v)| (k.into(), v)).collect());
            *tristate = true;
        }
        self
    }

    /// The pause after typing before an input sends `change` (0 to 5000 ms, default 300).
    pub fn debounce_ms(mut self, ms: u32) -> Self {
        if let Kind::Input { debounce_ms, .. } = &mut self.kind {
            *debounce_ms = Some(ms.min(5000));
        }
        self
    }
}

/// The operations of a list update: `remove` first, then `upsert`, then `order`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ListUpdate {
    /// The list's id.
    pub list: String,
    /// New items (appended at the end) and changed ones (replaced in place, their open state
    /// kept unless the item sets `open`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub upsert: Vec<Item>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    /// The new order: every key of the list, each once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
}

/// One operation of [`Response::update`](crate::Response::update).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    /// Replaces the node with the same id (outside list items): `{"replace": node}`.
    Replace(Node),
    /// Changes the items of a list: `{"list": id, "upsert": […], "remove": […], "order": […]}`.
    List(ListUpdate),
}

impl Update {
    /// Replaces the node with `node`'s id.
    pub fn replace(node: Node) -> Self {
        Update::Replace(node)
    }

    /// Changes the items of the list `id`; add [`Update::upsert`], [`Update::remove`],
    /// [`Update::order`].
    pub fn list(id: &str) -> Self {
        Update::List(ListUpdate {
            list: id.to_owned(),
            ..ListUpdate::default()
        })
    }

    /// New or changed items of a list update (nothing for a replace).
    pub fn upsert(mut self, items: impl IntoIterator<Item = Item>) -> Self {
        if let Update::List(update) = &mut self {
            update.upsert.extend(items);
        }
        self
    }

    /// Keys to remove (nothing for a replace).
    pub fn remove<S: Into<String>>(mut self, keys: impl IntoIterator<Item = S>) -> Self {
        if let Update::List(update) = &mut self {
            update.remove.extend(keys.into_iter().map(Into::into));
        }
        self
    }

    /// The new order of all keys (nothing for a replace).
    pub fn order<S: Into<String>>(mut self, keys: impl IntoIterator<Item = S>) -> Self {
        if let Update::List(update) = &mut self {
            update.order = Some(keys.into_iter().map(Into::into).collect());
        }
        self
    }
}

impl Serialize for Update {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Replace<'a> {
            replace: &'a Node,
        }
        match self {
            Update::Replace(node) => Replace { replace: node }.serialize(serializer),
            Update::List(update) => update.serialize(serializer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{Column, PanelEvent};
    use serde_json::{json, Value};

    fn js(node: &Node) -> Value {
        serde_json::to_value(node).unwrap()
    }

    #[test]
    fn containers_read_as_the_contract_says() {
        let row = Node::row([Node::text("a"), Node::spacer().width(Width::Fill)])
            .wrap()
            .spacing(6)
            .padding_axes(4, 8)
            .align(Align::Start)
            .frame(Frame::Card)
            .id("head");
        assert_eq!(
            js(&row),
            json!({"type": "row", "id": "head", "wrap": true, "spacing": 6, "padding": [4, 8],
                   "align": "start", "frame": "card",
                   "children": [{"type": "text", "text": "a"}, {"type": "spacer", "width": "fill"}]})
        );
        // Defaults are left out.
        assert_eq!(
            js(&Node::column([]).padding(99)),
            json!({"type": "column", "children": [], "padding": 64})
        );
        assert_eq!(
            js(&Node::grid(40, [Node::separator()])
                .min_column_width(10)
                .frame(Frame::Inset)),
            json!({"type": "grid", "columns": 12, "min_column_width": 40, "frame": "inset",
                   "children": [{"type": "separator"}]})
        );
        assert_eq!(
            js(&Node::section("Details", [])
                .collapsible()
                .closed()
                .toggle_events()
                .id("s")),
            json!({"type": "section", "id": "s", "title": "Details", "children": [],
                   "collapsible": true, "open": false, "toggle_events": true})
        );
        assert_eq!(
            js(&Node::section("", [])),
            json!({"type": "section", "children": []})
        );
        assert_eq!(
            js(&Node::scroll(Node::text("x")).height(Width::Px(200.0))),
            json!({"type": "scroll", "child": {"type": "text", "text": "x"}, "height": 200})
        );
    }

    #[test]
    fn sizes_read_as_the_contract_says() {
        let node = Node::text("x")
            .width(Width::FillPortion(3))
            .height(Width::Content)
            .min_width(40.0)
            .max_width(9999.0)
            .min_height(f32::NAN)
            .max_height(12.5);
        assert_eq!(
            js(&node),
            json!({"type": "text", "text": "x", "width": {"fill": 3}, "height": "content",
                   "min_width": 40, "max_width": 4096, "min_height": 0, "max_height": 12.5})
        );
        assert_eq!(
            js(&Node::spacer().width(Width::FillPortion(0)))["width"],
            json!({"fill": 1})
        );
        assert_eq!(
            js(&Node::spacer().width(Width::Px(-3.0)))["width"],
            json!(0)
        );
    }

    #[test]
    fn leaves_read_as_the_contract_says() {
        assert_eq!(
            js(&Node::text("db-01")
                .bold()
                .dim()
                .mono()
                .small()
                .large()
                .color(Color::Danger)
                .ellipsis()
                .max_lines(500)
                .align(Align::End)),
            json!({"type": "text", "text": "db-01", "bold": true, "dim": true, "mono": true,
                   "small": true, "large": true, "color": "danger", "wrap": "ellipsis",
                   "max_lines": 100, "align": "end"})
        );
        assert_eq!(
            js(&Node::spans([
                Span::new("db-01").bold(),
                Span::new("disk").dim().small().color(Color::Info)
            ])),
            json!({"type": "text", "spans": [{"text": "db-01", "bold": true},
                   {"text": "disk", "dim": true, "small": true, "color": "info"}]})
        );
        assert_eq!(
            js(&Text::spans([Span::new("a").mono().large()]).into()),
            json!({"type": "text", "spans": [{"text": "a", "mono": true, "large": true}]})
        );
        assert_eq!(
            js(&Node::badge("6 · Critical", Color::Orange).id("b")),
            json!({"type": "badge", "text": "6 · Critical", "color": "orange", "id": "b"})
        );
        assert_eq!(
            js(&Node::chip("Severity ≥ 5").removable().id("f-sev")),
            json!({"type": "chip", "label": "Severity ≥ 5", "removable": true, "id": "f-sev"})
        );
        assert_eq!(
            js(&Node::chip("+ Filter")
                .dashed()
                .active()
                .color(Color::Accent)),
            json!({"type": "chip", "label": "+ Filter", "dashed": true, "active": true, "color": "accent"})
        );
        assert_eq!(
            js(&Node::tile("Info", "112", Color::Info).dim().active()),
            json!({"type": "tile", "label": "Info", "value": "112", "color": "info", "dim": true, "active": true})
        );
        assert_eq!(
            js(&Node::icon("bell")
                .color(Color::Warning)
                .icon_size(IconSize::Large)),
            json!({"type": "icon", "name": "bell", "color": "warning", "size": "large"})
        );
        assert_eq!(
            js(&Node::button("connect", "Connect").primary()),
            json!({"type": "button", "id": "connect", "label": "Connect", "style": "primary"})
        );
        assert_eq!(
            js(&Node::icon_button("refresh", "refresh")
                .variant(Variant::Ghost)
                .color(Color::Dim)
                .disabled()
                .danger()),
            json!({"type": "button", "id": "refresh", "icon": "refresh", "style": "danger",
                   "variant": "ghost", "color": "dim", "disabled": true})
        );
        assert_eq!(
            js(&Node::since(1_767_225_600)
                .prefix("updated ")
                .dim()
                .small()
                .mono()
                .large()),
            json!({"type": "since", "at": 1_767_225_600, "prefix": "updated ", "dim": true, "small": true})
        );
        assert_eq!(
            js(&Node::input("search")
                .placeholder("Search")
                .icon_name("search")
                .value("db")
                .debounce_ms(9000)),
            json!({"type": "input", "id": "search", "placeholder": "Search", "icon": "search",
                   "value": "db", "debounce_ms": 5000})
        );
        assert_eq!(js(&Node::input("q")), json!({"type": "input", "id": "q"}));
    }

    #[test]
    fn choices_read_as_the_contract_says() {
        let options = || {
            [
                Choice::new("a", "A").color(Color::Info),
                Choice::new("b", "B"),
            ]
        };
        assert_eq!(
            js(&Node::select("set", options()).value("b").placeholder("Set")),
            json!({"type": "select", "id": "set", "value": "b", "placeholder": "Set",
                   "options": [{"value": "a", "label": "A", "color": "info"}, {"value": "b", "label": "B"}]})
        );
        assert_eq!(
            js(&Node::segment("s", options()))["options"][1],
            json!({"value": "b", "label": "B"})
        );
        assert_eq!(
            js(&Node::multi("m", options()).values(["a"])),
            json!({"type": "multi", "id": "m", "value": ["a"],
                   "options": [{"value": "a", "label": "A", "color": "info"}, {"value": "b", "label": "B"}]})
        );
        assert_eq!(js(&Node::multi("m", options()))["value"], json!([]));
        let tri = js(&Node::multi("m", options()).tristate([("a", Tri::On), ("b", Tri::Off)]));
        assert_eq!(
            (&tri["value"], &tri["tristate"]),
            (&json!({"a": "on", "b": "off"}), &json!(true))
        );
    }

    #[test]
    fn lists_tables_and_forms_read_as_the_contract_says() {
        let list = List::new("alarms")
            .item_height(10)
            .spacing(6)
            .empty("No alarms.")
            .toggle_events()
            .item(
                Item::new("a-17", Node::text("db-01"))
                    .expand(Node::text("more"))
                    .open(false)
                    .color(Color::Danger),
            )
            .items([Item::new("a-18", Node::text("db-02"))]);
        assert_eq!(
            js(&list.into()),
            json!({"type": "list", "id": "alarms", "item_height": 24, "spacing": 6,
                   "empty": "No alarms.", "toggle_events": true, "items": [
                       {"key": "a-17", "node": {"type": "text", "text": "db-01"},
                        "expand": {"type": "text", "text": "more"}, "open": false, "color": "danger"},
                       {"key": "a-18", "node": {"type": "text", "text": "db-02"}}]})
        );
        let table =
            js(&Node::table(Table::new("t", vec![Column::new("a", "A")])).height(Width::Fill));
        assert_eq!(
            (&table["type"], &table["id"], &table["height"]),
            (&json!("table"), &json!("t"), &json!("fill"))
        );
        let form = js(&Node::form(&crate::form::Form::new("f")).width(Width::Px(300.0)));
        assert_eq!(form["type"], "form");
        assert_eq!(form["id"], "f");
        assert_eq!(form["width"], 300);
    }

    #[test]
    fn answers_and_updates_read_as_the_contract_says() {
        let answer = crate::Response::layout(Node::text("x"));
        assert_eq!(
            serde_json::to_value(&answer).unwrap(),
            json!({"layout": {"type": "text", "text": "x"}})
        );
        let update = crate::Response::update(vec![
            Update::replace(Node::text("34 of 1,840").id("meta")),
            Update::list("alarms")
                .upsert([Item::new("a-1", Node::text("db-01"))])
                .remove(["a-2", "a-3"])
                .order(["a-1"]),
            Update::list("other"),
            Update::replace(Node::spacer().id("s")).remove(["ignored"]),
        ]);
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            json!({"update": [
                {"replace": {"type": "text", "text": "34 of 1,840", "id": "meta"}},
                {"list": "alarms", "upsert": [{"key": "a-1", "node": {"type": "text", "text": "db-01"}}],
                 "remove": ["a-2", "a-3"], "order": ["a-1"]},
                {"list": "other"},
                {"replace": {"type": "spacer", "id": "s"}}
            ]})
        );
    }

    #[test]
    fn layout_events_read() {
        let event = |value: Value| serde_json::from_value::<PanelEvent>(value).unwrap();
        // A click of API 3 and 4 reads as before.
        assert_eq!(
            event(json!({"event": "click", "id": "fetch"})),
            PanelEvent::Click {
                id: "fetch".into(),
                list: None,
                key: None
            }
        );
        assert_eq!(
            event(json!({"event": "click", "id": "connect", "list": "alarms", "key": "a-17"})),
            PanelEvent::Click {
                id: "connect".into(),
                list: Some("alarms".into()),
                key: Some("a-17".into())
            }
        );
        assert_eq!(
            event(json!({"event": "remove", "id": "f-sev"})),
            PanelEvent::Remove {
                id: "f-sev".into(),
                list: None,
                key: None
            }
        );
        assert_eq!(
            event(json!({"event": "change", "id": "search", "value": "db-"})),
            PanelEvent::Change {
                id: "search".into(),
                list: None,
                key: None,
                value: json!("db-")
            }
        );
        let multi = event(json!({"event": "change", "id": "teams", "value": ["ops-day"]}));
        assert!(matches!(multi, PanelEvent::Change { value, .. } if value == json!(["ops-day"])));
        assert_eq!(
            event(
                json!({"event": "toggle", "id": "alarms", "list": "alarms", "key": "a-1", "open": true})
            ),
            PanelEvent::Toggle {
                id: "alarms".into(),
                list: Some("alarms".into()),
                key: Some("a-1".into()),
                open: true
            }
        );
        assert_eq!(event(json!({"event": "something_new"})), PanelEvent::Other);
        // A change without its value is not a change.
        assert!(
            serde_json::from_value::<PanelEvent>(json!({"event": "change", "id": "x"})).is_err()
        );
    }

    #[test]
    fn the_extra_icons_are_not_header_icons() {
        assert!(ICONS
            .iter()
            .all(|name| !crate::display::ICONS.contains(name)));
    }
}
