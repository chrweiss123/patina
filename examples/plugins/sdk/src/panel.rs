// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sidebars (plugin API 3, right `panel`): the plugin describes what a sidebar shows as a tree
//! of [`Element`]s and Patina draws it in its own style. Every user action in the sidebar comes
//! back as a `panel` call with a [`PanelEvent`] ([`Request::panel_event`](crate::Request)); the
//! answer is a new tree ([`Response::panel`](crate::Response::panel)), actions
//! ([`Action::OpenHost`](crate::Action::OpenHost), `Input`, `Command`, `OpenPanel`, and
//! `Notice`, `Header`, `Notify` as in other answers; API 4: `OpenSettings`, `Copy`, `Publish`),
//! or both; timers
//! ([`Response::timer`](crate::Response::timer)) as in any answer.
//! The chapter "Sidebars" of the plugin book describes every key.
//!
//! ```
//! use patina_plugin_sdk::panel::{Cell, Color, Column, Element, Row, Table};
//! use patina_plugin_sdk::Response;
//!
//! let table = Table::new("alarms", vec![Column::new("host", "Host").width(3), Column::new("state", "State")])
//!     .search()
//!     .rows(vec![Row::new("a1", vec![Cell::text("db-1"), Cell::badge("open", Color::Danger)])]);
//! let answer = Response::panel(vec![Element::title("Alarms"), Element::Table(table)]);
//! assert!(serde_json::to_string(&answer).unwrap().contains(r#""type":"table""#));
//! ```

use serde::{Deserialize, Serialize};

/// A colour of Patina's theme, by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Color {
    #[default]
    Default,
    Dim,
    Accent,
    Success,
    Warning,
    Danger,
    Info,
    /// API 4.
    Yellow,
    Orange,
    Purple,
}

/// How a button is filled (API 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Variant {
    #[default]
    Solid,
    Soft,
    Ghost,
}

/// The look of a button or row action beyond its style (API 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Look {
    /// A colour of its own instead of the style's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    #[serde(skip_serializing_if = "is_default")]
    pub variant: Variant,
    /// Shown dimmed; a click does nothing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

impl Look {
    pub fn color(color: Color) -> Self {
        Look {
            color: Some(color),
            ..Look::default()
        }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
}

/// A style of a cell's text (API 4); a cell may have several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CellStyle {
    Bold,
    Dim,
    Mono,
}

/// Where [`crate::Action::OpenHost`] opens its pane (API 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HostTarget {
    /// Beside the focused pane (as without a target).
    Pane,
    /// Below the focused pane.
    Split,
    /// In a new tab.
    Tab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TextStyle {
    #[default]
    Body,
    Title,
    Dim,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    #[default]
    Secondary,
    Primary,
    Danger,
}

/// Left out of the JSON: Patina takes the default for a missing style or color.
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// One element of a sidebar, from top to bottom.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Element {
    /// A paragraph (line breaks are kept).
    Text {
        text: String,
        #[serde(skip_serializing_if = "is_default")]
        style: TextStyle,
        #[serde(skip_serializing_if = "is_default")]
        color: Color,
    },
    /// Small coloured labels side by side.
    Badges {
        items: Vec<Badge>,
    },
    /// Label and value pairs.
    Properties {
        items: Vec<Property>,
    },
    /// Its children side by side (buttons, badges, short texts).
    Row {
        children: Vec<Element>,
    },
    /// Its children below a title.
    Section {
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        children: Vec<Element>,
    },
    Divider,
    /// A button: a click comes back as [`PanelEvent::Click`] with its id.
    Button {
        id: String,
        label: String,
        #[serde(skip_serializing_if = "is_default")]
        style: ButtonStyle,
        /// API 4.
        #[serde(flatten)]
        look: Look,
    },
    /// Tiles side by side, each a value with its label (API 4).
    Tiles {
        items: Vec<Tile>,
    },
    Table(Table),
    /// A form ([`crate::form`]), as its JSON: see [`Element::form`].
    #[serde(untagged)]
    Form(serde_json::Value),
}

impl Element {
    pub fn text(text: &str) -> Self {
        Element::Text {
            text: text.to_owned(),
            style: TextStyle::Body,
            color: Color::Default,
        }
    }

    pub fn title(text: &str) -> Self {
        Element::Text {
            text: text.to_owned(),
            style: TextStyle::Title,
            color: Color::Default,
        }
    }

    pub fn button(id: &str, label: &str) -> Self {
        Element::Button {
            id: id.to_owned(),
            label: label.to_owned(),
            style: ButtonStyle::Secondary,
            look: Look::default(),
        }
    }

