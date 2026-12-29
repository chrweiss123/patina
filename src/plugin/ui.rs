// SPDX-License-Identifier: GPL-3.0-or-later
//! Plugin sidebars (plugin API 3, right `panel`): a plugin describes what a sidebar shows as a
//! tree of elements in its answer, and Patina draws it in its own style (`plugin_panel_app.rs`).
//! The plugin never draws anything itself: it names elements (text, badges, a list of
//! properties, buttons, rows and sections, tables, forms) and theme colours by name, so a panel
//! looks like the rest of Patina and cannot pass itself off as anything else.
//!
//! Here: reading and checking a panel answer (`{"panel": [...], "actions": [...]}`), the events
//! Patina sends back (`{"event": "click", ...}`), and the arrangement of a table's rows (sort,
//! filter, groups) that the view caches. Every limit is generous and only guards against a
//! tree that would hang or exhaust Patina (a hundred thousand rows are fine, since the view
//! lays out only the visible ones); a tree that breaks a rule is refused whole with a message
//! that names the place (`panel[1].rows[17].cells[2]`), and nothing here can panic on it.
//!
//! Forms are read by `form.rs` (`{"type": "form"}` is handed over as it is).
//!
//! API 4 adds, only for plugins of API 4: the colours yellow, orange and purple; buttons with a
//! colour, a variant and a dimmed state; tiles and badges that are clicked like buttons; cells
//! in bold, dimmed or monospace with a second line; tables whose rows unfold their details and
//! actions in place; and the actions `open_settings`, `copy`, `publish` and the `target` and
//! `live` of `open_host`. A tree of an older plugin is read exactly as before (the new keys are
//! not read, the new types and colours are unknown).
//!
//! API 5 adds, only for plugins of API 5: a `layout` tree or an `update` to it instead of the
//! `panel` (`layout.rs` reads them; one of the three per answer).
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::{HashMap, HashSet};
use std::fmt;

use serde_json::{Map, Value};

use super::api::{OutputError, MAX_SEND};
use super::{display, form, layout};
use crate::hosts::{self, Connect};
use crate::i18n::{fill, tr};

/// Sidebars one manifest may declare.
pub const MAX_PANELS: usize = 8;
/// The largest panel answer that is read.
pub const MAX_ANSWER: usize = 16 << 20;
/// How deep rows and sections may nest.
pub const MAX_DEPTH: usize = 16;
/// Elements of one tree, each badge and property of a property list counted too (rows and
/// cells of tables not counted).
pub const MAX_ELEMENTS: usize = 10_000;
/// Rows of all tables of one tree together.
pub const MAX_ROWS: usize = 100_000;
/// Columns of one table.
pub const MAX_COLUMNS: usize = 32;
/// Characters of one text (a cell, a label, a paragraph).
pub const MAX_TEXT: usize = 8_192;
/// Bytes of an id (of an element, a column, an action).
pub const MAX_ID: usize = 64;
/// Bytes of the key of a row.
pub const MAX_KEY: usize = 512;
/// Actions of one table (per row).
pub const MAX_ROW_ACTIONS: usize = 32;
/// Properties of a detail view or a property list.
pub const MAX_PROPERTIES: usize = 200;
/// Actions of one answer.
pub const MAX_ACTIONS: usize = 8;

/// A colour of the theme, by name: the plugin never picks a colour value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

impl Color {
    /// The colour called `name`; the colours of API 4 only for `v4`.
    pub fn from_name(name: &str, v4: bool) -> Option<Color> {
        Some(match name {
            "default" => Color::Default,
            "dim" => Color::Dim,
            "accent" => Color::Accent,
            "success" => Color::Success,
            "warning" => Color::Warning,
            "danger" => Color::Danger,
            "info" => Color::Info,
            "yellow" if v4 => Color::Yellow,
            "orange" if v4 => Color::Orange,
            "purple" if v4 => Color::Purple,
            _ => return None,
        })
    }
}

/// How a button is filled (API 4; without a colour of its own the style says it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Solid,
    Soft,
    Ghost,
}

/// The look of a button or a row action beyond its style (API 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    /// A colour of its own instead of the style's.
    pub color: Option<Color>,
    pub variant: Variant,
    /// Shown dimmed, and a click does nothing.
    pub disabled: bool,
}

/// The style of a cell's text (API 4); several may be on together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellStyle {
    pub bold: bool,
    pub dim: bool,
    pub mono: bool,
}

/// Where `open_host` opens its pane (API 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// A new pane beside the focused one (as in API 3).
    #[default]
    Pane,
    /// A new pane below the focused one.
    Split,
    /// A new tab.
    Tab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextStyle {
    #[default]
    Body,
    Title,
    Dim,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    #[default]
    Secondary,
    Primary,
    Danger,
}

/// A checked tree: the elements of the sidebar from top to bottom.
pub struct Tree {
    pub elements: Vec<Element>,
}

impl Tree {
    /// Every table of the tree, depth first.
    pub fn tables(&self) -> Vec<&Table> {
        let mut out = Vec::new();
        walk(&self.elements, &mut |element| {
            if let Element::Table(table) = element {
                out.push(table.as_ref());
            }
        });
        out
    }

    /// The table with the id `id`.
    pub fn table(&self, id: &str) -> Option<&Table> {
        self.tables().into_iter().find(|table| table.id == id)
    }

    /// The form with the id `id`.
    pub fn form(&self, id: &str) -> Option<&form::Form> {
        let mut found = None;
        walk(&self.elements, &mut |element| {
            if let Element::Form { id: own, form } = element {
                if own == id && found.is_none() {
                    found = Some(form.as_ref());
                }
            }
        });
        found
    }

    /// Whether something with the id `id` that a click reaches is in the tree: a button that
    /// is not dimmed, a tile or a badge (API 4).
    pub fn has_button(&self, id: &str) -> bool {
        let mut found = false;
        let named = |own: &Option<String>| own.as_deref() == Some(id);
        walk(&self.elements, &mut |element| {
            found |= match element {
                Element::Button(button) => button.id == id && !button.look.disabled,
                Element::Tiles(tiles) => tiles.iter().any(|tile| named(&tile.id)),
                Element::Badges(badges) => badges.iter().any(|badge| named(&badge.id)),
                _ => false,
            };
        });
        found
    }
}

fn walk<'a>(elements: &'a [Element], visit: &mut dyn FnMut(&'a Element)) {
    for element in elements {
        visit(element);
        match element {
            Element::Row(children) | Element::Section { children, .. } => walk(children, visit),
            _ => {}
        }
    }
}

pub enum Element {
    /// A paragraph (line breaks kept).
    Text {
        text: String,
        style: TextStyle,
        color: Color,
    },
    /// Small coloured labels side by side.
    Badges(Vec<Badge>),
    /// Label and value pairs.
    Properties(Vec<Property>),
    /// Its children side by side.
    Row(Vec<Element>),
    /// Its children below a title.
    Section {
        title: Option<String>,
        children: Vec<Element>,
    },
    Divider,
    Button(Button),
    /// Tiles side by side, each a value with its label (API 4).
    Tiles(Vec<Tile>),
    Table(Box<Table>),
    /// A form (`form.rs`), with its id.
    Form {
        id: String,
        form: Box<form::Form>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Badge {
    pub text: String,
    pub color: Color,
    /// A click on it is a `click` event with this id (API 4).
    pub id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    /// A click on it is a `click` event with this id.
    pub id: Option<String>,
    pub label: String,
    pub value: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub label: String,
    pub value: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub style: ButtonStyle,
    pub look: Look,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub id: String,
    pub title: String,
    /// Its share of the width, 1 to 12.
    pub width: u16,
    pub sortable: bool,
    pub align: Align,
}

/// The order of a table: a column and its direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowAction {
    pub id: String,
    pub label: String,
    pub style: ButtonStyle,
    pub look: Look,
}

/// What a cell is sorted by: a number before any text, texts without case.
#[derive(Clone, Debug, PartialEq)]
pub enum SortKey {
    Number(f64),
    Text(String),
}

impl SortKey {
    fn of_text(text: &str) -> SortKey {
        match text.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => SortKey::Number(number),
            _ => SortKey::Text(text.to_lowercase()),
        }
    }