    /// A button with a look of API 4 (a colour, a variant, dimmed).
    pub fn button_with(id: &str, label: &str, look: Look) -> Self {
        Element::Button {
            id: id.to_owned(),
            label: label.to_owned(),
            style: ButtonStyle::Secondary,
            look,
        }
    }

    pub fn form(form: &crate::form::Form) -> Self {
        Element::Form(form.json())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Badge {
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
    /// A click on it comes back as [`PanelEvent::Click`] with this id (API 4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl Badge {
    pub fn new(text: &str, color: Color) -> Self {
        Badge {
            text: text.to_owned(),
            color,
            id: None,
        }
    }

    /// Clicked like a button (API 4).
    pub fn id(mut self, id: &str) -> Self {
        self.id = Some(id.to_owned());
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Property {
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
}

impl Property {
    pub fn new(label: &str, value: &str) -> Self {
        Property {
            label: label.to_owned(),
            value: value.to_owned(),
            color: Color::Default,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    pub id: String,
    pub title: String,
    /// Its share of the width, 1 to 12.
    pub width: u16,
    /// A click on the title sorts by it (on unless turned off).
    pub sortable: bool,
    /// `left` or `right`.
    pub align: &'static str,
}

impl Column {
    pub fn new(id: &str, title: &str) -> Self {
        Column {
            id: id.to_owned(),
            title: title.to_owned(),
            width: 1,
            sortable: true,
            align: "left",
        }
    }

    pub fn width(mut self, width: u16) -> Self {
        self.width = width.clamp(1, 12);
        self
    }

    pub fn right(mut self) -> Self {
        self.align = "right";
        self
    }

    pub fn unsortable(mut self) -> Self {
        self.sortable = false;
        self
    }
}

/// One cell. Patina sorts by `sort` when it is set, else by the text (numbers first, then
/// texts without case).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub badge: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<serde_json::Value>,
    /// API 4.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub style: Vec<CellStyle>,
    /// A second, dimmed line (API 4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
}

impl Cell {
    pub fn text(text: &str) -> Self {
        Cell {
            text: text.to_owned(),
            ..Cell::default()
        }
    }

    pub fn colored(text: &str, color: Color) -> Self {
        Cell {
            color,
            ..Cell::text(text)
        }
    }

    pub fn badge(text: &str, color: Color) -> Self {
        Cell {
            badge: true,
            ..Cell::colored(text, color)
        }
    }

    /// Sorted by `key` (a number or a text) instead of the text.
    pub fn sort(mut self, key: impl Into<serde_json::Value>) -> Self {
        self.sort = Some(key.into());
        self
    }

    /// In a style of API 4 too (several may be on).
    pub fn style(mut self, style: CellStyle) -> Self {
        if !self.style.contains(&style) {
            self.style.push(style);
        }
        self
    }

    /// A second, dimmed line (API 4).
    pub fn second_line(mut self, text: &str) -> Self {
        self.sub = Some(text.to_owned());
        self
    }
}

/// A tile (API 4): a value, large in its colour, with a label below it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Tile {
    /// A click on it comes back as [`PanelEvent::Click`] with this id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
}

impl Tile {
    pub fn new(label: &str, value: &str, color: Color) -> Self {
        Tile {
            id: None,
            label: label.to_owned(),
            value: value.to_owned(),
            color,
        }
    }

    /// Clicked like a button.
    pub fn id(mut self, id: &str) -> Self {
        self.id = Some(id.to_owned());
        self
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Self {
        Cell::text(text)
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Cell::text(&text)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Unique in its table: the events name the row by it.
    pub key: String,
    pub cells: Vec<Cell>,
    #[serde(skip_serializing_if = "is_default")]
    pub color: Color,
    /// Rows with a group are shown under its heading (groups in the order they first appear).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Shown below the table while the row is selected.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detail: Vec<Property>,
    /// The ids of the table's actions this row offers (`None`: all of them).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<String>>,
}

impl Row {
    pub fn new(key: &str, cells: Vec<Cell>) -> Self {
        Row {
            key: key.to_owned(),
            cells,
            color: Color::Default,
            group: None,
            detail: Vec::new(),
            actions: None,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn group(mut self, group: &str) -> Self {
        self.group = Some(group.to_owned());
        self
    }

    pub fn detail(mut self, detail: Vec<Property>) -> Self {
        self.detail = detail;
        self
    }

    pub fn actions(mut self, ids: &[&str]) -> Self {
        self.actions = Some(ids.iter().map(|id| (*id).to_owned()).collect());
        self
    }
}

/// An action offered for the selected row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RowAction {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "is_default")]
    pub style: ButtonStyle,
    /// API 4.
    #[serde(flatten)]
    pub look: Look,
}

impl RowAction {
    pub fn new(id: &str, label: &str) -> Self {
        RowAction {
            id: id.to_owned(),
            label: label.to_owned(),
            style: ButtonStyle::Secondary,
            look: Look::default(),
        }
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }
}

/// The first order of a table: a column's id, and whether it runs downwards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sort {
    pub column: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub descending: bool,
}

/// A table: Patina sorts it (a click on a column's title), filters it (with [`Table::search`]),
/// groups and scrolls it; only the rows in view are drawn, so many thousand rows are fine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Table {
    pub id: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub search: bool,
    /// The plugin hears the filter text too ([`PanelEvent::Filter`], after a pause in typing).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub filter_events: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<RowAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<Sort>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    /// Shown while the table has no rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty: Option<String>,
    /// The text of the filter field while it is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Rows unfold their details and actions in place (API 4, [`Table::expandable`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expandable: bool,
    /// The columns of an unfolded row's details, 1 to 4 (default 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_columns: Option<u16>,
}

impl Table {
    pub fn new(id: &str, columns: Vec<Column>) -> Self {
        Table {
            id: id.to_owned(),
            columns,
            rows: Vec::new(),
            search: false,
            filter_events: false,
            actions: Vec::new(),
            sort: None,
            selected: None,
            empty: None,
            placeholder: None,
            expandable: false,
            detail_columns: None,
        }
    }

    /// Rows unfold their details in `columns` columns (1 to 4) and their actions in place (API 4).
    pub fn expandable(mut self, columns: u16) -> Self {
        self.expandable = true;
        // Patina refuses the whole tree for a value out of range.
        self.detail_columns = Some(columns.clamp(1, 4));
        self
    }

    pub fn rows(mut self, rows: Vec<Row>) -> Self {
        self.rows = rows;
        self
    }

    /// A filter field above the table.
    pub fn search(mut self) -> Self {
        self.search = true;
        self
    }

    /// A filter field whose text the plugin hears too.
    pub fn filter_events(mut self) -> Self {
        self.search = true;
        self.filter_events = true;
        self
    }

    pub fn actions(mut self, actions: Vec<RowAction>) -> Self {
        self.actions = actions;
        self
    }

    pub fn sort(mut self, column: &str, descending: bool) -> Self {
        self.sort = Some(Sort {
            column: column.to_owned(),
            descending,
        });
        self
    }

    pub fn selected(mut self, key: &str) -> Self {
        self.selected = Some(key.to_owned());
        self
    }

    pub fn empty(mut self, text: &str) -> Self {
        self.empty = Some(text.to_owned());
        self
    }
}

/// What the user did in a sidebar (the `event` of a `panel` call).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PanelEvent {
    /// The sidebar was opened, or the user asked to read it again.
    Open,
    /// A button (API 3 and 4), or in a layout (API 5) a button, a chip, a tile or badge with an
    /// id, or an item of a list without `expand` (then `id` is the list's id). Inside a list
    /// item `list` and `key` name the item.
    Click {
        id: String,
        #[serde(default)]
        list: Option<String>,
        #[serde(default)]
        key: Option<String>,
    },
    /// A row was selected.
    Select { table: String, row: String },
    /// An action of the selected row.
    RowAction {
        table: String,
        row: String,
        action: String,
    },
    /// The filter text of a table with [`Table::filter_events`].
    Filter { table: String, text: String },
    /// The ✕ of a chip in a layout (API 5).
    Remove {
        id: String,
        #[serde(default)]
        list: Option<String>,
        #[serde(default)]
        key: Option<String>,
    },
    /// The new value of an input, select, multi or segment in a layout (API 5): a string, or
    /// for a multi a list of values (tri-state: an object of `"on"`/`"off"` by value). Not
    /// started by the user (like `form_change`).
    Change {
        id: String,
        #[serde(default)]
        list: Option<String>,
        #[serde(default)]
        key: Option<String>,
        value: serde_json::Value,
    },
    /// A section or list item was opened or closed, only with `toggle_events` (API 5); for a
    /// list item `id` is the list's id.
    Toggle {
        id: String,
        #[serde(default)]
        list: Option<String>,
        #[serde(default)]
        key: Option<String>,
        open: bool,
    },
    /// The plugin asked to read the sidebar again ([`crate::Action::RefreshPanel`], API 5).
    /// Not started by the user: the answer may change the tree (an `update` is enough), show
    /// notices and the header element, but not run a command, open a host or type.
    Refresh,
    /// A form's event ([`crate::form::FormEvent`] reads it from [`crate::Request::event`]) or
    /// one of a newer Patina.
    #[serde(other)]
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_tree_reads_as_patina_expects() {
        let table = Table::new("t", vec![Column::new("a", "A").width(2).right()])
            .filter_events()
            .actions(vec![
                RowAction::new("ack", "Ack").style(ButtonStyle::Primary)
            ])
            .sort("a", true)
            .rows(vec![Row::new(
                "1",
                vec![Cell::badge("x", Color::Danger).sort(3)],
            )
            .group("g")
            .detail(vec![Property::new("l", "v")])
            .actions(&["ack"])]);
        let tree = serde_json::to_value(vec![
            Element::title("T"),
            Element::button("b", "B"),
            Element::Table(table),
            Element::Form(json!({"type": "form", "id": "f", "fields": []})),
        ])
        .unwrap();
        assert_eq!(
            tree[0],
            json!({"type": "text", "text": "T", "style": "title"})
        );
        assert_eq!(tree[1], json!({"type": "button", "id": "b", "label": "B"}));
        assert_eq!(tree[2]["type"], "table");
        assert_eq!(tree[2]["columns"][0]["align"], "right");
        assert_eq!(
            tree[2]["rows"][0]["cells"][0],
            json!({"text": "x", "color": "danger", "badge": true, "sort": 3})
        );
        assert_eq!(tree[2]["sort"], json!({"column": "a", "descending": true}));
        assert_eq!(tree[3], json!({"type": "form", "id": "f", "fields": []}));
    }

    #[test]
    fn api_4_parts_read_as_patina_expects() {
        let tree = serde_json::to_value(vec![
            Element::Tiles {
                items: vec![Tile::new("Critical", "3", Color::Orange).id("crit")],
            },
            Element::Badges {
                items: vec![Badge::new("open", Color::Purple).id("open")],
            },
            Element::button_with(
                "ack",
                "Ack",
                Look::color(Color::Yellow).variant(Variant::Soft).disabled(),
            ),
            Element::Table(
                Table::new("t", vec![Column::new("a", "A")])
                    .expandable(3)
                    .actions(vec![
                        RowAction::new("go", "Go").look(Look::color(Color::Accent))
                    ])
                    .rows(vec![Row::new(
                        "1",
                        vec![Cell::text("db-1")
                            .style(CellStyle::Bold)
                            .style(CellStyle::Mono)
                            .second_line("10.0.0.1")],
                    )]),
            ),
        ])
        .unwrap();
        assert_eq!(
            tree[0],
            json!({"type": "tiles", "items": [{"id": "crit", "label": "Critical", "value": "3", "color": "orange"}]})
        );
        assert_eq!(
            tree[1]["items"][0],
            json!({"text": "open", "color": "purple", "id": "open"})
        );
        assert_eq!(
            tree[2],
            json!({"type": "button", "id": "ack", "label": "Ack", "color": "yellow", "variant": "soft", "disabled": true})
        );
        assert_eq!(tree[3]["expandable"], true);
        assert_eq!(tree[3]["detail_columns"], 3);
        let wide = Table::new("w", vec![Column::new("a", "A")]).expandable(9);
        assert_eq!(wide.detail_columns, Some(4));
        assert_eq!(
            tree[3]["actions"][0],
            json!({"id": "go", "label": "Go", "color": "accent"})
        );
        assert_eq!(
            tree[3]["rows"][0]["cells"][0],
            json!({"text": "db-1", "style": ["bold", "mono"], "sub": "10.0.0.1"})
        );
        let actions = serde_json::to_value(vec![
            crate::Action::OpenSettings {},
            crate::Action::Copy { text: "x".into() },
            crate::Action::OpenHost {
                name: "db-1".into(),
                user: None,
                connect: None,
                target: Some(HostTarget::Tab),
                live: true,
            },
        ])
        .unwrap();
        assert_eq!(
            actions,
            json!([{"open_settings": {}}, {"copy": {"text": "x"}}, {"open_host": {"name": "db-1", "target": "tab", "live": true}}])
        );
    }

    #[test]
    fn events_read() {
        let event: PanelEvent = serde_json::from_value(
            json!({"event": "row_action", "table": "t", "row": "1", "action": "ack"}),
        )
        .unwrap();
        assert_eq!(
            event,
            PanelEvent::RowAction {
                table: "t".into(),
                row: "1".into(),
                action: "ack".into()
            }
        );
        let other: PanelEvent =
            serde_json::from_value(json!({"event": "form_submit", "form": "f"})).unwrap();
        assert_eq!(other, PanelEvent::Other);
        let refresh: PanelEvent = serde_json::from_value(json!({"event": "refresh"})).unwrap();
        assert_eq!(refresh, PanelEvent::Refresh);
    }
}