    fn cmp(&self, other: &SortKey) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            (SortKey::Number(_), SortKey::Text(_)) => Ordering::Less,
            (SortKey::Text(_), SortKey::Number(_)) => Ordering::Greater,
            (SortKey::Text(a), SortKey::Text(b)) => a.cmp(b),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub text: String,
    pub color: Color,
    /// Drawn as a badge.
    pub badge: bool,
    pub sort: SortKey,
    /// API 4.
    pub style: CellStyle,
    /// A second, dimmed line (API 4).
    pub sub: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Unique in its table; what the events name.
    pub key: String,
    /// One per column.
    pub cells: Vec<Cell>,
    /// A mark at the row's start.
    pub color: Color,
    pub group: Option<String>,
    /// Shown below the table while the row is selected.
    pub detail: Vec<Property>,
    /// Indexes into the table's actions; `None`: all of them.
    pub actions: Option<Vec<usize>>,
    /// The texts of its cells and group in lower case, for the filter.
    pub haystack: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub id: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// A filter field above the table (filters here; with `filter_events` the plugin hears it
    /// too).
    pub search: bool,
    pub filter_events: bool,
    pub actions: Vec<RowAction>,
    /// The order the plugin asks for at first.
    pub sort: Option<Sort>,
    /// The row the plugin selects.
    pub selected: Option<String>,
    /// Shown while the table has no rows.
    pub empty: Option<String>,
    /// The text of the filter field while it is empty.
    pub placeholder: Option<String>,
    /// Rows unfold their details and actions in place instead of below the table (API 4).
    pub expandable: bool,
    /// The columns of an unfolded row's details, 1 to 4.
    pub detail_columns: u16,
    /// A cell has a second line: every line is two high.
    pub tall: bool,
}

impl Table {
    /// The row with the key `key`.
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.key == key)
    }

    /// The actions offered for `row`.
    pub fn actions_of<'a>(&'a self, row: &'a Row) -> Vec<&'a RowAction> {
        match &row.actions {
            None => self.actions.iter().collect(),
            Some(indexes) => indexes
                .iter()
                .filter_map(|&index| self.actions.get(index))
                .collect(),
        }
    }
}

/// One line of a table as shown: a group's heading or a row (an index into `rows`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Group {
        name: String,
        count: usize,
        collapsed: bool,
    },
    Row(usize),
}

/// The lines of `table` as shown: the rows that hold `filter` (without case, in any cell or the
/// group), in the order of `sort` (stable: equal rows keep the plugin's order), under the
/// headings of their groups in the order the groups first appear; rows of a group in
/// `collapsed` are left out under its heading.
pub fn arrange(
    table: &Table,
    sort: Option<Sort>,
    filter: &str,
    collapsed: &HashSet<String>,
) -> Vec<Line> {
    let needle = filter.trim().to_lowercase();
    let mut shown: Vec<usize> = (0..table.rows.len())
        .filter(|&index| needle.is_empty() || table.rows[index].haystack.contains(&needle))
        .collect();
    if let Some(sort) = sort.filter(|sort| sort.column < table.columns.len()) {
        let key = |index: usize| &table.rows[index].cells[sort.column].sort;
        shown.sort_by(|&a, &b| {
            let order = key(a).cmp(key(b));
            if sort.descending {
                order.reverse()
            } else {
                order
            }
        });
    }
    if table.rows.iter().all(|row| row.group.is_none()) {
        return shown.into_iter().map(Line::Row).collect();
    }
    // Groups in the order they first appear in the plugin's rows.
    let mut order: HashMap<&str, usize> = HashMap::new();
    for row in &table.rows {
        let name = row.group.as_deref().unwrap_or("");
        let next = order.len();
        order.entry(name).or_insert(next);
    }
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); order.len()];
    for index in shown {
        let name = table.rows[index].group.as_deref().unwrap_or("");
        groups[order[name]].push(index);
    }
    let mut names: Vec<(&str, usize)> = order.into_iter().collect();
    names.sort_by_key(|(_, at)| *at);
    let mut lines = Vec::new();
    for (name, at) in names {
        let rows = std::mem::take(&mut groups[at]);
        if rows.is_empty() {
            continue;
        }
        let folded = collapsed.contains(name);
        lines.push(Line::Group {
            name: name.to_owned(),
            count: rows.len(),
            collapsed: folded,
        });
        if !folded {
            lines.extend(rows.into_iter().map(Line::Row));
        }
    }
    lines
}

/// What a panel answer asks Patina to do besides drawing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelAction {
    /// Open a pane to a host, the way of the host picker. `live`: the pane is protected as a
    /// live host whatever its name (API 4, like `target`).
    OpenHost {
        name: String,
        user: Option<String>,
        connect: Connect,
        target: Target,
        live: bool,
    },
    /// Put a line into the input editor of the focused pane (never Enter).
    Input(String),
    /// Run one of the plugin's own palette commands.
    Command(String),
    /// Show another of the plugin's own sidebars.
    OpenPanel(String),
    /// A notice at the bottom of the window, as in any API 3 answer (no right needed).
    Notice(display::Notice),
    /// The plugin's element in the header, or `None` to take it away (right `status`).
    Header(Option<display::Header>),
    /// A desktop notification (right `notify`).
    Notify(display::Desktop),
    /// The plugin's own page in the settings (API 4).
    OpenSettings,
    /// A text to the clipboard, through the clipboard history (API 4, right `clipboard`).
    Copy(String),
    /// Data in one of its channels (API 4, right `channel.publish`): a sidebar call never
    /// carries what a pane shows.
    Publish { channel: String, data: Value },
    /// The line at the foot of its settings page, or `None` to take it away (API 5).
    SettingsFooter(Option<(String, Color)>),
}

/// A checked panel answer.
pub struct Answer {
    /// `None`: the sidebar keeps what it shows.
    pub tree: Option<Tree>,
    /// A layout tree or updates to it (API 5); never together with `tree`.
    pub layout: Option<layout::Change>,
    pub actions: Vec<PanelAction>,
}

/// Where in the answer a check failed.
#[derive(Clone, Copy)]
pub(super) enum Seg {
    Key(&'static str),
    Index(usize),
}

#[derive(Clone, Copy)]
pub(super) struct At<'a> {
    parent: Option<&'a At<'a>>,
    seg: Seg,
}

impl<'a> At<'a> {
    /// The start of a path (`panel`, `layout`, `update`).
    pub(super) fn root(key: &'static str) -> At<'static> {
        At {
            parent: None,
            seg: Seg::Key(key),
        }
    }

    pub(super) fn key(&'a self, key: &'static str) -> At<'a> {
        At {
            parent: Some(self),
            seg: Seg::Key(key),
        }
    }

    pub(super) fn index(&'a self, index: usize) -> At<'a> {
        At {
            parent: Some(self),
            seg: Seg::Index(index),
        }
    }
}

impl fmt::Display for At<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(parent) = self.parent {
            parent.fmt(f)?;
        }
        match self.seg {
            Seg::Key(key) if self.parent.is_some() => write!(f, ".{key}"),
            Seg::Key(key) => f.write_str(key),
            Seg::Index(index) => write!(f, "[{index}]"),
        }
    }
}

pub(super) fn bad(at: &At<'_>, what: &'static str) -> OutputError {
    OutputError::Invalid(fill(
        tr("{problem} (at {place})"),
        &[("problem", tr(what)), ("place", &at.to_string())],
    ))
}

/// Counts what a tree holds while it is read.
#[derive(Default)]
pub(super) struct Budget {
    pub(super) elements: usize,
    pub(super) rows: usize,
    pub(super) ids: HashSet<String>,
    /// The plugin is of API 4 or newer: the parts of API 4 are read.
    pub(super) v4: bool,
}

/// Reads and checks the answer of a `panel` call of a plugin of API `api`. An `error` in it is
/// the plugin's own report.
pub fn parse_answer(bytes: &[u8], api: u32) -> Result<Answer, OutputError> {
    let root = At {
        parent: None,
        seg: Seg::Key("answer"),
    };
    if bytes.len() > MAX_ANSWER {
        return Err(bad(&root, "the answer is larger than 16 MiB"));
    }
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| OutputError::Invalid(tr("the answer is not valid JSON").to_owned()))?;
    let Value::Object(mut object) = value else {
        return Err(bad(&root, "the answer is not a JSON object"));
    };
    // `null` counts as left out, as in the answers of other calls.
    object.retain(|_, value| !value.is_null());
    if let Some(error) = object.remove("error") {
        let text = error.as_str().map(|text| super::shown(text, 120));
        return Err(OutputError::Reported(match text {
            Some(text) if !text.is_empty() => text,
            _ => tr("The plugin reported an error.").to_owned(),
        }));
    }
    // API 5: a panel, a layout tree or updates to it, never two of them.
    if api >= 5
        && ["panel", "layout", "update"]
            .iter()
            .filter(|key| object.contains_key(**key))
            .count()
            > 1
    {
        return Err(bad(
            &root,
            "an answer has only one of panel, layout and update",
        ));
    }
    let mut tree = None;
    let mut change = None;
    let mut actions = Vec::new();
    for (key, value) in object {
        match key.as_str() {
            "panel" => tree = Some(parse_tree(&value, api)?),
            "layout" if api >= 5 => {
                change = Some(layout::Change::Full(Box::new(layout::parse_layout(
                    &value,
                )?)))
            }
            "update" if api >= 5 => {
                change = Some(layout::Change::Update(layout::parse_update(&value)?))
            }
            "actions" => actions = panel_actions(&value, api)?,
            // Anything else may be meant for a newer Patina.
            _ => {}
        }
    }
    Ok(Answer {
        tree,
        layout: change,
        actions,
    })
}

/// Reads the `panel` of an answer of a plugin of API `api` (the fuzz target reads trees here
/// too).
pub fn parse_tree(value: &Value, api: u32) -> Result<Tree, OutputError> {
    let at = At {
        parent: None,
        seg: Seg::Key("panel"),
    };
    let mut budget = Budget {
        v4: api >= 4,
        ..Budget::default()
    };
    Ok(Tree {
        elements: elements(value, &at, 0, &mut budget)?,
    })
}

fn elements(
    value: &Value,
    at: &At<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Result<Vec<Element>, OutputError> {
    let Value::Array(items) = value else {
        return Err(bad(at, "a list of elements was expected"));
    };
    if depth > MAX_DEPTH {
        return Err(bad(at, "the elements nest deeper than 16 levels"));
    }
    let mut out = Vec::with_capacity(items.len().min(MAX_ELEMENTS));
    for (index, item) in items.iter().enumerate() {
        out.push(element(item, &at.index(index), depth, budget)?);
    }
    Ok(out)
}

pub(super) fn object<'v>(
    value: &'v Value,
    at: &At<'_>,
) -> Result<&'v Map<String, Value>, OutputError> {
    value
        .as_object()
        .ok_or_else(|| bad(at, "an object was expected"))
}

/// A text of at most [`MAX_TEXT`] characters; `lines`: line breaks are kept (each line is
/// cleaned on its own), else it becomes one line. Hidden characters are removed.
pub(super) fn text_of(value: &Value, at: &At<'_>, lines: bool) -> Result<String, OutputError> {
    let text = match value {
        Value::String(text) => text.as_str(),
        Value::Number(number) => return Ok(number.to_string()),
        Value::Bool(flag) => return Ok(flag.to_string()),
        Value::Null => return Ok(String::new()),
        _ => return Err(bad(at, "a text was expected")),
    };
    if text.chars().count() > MAX_TEXT {
        return Err(bad(at, "a text is longer than 8192 characters"));
    }
    Ok(if lines {
        text.lines()
            .map(crate::cleantext::one_line)
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        crate::cleantext::one_line(text)
    })
}

pub(super) fn field<'v>(map: &'v Map<String, Value>, key: &str) -> Option<&'v Value> {
    map.get(key).filter(|value| !value.is_null())
}

pub(super) fn required_text(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<String, OutputError> {
    match field(map, key) {
        Some(value) => text_of(value, &at.key(key), false),
        None => Err(bad(&at.key(key), "a required text is missing")),
    }
}

pub(super) fn optional_text(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<Option<String>, OutputError> {
    field(map, key)
        .map(|value| text_of(value, &at.key(key), false))
        .transpose()
}

pub(super) fn flag(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<bool, OutputError> {
    match field(map, key) {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(bad(&at.key(key), "true or false was expected")),
    }
}

pub(super) fn color(map: &Map<String, Value>, at: &At<'_>, v4: bool) -> Result<Color, OutputError> {
    match field(map, "color") {
        None => Ok(Color::Default),
        Some(Value::String(name)) => {
            Color::from_name(name, v4).ok_or_else(|| bad(&at.key("color"), "an unknown colour"))
        }
        Some(_) => Err(bad(&at.key("color"), "an unknown colour")),
    }
}

/// The look of a button or a row action (API 4: older plugins keep the default look).
pub(super) fn look(map: &Map<String, Value>, at: &At<'_>, v4: bool) -> Result<Look, OutputError> {
    if !v4 {
        return Ok(Look::default());
    }
    Ok(Look {
        color: match field(map, "color") {
            None => None,
            Some(_) => Some(color(map, at, true)?),
        },
        variant: match field(map, "variant").and_then(Value::as_str) {
            None if field(map, "variant").is_none() => Variant::Solid,
            Some("solid") => Variant::Solid,
            Some("soft") => Variant::Soft,
            Some("ghost") => Variant::Ghost,
            _ => return Err(bad(&at.key("variant"), "an unknown variant")),
        },
        disabled: flag(map, "disabled", at)?,
    })
}

/// The style of a cell: one name or a list of them (API 4).
fn cell_style(map: &Map<String, Value>, at: &At<'_>) -> Result<CellStyle, OutputError> {
    let at = at.key("style");
    let names: Vec<&Value> = match field(map, "style") {
        None => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 3 => items.iter().collect(),
        Some(value) => vec![value],
    };
    let mut style = CellStyle::default();
    for name in names {
        match name.as_str() {
            Some("bold") => style.bold = true,
            Some("dim") => style.dim = true,
            Some("mono") => style.mono = true,
            _ => return Err(bad(&at, "an unknown style")),
        }
    }
    Ok(style)
}

/// An optional id for a click (API 4), unique in the tree like the ids of buttons.
fn click_id(
    map: &Map<String, Value>,
    at: &At<'_>,
    budget: &mut Budget,
) -> Result<Option<String>, OutputError> {
    if !budget.v4 || field(map, "id").is_none() {
        return Ok(None);
    }
    unique_id(map, at, budget).map(Some)
}

pub(super) fn button_style(
    map: &Map<String, Value>,
    at: &At<'_>,
) -> Result<ButtonStyle, OutputError> {
    match field(map, "style").and_then(Value::as_str) {
        None if field(map, "style").is_none() => Ok(ButtonStyle::Secondary),
        Some("secondary") => Ok(ButtonStyle::Secondary),
        Some("primary") => Ok(ButtonStyle::Primary),
        Some("danger") => Ok(ButtonStyle::Danger),
        _ => Err(bad(&at.key("style"), "an unknown style")),
    }
}

/// An id: 1 to [`MAX_ID`] bytes of letters, digits and `-_.:`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

pub(super) fn id_of(map: &Map<String, Value>, at: &At<'_>) -> Result<String, OutputError> {
    match field(map, "id") {
        Some(Value::String(id)) if valid_id(id) => Ok(id.clone()),
        Some(_) => Err(bad(
            &at.key("id"),
            "an id has 1 to 64 letters, digits or -_.:",
        )),
        None => Err(bad(&at.key("id"), "the element needs an id")),
    }
}

/// An id that no other button, table or form of the tree has.
pub(super) fn unique_id(
    map: &Map<String, Value>,
    at: &At<'_>,
    budget: &mut Budget,
) -> Result<String, OutputError> {
    let id = id_of(map, at)?;
    if !budget.ids.insert(id.clone()) {
        return Err(bad(&at.key("id"), "two elements have the same id"));
    }
    Ok(id)
}

/// Counts `items` more elements (each badge and property is laid out like one).
fn count(budget: &mut Budget, items: usize, at: &At<'_>) -> Result<(), OutputError> {
    budget.elements = budget.elements.saturating_add(items);
    if budget.elements > MAX_ELEMENTS {
        return Err(bad(at, "the panel has more than 10000 elements"));
    }
    Ok(())
}

fn element(
    value: &Value,
    at: &At<'_>,
    depth: usize,
    budget: &mut Budget,
) -> Result<Element, OutputError> {
    budget.elements += 1;
    if budget.elements > MAX_ELEMENTS {
        return Err(bad(at, "the panel has more than 10000 elements"));
    }
    let map = object(value, at)?;
    let kind = field(map, "type")
        .and_then(Value::as_str)
        .ok_or_else(|| bad(&at.key("type"), "the element has no type"))?;
    Ok(match kind {
        "text" => Element::Text {
            text: match field(map, "text") {
                Some(value) => text_of(value, &at.key("text"), true)?,
                None => return Err(bad(&at.key("text"), "a required text is missing")),
            },
            style: match field(map, "style").and_then(Value::as_str) {
                None if field(map, "style").is_none() => TextStyle::Body,
                Some("body") => TextStyle::Body,
                Some("title") => TextStyle::Title,
                Some("dim") => TextStyle::Dim,
                Some("mono") => TextStyle::Mono,
                _ => return Err(bad(&at.key("style"), "an unknown style")),
            },
            color: color(map, at, budget.v4)?,
        },
        "badges" => {
            let list = list_of(map, "items", at)?;
            count(budget, list.len(), at)?;
            let mut badges = Vec::with_capacity(list.len().min(MAX_PROPERTIES));
            for (index, item) in list.iter().enumerate() {
                let at = at.key("items");
                let at = at.index(index);
                badges.push(badge(item, &at, budget)?);
            }
            Element::Badges(badges)
        }
        "properties" => {
            let items = properties(map, "items", at, budget.v4)?;
            count(budget, items.len(), at)?;
            Element::Properties(items)
        }
        "tiles" if budget.v4 => {
            let list = list_of(map, "items", at)?;
            let items_at = at.key("items");
            if list.len() > MAX_PROPERTIES {
                return Err(bad(&items_at, "more than 200 tiles"));
            }
            count(budget, list.len(), at)?;
            let mut tiles = Vec::with_capacity(list.len());
            for (index, item) in list.iter().enumerate() {
                let at = items_at.index(index);
                let map = object(item, &at)?;
                tiles.push(Tile {
                    id: click_id(map, &at, budget)?,
                    label: optional_text(map, "label", &at)?.unwrap_or_default(),
                    value: required_text(map, "value", &at)?,
                    color: color(map, &at, true)?,
                });
            }
            Element::Tiles(tiles)
        }
        "row" | "section" => {
            let children = match field(map, "children") {
                Some(value) => elements(value, &at.key("children"), depth + 1, budget)?,
                None => Vec::new(),
            };
            if kind == "row" {
                Element::Row(children)
            } else {
                Element::Section {
                    title: optional_text(map, "title", at)?,
                    children,
                }
            }
        }
        "divider" => Element::Divider,
        "button" => Element::Button(Button {
            id: unique_id(map, at, budget)?,
            label: required_text(map, "label", at)?,
            style: button_style(map, at)?,
            look: look(map, at, budget.v4)?,
        }),
        "table" => Element::Table(Box::new(table(map, at, budget)?)),
        "form" => {
            let id = unique_id(map, at, budget)?;
            let form = form::parse(value, if budget.v4 { 4 } else { 3 }).map_err(|error| {
                OutputError::Invalid(fill(
                    tr("{problem} (at {place})"),
                    &[("problem", &error), ("place", &at.to_string())],
                ))
            })?;
            Element::Form {
                id,
                form: Box::new(form),
            }
        }
        _ => return Err(bad(&at.key("type"), "an unknown element type")),
    })
}

pub(super) fn list_of<'v>(
    map: &'v Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
) -> Result<&'v [Value], OutputError> {
    match field(map, key) {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(bad(&at.key(key), "a list was expected")),
    }
}

fn badge(value: &Value, at: &At<'_>, budget: &mut Budget) -> Result<Badge, OutputError> {
    if let Value::String(_) = value {
        return Ok(Badge {
            text: text_of(value, at, false)?,
            color: Color::Default,
            id: None,
        });
    }
    let map = object(value, at)?;
    Ok(Badge {
        text: required_text(map, "text", at)?,
        color: color(map, at, budget.v4)?,
        id: click_id(map, at, budget)?,
    })
}

fn properties(
    map: &Map<String, Value>,
    key: &'static str,
    at: &At<'_>,
    v4: bool,
) -> Result<Vec<Property>, OutputError> {
    let list = list_of(map, key, at)?;
    let at = at.key(key);
    if list.len() > MAX_PROPERTIES {
        return Err(bad(&at, "more than 200 properties"));
    }
    let mut out = Vec::with_capacity(list.len());
    for (index, item) in list.iter().enumerate() {
        let at = at.index(index);
        let map = object(item, &at)?;
        out.push(Property {
            label: required_text(map, "label", &at)?,
            value: match field(map, "value") {
                Some(value) => text_of(value, &at.key("value"), true)?,
                None => String::new(),
            },
            color: color(map, &at, v4)?,
        });
    }
    Ok(out)
}

pub(super) fn table(
    map: &Map<String, Value>,
    at: &At<'_>,
    budget: &mut Budget,
) -> Result<Table, OutputError> {
    let id = unique_id(map, at, budget)?;
    let v4 = budget.v4;
    let raw_columns = list_of(map, "columns", at)?;
    let columns_at = at.key("columns");
    if raw_columns.is_empty() || raw_columns.len() > MAX_COLUMNS {
        return Err(bad(&columns_at, "a table has 1 to 32 columns"));
    }
    let mut columns: Vec<Column> = Vec::with_capacity(raw_columns.len());
    for (index, item) in raw_columns.iter().enumerate() {
        let at = columns_at.index(index);
        let map = object(item, &at)?;
        let id = id_of(map, &at)?;
        if columns.iter().any(|known| known.id == id) {
            return Err(bad(&at.key("id"), "two columns have the same id"));
        }
        let width = match field(map, "width") {
            None => 1,
            Some(value) => value
                .as_u64()
                .filter(|width| (1..=12).contains(width))
                .map(|width| width as u16)
                .ok_or_else(|| bad(&at.key("width"), "a width is a number from 1 to 12"))?,
        };
        columns.push(Column {
            title: optional_text(map, "title", &at)?.unwrap_or_default(),
            id,
            width,
            sortable: field(map, "sortable").is_none() || flag(map, "sortable", &at)?,
            align: match field(map, "align").and_then(Value::as_str) {
                None if field(map, "align").is_none() => Align::Left,
                Some("left") => Align::Left,
                Some("right") => Align::Right,
                _ => return Err(bad(&at.key("align"), "an unknown alignment")),
            },
        });
    }
    let raw_actions = list_of(map, "actions", at)?;
    let actions_at = at.key("actions");
    if raw_actions.len() > MAX_ROW_ACTIONS {
        return Err(bad(&actions_at, "more than 32 row actions"));
    }
    let mut actions: Vec<RowAction> = Vec::with_capacity(raw_actions.len());
    for (index, item) in raw_actions.iter().enumerate() {
        let at = actions_at.index(index);
        let map = object(item, &at)?;
        let id = id_of(map, &at)?;
        if actions.iter().any(|known| known.id == id) {
            return Err(bad(&at.key("id"), "two actions have the same id"));
        }
        actions.push(RowAction {
            id,
            label: required_text(map, "label", &at)?,
            style: button_style(map, &at)?,
            look: look(map, &at, v4)?,
        });
    }
    let raw_rows = list_of(map, "rows", at)?;
    let rows_at = at.key("rows");
    budget.rows += raw_rows.len();
    if budget.rows > MAX_ROWS {
        return Err(bad(&rows_at, "the panel has more than 100000 rows"));
    }
    let mut keys: HashSet<&str> = HashSet::with_capacity(raw_rows.len());
    let mut rows = Vec::with_capacity(raw_rows.len());
    for (index, item) in raw_rows.iter().enumerate() {
        let at = rows_at.index(index);
        let row = row(item, &at, &columns, &actions, v4)?;
        rows.push(row);
    }
    for (index, row) in rows.iter().enumerate() {
        if !keys.insert(row.key.as_str()) {
            return Err(bad(
                &rows_at.index(index).key("key"),
                "two rows have the same key",
            ));
        }
    }
    let sort = match field(map, "sort") {
        None => None,
        Some(value) => {
            let at = at.key("sort");
            let sort = object(value, &at)?;
            let column = match field(sort, "column").and_then(Value::as_str) {
                Some(name) => columns
                    .iter()
                    .position(|column| column.id == name)
                    .ok_or_else(|| bad(&at.key("column"), "no column has this id"))?,
                None => return Err(bad(&at.key("column"), "no column has this id")),
            };
            Some(Sort {
                column,
                descending: flag(sort, "descending", &at)?,
            })
        }
    };
    let selected = match field(map, "selected") {
        None => None,
        Some(Value::String(key)) => Some(key.clone()),
        Some(_) => return Err(bad(&at.key("selected"), "a text was expected")),
    };
    let detail_columns = match field(map, "detail_columns").filter(|_| v4) {
        None => 2,
        Some(value) => value
            .as_u64()
            .filter(|columns| (1..=4).contains(columns))
            .map(|columns| columns as u16)
            .ok_or_else(|| {
                bad(
                    &at.key("detail_columns"),
                    "a number from 1 to 4 was expected",
                )
            })?,
    };
    Ok(Table {
        id,
        columns,
        tall: rows
            .iter()
            .any(|row| row.cells.iter().any(|cell| cell.sub.is_some())),
        rows,
        search: flag(map, "search", at)?,
        filter_events: flag(map, "filter_events", at)?,
        actions,
        sort,
        selected,
        empty: optional_text(map, "empty", at)?,
        placeholder: optional_text(map, "placeholder", at)?,
        expandable: v4 && flag(map, "expandable", at)?,
        detail_columns,
    })
}

fn row(
    value: &Value,
    at: &At<'_>,
    columns: &[Column],
    actions: &[RowAction],
    v4: bool,
) -> Result<Row, OutputError> {
    let map = object(value, at)?;
    let key = match field(map, "key") {
        Some(Value::String(key)) if !key.is_empty() && key.len() <= MAX_KEY => key.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => return Err(bad(&at.key("key"), "a row needs a key of 1 to 512 bytes")),
    };
    let raw_cells = list_of(map, "cells", at)?;
    let cells_at = at.key("cells");
    if raw_cells.len() > columns.len() {
        return Err(bad(
            &cells_at,
            "a row has more cells than the table has columns",
        ));
    }
    let mut cells = Vec::with_capacity(columns.len());
    let mut haystack = String::new();
    for index in 0..columns.len() {
        let at = cells_at.index(index);
        let cell = match raw_cells.get(index) {
            None => Cell {
                text: String::new(),
                color: Color::Default,
                badge: false,
                sort: SortKey::Text(String::new()),
                style: CellStyle::default(),
                sub: None,
            },
            Some(Value::Object(map)) => {
                let text = optional_text(map, "text", &at)?.unwrap_or_default();
                let sort = match field(map, "sort") {
                    None => SortKey::of_text(&text),
                    Some(Value::Number(number)) => number
                        .as_f64()
                        .filter(|number| number.is_finite())
                        .map_or_else(|| SortKey::of_text(&text), SortKey::Number),
                    Some(Value::String(key)) => SortKey::Text(key.to_lowercase()),
                    Some(_) => return Err(bad(&at.key("sort"), "a number or a text was expected")),
                };
                Cell {
                    color: color(map, &at, v4)?,
                    badge: flag(map, "badge", &at)?,
                    text,
                    sort,
                    style: if v4 {
                        cell_style(map, &at)?
                    } else {
                        CellStyle::default()
                    },
                    sub: if v4 {
                        optional_text(map, "sub", &at)?.filter(|sub| !sub.is_empty())
                    } else {
                        None
                    },
                }
            }
            Some(value) => {
                let text = text_of(value, &at, false)?;
                Cell {
                    sort: SortKey::of_text(&text),
                    text,
                    color: Color::Default,
                    badge: false,
                    style: CellStyle::default(),
                    sub: None,
                }
            }
        };
        for part in std::iter::once(&cell.text).chain(&cell.sub) {
            if !part.is_empty() {
                haystack.push_str(&part.to_lowercase());
                haystack.push('\n');
            }
        }
        cells.push(cell);
    }
    let group = optional_text(map, "group", at)?.filter(|group| !group.is_empty());
    if let Some(group) = &group {
        haystack.push_str(&group.to_lowercase());
    }
    let row_actions = match field(map, "actions") {
        None => None,
        Some(Value::Array(ids)) => {
            let at = at.key("actions");
            let mut indexes = Vec::with_capacity(ids.len().min(MAX_ROW_ACTIONS));
            for (index, id) in ids.iter().enumerate() {
                let found = id
                    .as_str()
                    .and_then(|id| actions.iter().position(|action| action.id == id))
                    .ok_or_else(|| bad(&at.index(index), "the table has no action with this id"))?;
                if !indexes.contains(&found) {
                    indexes.push(found);
                }
            }
            Some(indexes)
        }
        Some(_) => return Err(bad(&at.key("actions"), "a list was expected")),
    };
    Ok(Row {
        key,
        cells,
        color: color(map, at, v4)?,
        group,
        detail: properties(map, "detail", at, v4)?,
        actions: row_actions,
        haystack,
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum RawAction {
    OpenHost(RawHost),
    Input(RawText),
    Command(RawId),
    OpenPanel(RawId),
    Notice(display::RawNotice),
    Header(Option<display::RawHeader>),
    Notify(display::RawNotify),
    // API 4:
    OpenSettings(RawEmpty),
    Copy(RawText),
    Publish(RawPublish),
    // API 5:
    SettingsFooter(Option<display::RawFooter>),
}

impl RawAction {
    fn v5(&self) -> bool {
        matches!(self, RawAction::SettingsFooter(_))
    }

    fn v4(&self) -> bool {
        match self {
            RawAction::OpenSettings(_) | RawAction::Copy(_) | RawAction::Publish(_) => true,
            RawAction::OpenHost(host) => host.target.is_some() || host.live.is_some(),
            _ => false,
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHost {
    name: String,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    connect: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    live: Option<bool>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEmpty {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPublish {
    channel: String,
    data: Value,
}

/// The longest text a `copy` puts into the clipboard (bytes).
pub const MAX_COPY: usize = 65_536;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawText {
    text: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RawId {
    id: String,
}

/// Whether `text` may go into the input editor: one line, at most `api::MAX_SEND` bytes, no
/// control or hidden characters.
pub fn input_text_ok(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_SEND && !text.chars().any(crate::cleantext::is_hidden)
}

/// Whether `text` may go into the clipboard: at most [`MAX_COPY`] bytes, no hidden characters
/// but line breaks and tabs.
pub fn copy_text_ok(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_COPY
        && text
            .chars()
            .all(|c| matches!(c, '\n' | '\t') || !crate::cleantext::is_hidden(c))
}

fn panel_actions(value: &Value, api: u32) -> Result<Vec<PanelAction>, OutputError> {
    let v4 = api >= 4;
    let root = At {
        parent: None,
        seg: Seg::Key("actions"),
    };
    let Value::Array(items) = value else {
        return Err(bad(&root, "a list was expected"));
    };
    if items.len() > MAX_ACTIONS {
        return Err(bad(&root, "more than 8 actions"));
    }
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let at = root.index(index);
        let raw: RawAction = serde_json::from_value(item.clone())
            .ok()
            .filter(|raw: &RawAction| (v4 || !raw.v4()) && (api >= 5 || !raw.v5()))
            .ok_or_else(|| bad(&at, "an unknown action or a field it does not know"))?;
        out.push(match raw {
            RawAction::OpenHost(host) => {
                let connect = match host.connect.as_deref() {
                    None | Some("ssh") => Connect::Ssh,
                    Some("tsh") => Connect::Tsh,
                    Some(_) => return Err(bad(&at, "a host connects with ssh or tsh")),
                };
                let target = match host.target.as_deref() {
                    None | Some("pane") => Target::Pane,
                    Some("split") => Target::Split,
                    Some("tab") => Target::Tab,
                    Some(_) => return Err(bad(&at, "a target is pane, split or tab")),
                };
                if !hosts::validate_host(&host.name)
                    || host
                        .user
                        .as_deref()
                        .is_some_and(|user| !hosts::validate_user(user))
                {
                    return Err(bad(&at, "the host or the user is not valid"));
                }
                PanelAction::OpenHost {
                    name: host.name,
                    user: host.user,
                    connect,
                    target,
                    live: host.live.unwrap_or(false),
                }
            }
            RawAction::OpenSettings(RawEmpty {}) => PanelAction::OpenSettings,
            RawAction::Copy(copy) => {
                if !copy_text_ok(&copy.text) {
                    return Err(bad(
                        &at,
                        "the text to copy is empty, larger than 64 KiB or holds control characters",
                    ));
                }
                PanelAction::Copy(copy.text)
            }
            RawAction::Publish(publish) => {
                if !super::valid_name(&publish.channel) {
                    return Err(bad(&at, "the name of a channel is not valid"));
                }
                let bytes = serde_json::to_vec(&publish.data).map_or(usize::MAX, |json| json.len());
                if bytes > super::channels::MAX_DATA {
                    return Err(bad(&at, "the data of a channel is larger than 16 KiB"));
                }
                PanelAction::Publish {
                    channel: publish.channel,
                    data: publish.data,
                }
            }
            RawAction::Input(input) => {
                if !input_text_ok(&input.text) {
                    return Err(bad(
                        &at,
                        "the text for the input is empty, too long or holds control characters",
                    ));
                }
                PanelAction::Input(input.text)
            }
            RawAction::Command(command) if super::valid_name(&command.id) => {
                PanelAction::Command(command.id)
            }
            RawAction::OpenPanel(panel) if super::valid_name(&panel.id) => {
                PanelAction::OpenPanel(panel.id)
            }
            RawAction::Command(_) | RawAction::OpenPanel(_) => {
                return Err(bad(&at, "the id is not a valid name"))
            }
            RawAction::Notice(raw) => {
                PanelAction::Notice(display::notice(raw).map_err(|what| bad(&at, what))?)
            }
            RawAction::Header(raw) => {
                PanelAction::Header(display::header(raw, api).map_err(|what| bad(&at, what))?)
            }
            RawAction::SettingsFooter(raw) => PanelAction::SettingsFooter(
                raw.map(display::footer)
                    .transpose()
                    .map_err(|what| bad(&at, what))?,
            ),
            RawAction::Notify(raw) => {
                PanelAction::Notify(display::desktop(raw).map_err(|what| bad(&at, what))?)
            }
        });
    }
    Ok(out)
}

/// What Patina tells a plugin about its sidebar (the `event` of a `panel` call).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The sidebar was opened, or the user asked to read it again.
    Open,
    /// A button.
    Click { id: String },
    /// A row was selected.
    Select { table: String, row: String },
    /// An action of a row.
    RowAction {
        table: String,
        row: String,
        action: String,
    },
    /// The filter field of a table with `filter_events` (after a pause in typing).
    Filter { table: String, text: String },
    /// An event of a form (`form.rs` builds it).
    Form(Value),
    /// What the user did in a layout tree (API 5).
    Layout(layout::LayoutEvent),
    /// API 5: the plugin asked to read the view again (`refresh_panel` in an answer, such as
    /// a timer's). Never started by the user.
    Refresh,
}

impl Event {
    /// The event as the plugin reads it.
    pub fn to_json(&self) -> Value {
        match self {
            Event::Open => serde_json::json!({"event": "open"}),
            Event::Click { id } => serde_json::json!({"event": "click", "id": id}),
            Event::Select { table, row } => {
                serde_json::json!({"event": "select", "table": table, "row": row})
            }
            Event::RowAction { table, row, action } => serde_json::json!({
                "event": "row_action", "table": table, "row": row, "action": action
            }),
            Event::Filter { table, text } => {
                serde_json::json!({"event": "filter", "table": table, "text": text})
            }
            Event::Form(value) => value.clone(),
            Event::Layout(event) => event.to_json(),
            Event::Refresh => serde_json::json!({"event": "refresh"}),
        }
    }

    /// Whether the user started it on purpose (opening the sidebar, a button, a row action,
    /// submitting a form): only an answer to such an event may run a command (and, with the
    /// files right, ask for a file dialog); a selection, a filter or a form change may not.
    pub fn user_started(&self) -> bool {
        match self {
            Event::Open | Event::Click { .. } | Event::RowAction { .. } => true,
            Event::Select { .. } | Event::Filter { .. } | Event::Refresh => false,
            Event::Form(value) => value.get("event") == Some(&Value::from("form_submit")),
            Event::Layout(event) => event.user_started(),
        }
    }

    /// A click in the sidebar itself: a button, tile or badge, a row action or a submit (not
    /// its opening). Only then may an answer put text into the clipboard.
    pub fn clicked(&self) -> bool {
        self.user_started() && !matches!(self, Event::Open)
    }

    /// Events that a newer one of the same kind replaces while they wait (the latest selection,
    /// filter text or form values count, not each step).
    pub fn replaces(&self, older: &Event) -> bool {
        match (self, older) {
            (Event::Open, Event::Open) => true,
            // One waiting refresh is enough; a waiting open reads the view anyway.
            (Event::Refresh | Event::Open, Event::Refresh) => true,
            (Event::Select { table: a, .. }, Event::Select { table: b, .. }) => a == b,
            (Event::Filter { table: a, .. }, Event::Filter { table: b, .. }) => a == b,
            (Event::Form(a), Event::Form(b)) => {
                a.get("event") == Some(&Value::from("form_change"))
                    && b.get("event") == a.get("event")
                    && a.get("form") == b.get("form")
            }
            (Event::Layout(a), Event::Layout(b)) => a.replaces(b),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree(value: Value) -> Result<Tree, String> {
        parse_tree(&value, 3).map_err(|error| error.message())
    }

    fn table_json(rows: usize) -> Value {
        let rows: Vec<Value> = (0..rows)
            .map(|index| {
                json!({
                    "key": format!("r{index}"),
                    "cells": [format!("host-{:05}", (index * 7919) % rows.max(1)), {"text": "open", "color": "danger", "badge": true}, index],
                    "group": if index % 3 == 0 { "North" } else { "South" },
                    "detail": [{"label": "Id", "value": index}],
                })
            })
            .collect();
        json!([{
            "type": "table", "id": "alarms", "search": true,
            "columns": [{"id": "name", "title": "Name", "width": 3}, {"id": "state", "title": "State"}, {"id": "n", "title": "#", "align": "right"}],
            "actions": [{"id": "ack", "label": "Acknowledge"}, {"id": "ssh", "label": "Connect", "style": "primary"}],
            "rows": rows,
        }])
    }

    #[test]
    fn a_full_tree_reads() {
        let value = json!([
            {"type": "text", "text": "Alarms\nsecond line", "style": "title"},
            {"type": "badges", "items": ["3 open", {"text": "1 critical", "color": "danger"}]},
            {"type": "properties", "items": [{"label": "Server", "value": "alarm.example.com"}]},
            {"type": "row", "children": [{"type": "button", "id": "reload", "label": "Reload"}, {"type": "button", "id": "ack-all", "label": "Ack all", "style": "danger"}]},
            {"type": "section", "title": "List", "children": [{"type": "divider"}]},
        ]);
        let tree = tree(value).unwrap();
        assert_eq!(tree.elements.len(), 5);
        assert!(
            matches!(&tree.elements[0], Element::Text { text, style: TextStyle::Title, .. } if text == "Alarms\nsecond line")
        );
        assert!(tree.has_button("ack-all") && !tree.has_button("nope"));
        let tree = parse_tree(&table_json(10), 3).unwrap();
        let table = tree.table("alarms").unwrap();
        assert_eq!(table.columns.len(), 3);
        assert_eq!(table.rows[1].cells[1].color, Color::Danger);
        assert!(table.rows[1].cells[1].badge);
        assert_eq!(table.rows[2].cells[2].sort, SortKey::Number(2.0));
        assert_eq!(table.rows[0].detail[0].value, "0");
        assert_eq!(table.actions_of(&table.rows[0]).len(), 2);
    }

    #[test]
    fn bad_trees_are_refused_with_the_place() {
        let cases = [
            (json!({"type": "text"}), "list of elements"),
            (json!([{"type": "blink"}]), "panel[0].type"),
            (json!([{"type": "text"}]), "panel[0].text"),
            (
                json!([{"type": "text", "text": "x", "color": "#ff0000"}]),
                "panel[0].color",
            ),
            (
                json!([{"type": "button", "id": "a b", "label": "x"}]),
                "panel[0].id",
            ),
            (
                json!([{"type": "button", "id": "a", "label": "x"}, {"type": "row", "children": [{"type": "button", "id": "a", "label": "y"}]}]),
                "panel[1].children[0].id",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": []}]),
                "panel[0].columns",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": [{"key": "1", "cells": ["x", "y"]}]}]),
                "panel[0].rows[0].cells",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": [{"key": "1"}, {"key": "1"}]}]),
                "panel[0].rows[1].key",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": [{"key": "1", "actions": ["nope"]}]}]),
                "panel[0].rows[0].actions[0]",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "sort": {"column": "b"}}]),
                "panel[0].sort.column",
            ),
            (
                json!([{"type": "text", "text": "x".repeat(MAX_TEXT + 1)}]),
                "panel[0].text",
            ),
        ];
        for (value, place) in cases {
            let error = tree(value.clone()).err().unwrap_or_default();
            assert!(error.contains(place), "{value}: {error}");
        }
        // Too deep.
        let mut deep = json!([{"type": "divider"}]);
        for _ in 0..=MAX_DEPTH + 1 {
            deep = json!([{"type": "row", "children": deep}]);
        }
        assert!(tree(deep).err().unwrap_or_default().contains("16"));
        // Too many elements.
        let many: Vec<Value> = (0..=MAX_ELEMENTS)
            .map(|_| json!({"type": "divider"}))
            .collect();
        assert!(tree(Value::Array(many)).is_err());
    }

    #[test]
    fn answers_carry_the_display_actions_of_api_3() {
        let answer = parse_answer(
            br#"{"actions": [
                {"notice": {"text": "Saved", "level": "warning", "action": {"label": "Show", "panel": "list"}}},
                {"header": {"text": "2 alarms", "icon": "bell", "level": "error"}},
                {"header": null},
                {"notify": {"title": "Alarm", "body": "Rack 4"}}
            ], "timers": [{"name": "poll", "every_secs": 30}]}"#,
            3,
        )
        .unwrap();
        assert!(answer.tree.is_none());
        let [PanelAction::Notice(notice), PanelAction::Header(Some(header)), PanelAction::Header(None), PanelAction::Notify(desktop)] =
            answer.actions.as_slice()
        else {
            panic!("{:?}", answer.actions);
        };
        assert_eq!(notice.text, "Saved");
        assert_eq!(notice.level, display::Level::Warning);
        assert_eq!(header.text, "2 alarms");
        assert_eq!(
            (desktop.title.as_str(), desktop.body.as_str()),
            ("Alarm", "Rack 4")
        );
        // Checked as in every other answer; the place is named.
        for (bad, place) in [
            (r#"{"actions": [{"notice": {"text": ""}}]}"#, "actions[0]"),
            (
                r#"{"actions": [{"input": {"text": "x"}}, {"notice": {"text": "x", "level": "loud"}}]}"#,
                "actions[1]",
            ),
            (
                r#"{"actions": [{"header": {"text": "x", "click": {"command": "../x"}}}]}"#,
                "actions[0]",
            ),
            (
                r#"{"actions": [{"notify": {"body": "no title"}}]}"#,
                "actions[0]",
            ),
        ] {
            let error = parse_answer(bad.as_bytes(), 3)
                .err()
                .map(|error| error.message());
            assert!(
                error.as_deref().is_some_and(|error| error.contains(place)),
                "{bad}: {error:?}"
            );
        }
    }

    #[test]
    fn answers_carry_a_tree_and_checked_actions() {
        let answer = parse_answer(
            br#"{"panel": [{"type": "divider"}], "actions": [
                {"open_host": {"name": "db-1.example.com", "user": "ops"}},
                {"input": {"text": "systemctl status nginx"}},
                {"command": {"id": "refresh"}},
                {"open_panel": {"id": "filters"}}
            ], "later": 1}"#,
            3,
        )
        .unwrap();
        assert!(answer.tree.is_some());
        assert_eq!(
            answer.actions,
            [
                PanelAction::OpenHost {
                    name: "db-1.example.com".into(),
                    user: Some("ops".into()),
                    connect: Connect::Ssh,
                    target: Target::Pane,
                    live: false,
                },
                PanelAction::Input("systemctl status nginx".into()),
                PanelAction::Command("refresh".into()),
                PanelAction::OpenPanel("filters".into()),
            ]
        );
        assert!(parse_answer(b"{}", 3).unwrap().tree.is_none());
        for bad in [
            r#"{"actions": [{"open_host": {"name": "-oProxyCommand=x"}}]}"#,
            r#"{"actions": [{"open_host": {"name": "h", "user": "a b"}}]}"#,
            r#"{"actions": [{"open_host": {"name": "h", "connect": "telnet"}}]}"#,
            r#"{"actions": [{"input": {"text": "rm -rf /\n"}}]}"#,
            r#"{"actions": [{"input": {"text": ""}}]}"#,
            r#"{"actions": [{"send": {"text": "x"}}]}"#,
            r#"{"actions": [{"command": {"id": "../x"}}]}"#,
            r#"{"actions": [{"input": {"text": "x", "enter": true}}]}"#,
            "[1]",
            "not json",
        ] {
            assert!(
                matches!(
                    parse_answer(bad.as_bytes(), 3),
                    Err(OutputError::Invalid(_))
                ),
                "{bad}"
            );
        }
        let nine = format!(
            r#"{{"actions": [{}]}}"#,
            [r#"{"command": {"id": "a"}}"#; 9].join(",")
        );
        assert!(parse_answer(nine.as_bytes(), 3).is_err());
        assert_eq!(
            parse_answer(br#"{"error": "server down"}"#, 3).err(),
            Some(OutputError::Reported("server down".into()))
        );
        // `null` is a member left out, as in the answers of every other call (serializers of
        // many languages write it for an empty optional field).
        let answer = parse_answer(
            br#"{"panel": [{"type": "divider"}], "actions": null, "error": null}"#,
            3,
        )
        .unwrap();
        assert!(answer.tree.is_some() && answer.actions.is_empty());
        assert!(parse_answer(br#"{"panel": null}"#, 3)
            .unwrap()
            .tree
            .is_none());
    }

    #[test]
    fn rows_sort_filter_and_group() {
        let tree = parse_tree(&table_json(9), 3).unwrap();
        let table = tree.table("alarms").unwrap();
        let none = HashSet::new();
        let lines = arrange(table, None, "", &none);
        // North: rows 0, 3, 6; South: the rest.
        assert_eq!(
            lines[0],
            Line::Group {
                name: "North".into(),
                count: 3,
                collapsed: false
            }
        );
        assert_eq!(lines[1..4], [Line::Row(0), Line::Row(3), Line::Row(6)]);
        // Descending by the number column.
        let sort = Some(Sort {
            column: 2,
            descending: true,
        });
        let lines = arrange(table, sort, "", &none);
        assert_eq!(lines[1..4], [Line::Row(6), Line::Row(3), Line::Row(0)]);
        // The filter looks into cells and groups, without case.
        let lines = arrange(table, None, "SOUTH", &none);
        assert_eq!(lines.len(), 7);
        let lines = arrange(table, None, "host-00007", &none);
        assert_eq!(lines.len(), 2);
        // A collapsed group shows only its heading.
        let folded: HashSet<String> = ["South".to_owned()].into();
        let lines = arrange(table, None, "", &folded);
        assert_eq!(lines.len(), 5);
        assert!(matches!(
            lines[4],
            Line::Group {
                collapsed: true,
                count: 6,
                ..
            }
        ));
        // Numbers come before texts, texts without case.
        assert_eq!(
            SortKey::of_text("10").cmp(&SortKey::of_text("9")),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            SortKey::of_text("b").cmp(&SortKey::of_text("A")),
            std::cmp::Ordering::Greater
        );
    }

    #[test]
    fn many_rows_read_and_arrange_quickly() {
        let value = table_json(2_000);
        let bytes = serde_json::to_vec(&json!({ "panel": value })).unwrap();
        let start = std::time::Instant::now();
        let answer = parse_answer(&bytes, 3).unwrap();
        let parsed = start.elapsed();
        let tree = answer.tree.unwrap();
        let table = tree.table("alarms").unwrap();
        let start = std::time::Instant::now();
        let lines = arrange(
            table,
            Some(Sort {
                column: 0,
                descending: false,
            }),
            "host-0",
            &HashSet::new(),
        );
        let arranged = start.elapsed();
        assert!(lines.len() > 1000);
        eprintln!("2000 rows: parsed in {parsed:?}, sorted and filtered in {arranged:?}");
        // Generous bounds for a debug build on a busy machine.
        assert!(parsed.as_secs_f64() < 5.0, "{parsed:?}");
        assert!(arranged.as_secs_f64() < 1.0, "{arranged:?}");
        // The most rows a panel may have pass, one more does not.
        let rows: Vec<Value> = (0..=MAX_ROWS).map(|index| json!({"key": index})).collect();
        let big = json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": rows}]);
        assert!(tree_err(&big).contains("100000"));
    }

    #[test]
    fn badges_and_properties_count_as_elements() {
        // Every badge and property is laid out on every frame: a million of them hang the
        // window, so they count against the elements of a tree.
        let badges = json!([{"type": "badges", "items": vec!["a"; MAX_ELEMENTS]}]);
        assert!(tree_err(&badges).contains("10000"), "{}", tree_err(&badges));
        let lists: Vec<Value> = (0..MAX_ELEMENTS / MAX_PROPERTIES + 1)
            .map(|_| json!({"type": "properties", "items": vec![json!({"label": "a"}); MAX_PROPERTIES]}))
            .collect();
        assert!(tree_err(&Value::Array(lists)).contains("10000"));
        let fits = json!([{"type": "badges", "items": vec!["a"; MAX_ELEMENTS - 1]}]);
        assert!(parse_tree(&fits, 3).is_ok());
    }

    fn tree_err(value: &Value) -> String {
        parse_tree(value, 3)
            .err()
            .map(|e| e.message())
            .unwrap_or_default()
    }

    /// A tree with every part of API 4.
    fn v4_tree() -> Value {
        json!([
            {"type": "text", "text": "Alarms", "color": "purple"},
            {"type": "tiles", "items": [
                {"id": "critical", "label": "Critical", "value": 3, "color": "orange"},
                {"label": "Minor", "value": "12", "color": "yellow"},
            ]},
            {"type": "badges", "items": [{"text": "open", "id": "only-open", "color": "orange"}, "plain"]},
            {"type": "row", "children": [
                {"type": "button", "id": "ack", "label": "Ack all", "color": "purple", "variant": "soft"},
                {"type": "button", "id": "off", "label": "Off", "disabled": true},
            ]},
            {"type": "table", "id": "t", "expandable": true, "detail_columns": 3,
                "columns": [{"id": "a", "title": "Host"}],
                "actions": [{"id": "go", "label": "Go", "variant": "ghost", "disabled": true}],
                "rows": [{"key": "k", "cells": [{"text": "db-1", "style": ["bold", "mono"], "sub": "10.0.0.1"}],
                    "detail": [{"label": "Since", "value": "10:42", "color": "yellow"}]}]},
        ])
    }

    #[test]
    fn api_4_trees_have_colours_buttons_tiles_cells_and_unfolding_rows() {
        let tree = parse_tree(&v4_tree(), 4).unwrap();
        let Element::Tiles(tiles) = &tree.elements[1] else {
            panic!("no tiles");
        };
        assert_eq!(
            (
                tiles[0].id.as_deref(),
                tiles[0].value.as_str(),
                tiles[0].color
            ),
            (Some("critical"), "3", Color::Orange)
        );
        assert_eq!(
            (tiles[1].id.as_deref(), tiles[1].color),
            (None, Color::Yellow)
        );
        // Tiles and badges with an id are clicked like buttons; a dimmed button is not.
        assert!(tree.has_button("critical") && tree.has_button("only-open"));
        assert!(tree.has_button("ack") && !tree.has_button("off"));
        let Element::Row(buttons) = &tree.elements[3] else {
            panic!("no row");
        };
        let Element::Button(ack) = &buttons[0] else {
            panic!("no button");
        };
        assert_eq!(
            ack.look,
            Look {
                color: Some(Color::Purple),
                variant: Variant::Soft,
                disabled: false
            }
        );
        let table = tree.table("t").unwrap();
        assert!(table.expandable && table.tall);
        assert_eq!(table.detail_columns, 3);
        assert!(table.actions[0].look.disabled);
        let cell = &table.rows[0].cells[0];
        assert_eq!(
            cell.style,
            CellStyle {
                bold: true,
                dim: false,
                mono: true
            }
        );
        assert_eq!(cell.sub.as_deref(), Some("10.0.0.1"));
        // The second line is found by the filter too.
        let lines = arrange(table, None, "10.0.0", &HashSet::new());
        assert_eq!(lines, [Line::Row(0)]);
        // The same tree from an older plugin: an unknown type, and an unknown colour.
        assert!(tree_err(&v4_tree()).contains("unknown colour"));
        let tiles = json!([v4_tree()[1].clone()]);
        assert!(tree_err(&tiles).contains("unknown element type"));
        let colour = json!([{"type": "text", "text": "x", "color": "yellow"}]);
        assert!(tree_err(&colour).contains("unknown colour"));
        // Its new keys are not read there: the tree reads as before.
        let old = json!([
            {"type": "badges", "items": [{"text": "open", "id": "x"}]},
            {"type": "button", "id": "b", "label": "B", "disabled": true, "variant": "nope"},
            {"type": "table", "id": "t", "expandable": true, "detail_columns": 9,
                "columns": [{"id": "a"}],
                "rows": [{"key": "k", "cells": [{"text": "x", "style": "nope", "sub": "y"}]}]},
        ]);
        let tree = parse_tree(&old, 3).unwrap();
        assert!(tree.has_button("b") && !tree.has_button("x"));
        let table = tree.table("t").unwrap();
        assert!(!table.expandable && !table.tall && table.rows[0].cells[0].sub.is_none());
        // Strict in API 4.
        for (bad, problem) in [
            (
                json!([{"type": "button", "id": "b", "label": "B", "variant": "nope"}]),
                "unknown variant",
            ),
            (
                json!([{"type": "button", "id": "b", "label": "B", "disabled": 1}]),
                "true or false",
            ),
            (
                json!([{"type": "tiles", "items": [{"label": "no value"}]}]),
                "required text",
            ),
            (
                json!([{"type": "tiles", "items": [{"id": "a", "value": 1}, {"id": "a", "value": 2}]}]),
                "same id",
            ),
            (
                json!([{"type": "button", "id": "a", "label": "A"}, {"type": "badges", "items": [{"text": "a", "id": "a"}]}]),
                "same id",
            ),
            (
                json!([{"type": "tiles", "items": vec![json!({"value": 1}); MAX_PROPERTIES + 1]}]),
                "200 tiles",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "detail_columns": 5}]),
                "1 to 4",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": [{"key": "k", "cells": [{"text": "x", "style": ["bold", "pink"]}]}]}]),
                "unknown style",
            ),
            (
                json!([{"type": "table", "id": "t", "columns": [{"id": "a"}], "rows": [{"key": "k", "cells": [{"text": "x", "style": ["bold", "dim", "mono", "bold"]}]}]}]),
                "unknown style",
            ),
        ] {
            let error = parse_tree(&bad, 4)
                .err()
                .map(|e| e.message())
                .unwrap_or_default();
            assert!(error.contains(problem), "{bad}: {error}");
        }
    }

    #[test]
    fn api_4_answers_open_settings_copy_publish_and_place_hosts() {
        let actions = br#"{"actions": [
            {"open_settings": {}},
            {"copy": {"text": "10.0.0.1\nline two"}},
            {"publish": {"channel": "alarms", "data": {"count": 2}}},
            {"open_host": {"name": "db-1.example.com", "target": "tab", "live": true}}
        ]}"#;
        let answer = parse_answer(actions, 4).unwrap();
        assert_eq!(
            answer.actions,
            [
                PanelAction::OpenSettings,
                PanelAction::Copy(
                    "10.0.0.1
line two"
                        .into()
                ),
                PanelAction::Publish {
                    channel: "alarms".into(),
                    data: json!({"count": 2})
                },
                PanelAction::OpenHost {
                    name: "db-1.example.com".into(),
                    user: None,
                    connect: Connect::Ssh,
                    target: Target::Tab,
                    live: true,
                },
            ]
        );
        // An older plugin knows none of them: the answer is refused whole, as before.
        for one in [
            r#"{"open_settings": {}}"#,
            r#"{"copy": {"text": "x"}}"#,
            r#"{"publish": {"channel": "alarms", "data": 1}}"#,
            r#"{"open_host": {"name": "db-1.example.com", "target": "pane"}}"#,
            r#"{"open_host": {"name": "db-1.example.com", "live": false}}"#,
        ] {
            let answer = format!(r#"{{"actions": [{one}]}}"#);
            assert!(parse_answer(answer.as_bytes(), 3).is_err(), "{one}");
            assert!(parse_answer(answer.as_bytes(), 4).is_ok(), "{one}");
        }
        for bad in [
            r#"{"open_settings": {"page": "x"}}"#,
            r#"{"copy": {"text": ""}}"#,
            r#"{"copy": {"text": "a[31m"}}"#,
            r#"{"publish": {"channel": "other.alarms", "data": 1}}"#,
            r#"{"publish": {"channel": "alarms"}}"#,
            r#"{"open_host": {"name": "db-1.example.com", "target": "window"}}"#,
            r#"{"open_host": {"name": "db-1.example.com", "live": "yes"}}"#,
        ] {
            let answer = format!(r#"{{"actions": [{bad}]}}"#);
            assert!(parse_answer(answer.as_bytes(), 4).is_err(), "{bad}");
        }
        let long = json!({"actions": [{"copy": {"text": "x".repeat(MAX_COPY + 1)}}]}).to_string();
        assert!(parse_answer(long.as_bytes(), 4).is_err());
        let fits = json!({"actions": [{"copy": {"text": "x".repeat(MAX_COPY)}}]}).to_string();
        assert!(parse_answer(fits.as_bytes(), 4).is_ok());
    }

    /// A plugin built with the SDK keeps to the SDK's limits: they must be these.
    #[test]
    fn the_sdk_knows_the_limits_of_sidebars() {
        use crate::plugin::api::sdk_limits as sdk;
        assert_eq!(sdk::MAX_PANELS, MAX_PANELS);
        assert_eq!(sdk::MAX_PANEL_ANSWER, MAX_ANSWER);
        assert_eq!(sdk::MAX_PANEL_ELEMENTS, MAX_ELEMENTS);
        assert_eq!(sdk::MAX_PANEL_DEPTH, MAX_DEPTH);
        assert_eq!(sdk::MAX_PANEL_ROWS, MAX_ROWS);
        assert_eq!(sdk::MAX_PANEL_COLUMNS, MAX_COLUMNS);
        assert_eq!(sdk::MAX_PANEL_TEXT, MAX_TEXT);
        assert_eq!(sdk::MAX_PANEL_ACTIONS, MAX_ACTIONS);
    }

    #[test]
    fn the_fuzz_seed_is_a_good_answer() {
        let seed = include_bytes!("../../fuzz/corpus/plugin_ui_tree/panels-seed");
        let answer = parse_answer(seed, 3).unwrap();
        assert_eq!(answer.actions.len(), 4);
        let tree = answer.tree.unwrap();
        assert_eq!(tree.table("alarms").unwrap().rows.len(), 3);
    }

    #[test]
    fn the_api_4_fuzz_seed_is_a_good_answer_of_api_4_only() {
        let seed = include_bytes!("../../fuzz/corpus/plugin_ui_tree/v4-seed");
        let answer = parse_answer(seed, 4).unwrap();
        assert_eq!(answer.actions.len(), 5);
        assert!(answer.tree.unwrap().table("t").unwrap().expandable);
        assert!(parse_answer(seed, 3).is_err());
    }

    #[test]
    fn events_read_as_the_plugin_api_says() {
        assert_eq!(Event::Open.to_json(), json!({"event": "open"}));
        assert_eq!(
            Event::RowAction {
                table: "t".into(),
                row: "r1".into(),
                action: "ack".into()
            }
            .to_json(),
            json!({"event": "row_action", "table": "t", "row": "r1", "action": "ack"})
        );
        let select = |row: &str| Event::Select {
            table: "t".into(),
            row: row.into(),
        };
        assert!(select("b").replaces(&select("a")));
        assert!(!Event::Click { id: "x".into() }.replaces(&Event::Click { id: "x".into() }));
        let change = Event::Form(json!({"event": "form_change", "form": "f", "values": {}}));
        let submit = Event::Form(json!({"event": "form_submit", "form": "f", "values": {}}));
        assert!(change.replaces(&change.clone()));
        assert!(!submit.replaces(&submit.clone()) && !change.replaces(&submit));
        assert!(submit.user_started() && !change.user_started());
        assert!(Event::Open.user_started() && !select("a").user_started());
    }
}
