// SPDX-License-Identifier: GPL-3.0-or-later
//! Forms of plugin sidebars (API 3): a plugin describes the fields of an editor as a JSON node
//! (`{"type":"form","id":…,"fields":[…]}`) and Patina draws it in its own style
//! (`plugin_form_view.rs`), keeps what the user types ([`FormState`]) and hands the values back
//! as an event (`form_change`, `form_submit`, `form_cancel`).
//!
//! Field types: text, number (min/max/step), switch, select, date, time, datetime (ISO 8601,
//! typed and checked), list (each entry a single value or a small form of its own, optionally
//! with an on/off eye and an invert toggle per entry, as filter editors need) and label (text
//! only). API 4 adds a multiple choice (`multiselect`), a segmented choice with colour dots
//! (`segment`) and `inline` fields that sit beside the one before them. The limits are generous and only keep a broken or hostile tree from exhausting memory
//! or the stack; nothing here panics on any input.
//!
//! Plain Rust without iced, so the fuzz crate compiles it too.

use serde_json::{json, Map, Value as Json};

use crate::i18n::{count_text, fill, tr};

/// All fields of a form, the fields of list entries included.
pub const MAX_FIELDS: usize = 500;
/// Lists inside lists, at most this deep.
pub const MAX_DEPTH: usize = 4;
/// Entries of one list.
pub const MAX_ENTRIES: usize = 5_000;
/// Entries of all lists of a tree together (values a plugin sends).
pub const MAX_TOTAL_ENTRIES: usize = 50_000;
/// Options of a select.
pub const MAX_OPTIONS: usize = 1_000;
/// An id (form, field, option value), in characters.
pub const MAX_ID: usize = 64;
/// A label, hint, placeholder or option label, in characters.
pub const MAX_LABEL: usize = 1_000;
/// A text value, in characters (also the most a field's `max_length` may say).
pub const MAX_VALUE: usize = 65_536;

/// A form as the plugin described it.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub id: String,
    pub title: String,
    pub fields: Vec<Field>,
    /// The label of the submit button (`Some("")`: the default one; `None`: no button).
    pub submit: Option<String>,
    /// The label of the cancel button (`Some("")`: the default one; `None`: no button).
    pub cancel: Option<String>,
    /// Every change is an event (`form_change`), not only a submit.
    pub live: bool,
}

/// One field. Labels have an empty `id` unless the plugin gives one.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub required: bool,
    pub kind: Kind,
    /// The value the plugin sent (or the empty one).
    pub initial: Value,
    /// Drawn beside the field before it (API 4).
    pub inline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateKind {
    /// `YYYY-MM-DD`
    Date,
    /// `HH:MM` or `HH:MM:SS`
    Time,
    /// `YYYY-MM-DDTHH:MM[:SS]` (local time, no offset)
    DateTime,
}

impl DateKind {
    /// The format as shown to the user.
    pub fn format(self) -> &'static str {
        match self {
            DateKind::Date => "YYYY-MM-DD",
            DateKind::Time => "HH:MM",
            DateKind::DateTime => "YYYY-MM-DDTHH:MM",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// Text only (the label), no value.
    Label,
    Text {
        placeholder: String,
        /// In characters.
        max_length: usize,
    },
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
    },
    Switch,
    /// (value, label) pairs.
    Select {
        options: Vec<(String, String)>,
    },
    /// Any number of the options (API 4).
    Multi {
        options: Vec<(String, String)>,
    },
    /// One of the options as buttons side by side (API 4), each with the name of a theme
    /// colour for its dot (empty: none).
    Segment {
        options: Vec<(String, String)>,
        colors: Vec<String>,
    },
    Date(DateKind),
    List {
        /// The fields of an entry; one field with an empty id when `single`.
        item: Vec<Field>,
        /// Each entry is a bare value, not an object of fields.
        single: bool,
        /// An eye per entry switches it on and off.
        toggle: bool,
        /// An invert toggle per entry.
        invert: bool,
        max_items: usize,
        /// The label of the add button (empty: the default one).
        add_label: String,
    },
}

/// What a field holds. Numbers and dates are kept as typed (text) and checked when shown and
/// submitted.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    None,
    Text(String),
    Switch(bool),
    /// The index of the chosen option (a select or a segment).
    Select(Option<usize>),
    /// One flag per option of a multiple choice.
    Multi(Vec<bool>),
    List(Vec<Entry>),
}

/// An entry of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub enabled: bool,
    pub invert: bool,
    /// One value per field of the list's `item`.
    pub values: Vec<Value>,
}

/// Where a field is: its index in the form, then for a field inside a list entry the entry's
/// index and the field's index in the entry, and so on.
pub type Path = Vec<usize>;

/// What the user does in a form.
#[derive(Clone, Debug, PartialEq)]
pub enum FormMsg {
    /// A text, number or date field was edited.
    Edit(Path, String),
    /// The "−" (false) or "+" (true) of a number.
    Step(Path, bool),
    Switch(Path, bool),
    Select(Path, usize),
    /// Turns an option of a multiple choice on or off.
    Toggle(Path, usize),
    /// A new entry at the end of the list at the path.
    Add(Path),
    Remove(Path, usize),
    /// Moves an entry one up (true) or down (false).
    Move(Path, usize, bool),
    Enabled(Path, usize, bool),
    Invert(Path, usize, bool),
    Submit,
    Cancel,
}

/// The user's values of a form and whether the checks are shown in full.
#[derive(Clone, Debug, PartialEq)]
pub struct FormState {
    pub values: Vec<Value>,
    /// After a submit with problems, "required" is shown on empty fields too.
    pub show_required: bool,
    /// The fields the values belong to (to keep them across a refresh).
    base: Vec<Field>,
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

struct Budget {
    fields: usize,
    entries: usize,
    /// The plugin's API: the field types of API 4 only from API 4 on.
    api: u32,
}

/// The colour names of a segment's dots (the theme colours of `ui.rs`).
pub const COLORS: [&str; 10] = [
    "default", "dim", "accent", "success", "warning", "danger", "info", "yellow", "orange",
    "purple",
];

/// `message` (translated) with the field it is about.
fn problem(path: &str, message: &str) -> String {
    if path.is_empty() {
        message.to_owned()
    } else {
        fill(
            tr("field {field}: {problem}"),
            &[("field", path), ("problem", message)],
        )
    }
}

/// A one-line id: 1 to [`MAX_ID`] characters, no white space at either end, nothing hidden.
fn valid_id(id: &str) -> bool {
    super::repo::one_line(id, MAX_ID)
}

/// A label or hint: line breaks stay, other hidden characters go.
fn label_text(node: &Map<String, Json>, key: &str, path: &str) -> Result<String, String> {
    match node.get(key) {
        None | Some(Json::Null) => Ok(String::new()),
        Some(Json::String(raw)) if raw.chars().count() <= MAX_LABEL => Ok(raw
            .lines()
            .map(crate::cleantext::one_line)
            .collect::<Vec<_>>()
            .join("\n")),
        Some(_) => Err(problem(
            path,
            tr("a label or hint is no text of at most 1,000 characters"),
        )),
    }
}

fn number(node: &Map<String, Json>, key: &str) -> Option<f64> {
    node.get(key)
        .and_then(Json::as_f64)
        .filter(|n| n.is_finite())
}

/// Parses a form node of a plugin of API `api`. Every limit is checked; the error says which
/// field is wrong.
pub fn parse(value: &Json, api: u32) -> Result<Form, String> {
    let Some(node) = value.as_object() else {
        return Err(tr("a form is no JSON object").to_owned());
    };
    if node.get("type").and_then(Json::as_str) != Some("form") {
        return Err(tr("a form needs the type form").to_owned());
    }
    let id = node.get("id").and_then(Json::as_str).unwrap_or_default();
    if !valid_id(id) {
        return Err(tr("a form needs an id of 1 to 64 characters").to_owned());
    }
    let button = |key: &str, default: bool| match node.get(key) {
        None | Some(Json::Null) => Ok(default.then(String::new)),
        Some(Json::Bool(on)) => Ok(on.then(String::new)),
        Some(Json::String(label)) if valid_id(label) => Ok(Some(label.clone())),
        Some(_) => Err(tr("a button label is no text of at most 64 characters").to_owned()),
    };
    let mut budget = Budget {
        fields: 0,
        entries: 0,
        api,
    };
    Ok(Form {
        id: id.to_owned(),
        title: label_text(node, "title", "")?,
        fields: fields(node.get("fields"), "", 0, &mut budget)?,
        submit: button("submit", true)?,
        cancel: button("cancel", false)?,
        live: node.get("live").and_then(Json::as_bool).unwrap_or(false),
    })
}

fn fields(
    list: Option<&Json>,
    parent: &str,
    depth: usize,
    budget: &mut Budget,
) -> Result<Vec<Field>, String> {
    let Some(list) = list.and_then(Json::as_array) else {
        return Err(problem(parent, tr("the fields are no JSON array")));
    };
    let mut out: Vec<Field> = Vec::with_capacity(list.len().min(MAX_FIELDS));
    for (index, node) in list.iter().enumerate() {
        budget.fields += 1;
        if budget.fields > MAX_FIELDS {
            return Err(fill(
                tr("a form holds at most {max} fields"),
                &[("max", &MAX_FIELDS.to_string())],
            ));
        }
        let field = field(node, parent, index, depth, budget)?;
        if field.kind != Kind::Label && out.iter().any(|other| other.id == field.id) {
            let path = join(parent, &field.id);
            return Err(problem(&path, tr("the id is used twice")));
        }
        out.push(field);
    }
    Ok(out)
}

fn join(parent: &str, id: &str) -> String {
    if parent.is_empty() {
        id.to_owned()
    } else {
        format!("{parent}.{id}")
    }
}

fn field(
    node: &Json,
    parent: &str,
    index: usize,
    depth: usize,
    budget: &mut Budget,
) -> Result<Field, String> {
    let fallback = join(parent, &format!("#{}", index + 1));
    let Some(node) = node.as_object() else {
        return Err(problem(&fallback, tr("a field is no JSON object")));
    };
    let kind_name = node.get("type").and_then(Json::as_str).unwrap_or_default();
    let id = node.get("id").and_then(Json::as_str).unwrap_or_default();
    let path = if id.is_empty() {
        fallback
    } else {
        join(parent, id)
    };
    if !(valid_id(id) || id.is_empty() && kind_name == "label") {
        return Err(problem(
            &path,
            tr("a field needs an id of 1 to 64 characters"),
        ));
    }
    let label = label_text(node, "label", &path)?;
    let hint = label_text(node, "hint", &path)?;
    let required = node
        .get("required")
        .and_then(Json::as_bool)
        .unwrap_or(false);
    let kind = match kind_name {
        "label" => Kind::Label,
        "text" => {
            let max_length = match node.get("max_length") {
                None => MAX_VALUE,
                Some(max) => max
                    .as_u64()
                    .filter(|max| (1..=MAX_VALUE as u64).contains(max))
                    .ok_or_else(|| problem(&path, tr("max_length is no number from 1 to 65,536")))?
                    as usize,
            };
            Kind::Text {
                placeholder: label_text(node, "placeholder", &path)?,
                max_length,
            }
        }
        "number" => {
            let (min, max) = (number(node, "min"), number(node, "max"));
            let step = number(node, "step").unwrap_or(1.0);
            if min.zip(max).is_some_and(|(min, max)| min > max) || step <= 0.0 {
                return Err(problem(
                    &path,
                    tr("min is above max, or step is not above 0"),
                ));
            }
            Kind::Number { min, max, step }
        }
        "switch" => Kind::Switch,
        "select" => Kind::Select {
            options: options(node, &path)?,
        },
        "multiselect" if budget.api >= 4 => Kind::Multi {
            options: options(node, &path)?,
        },
        "segment" if budget.api >= 4 => {
            let options = options(node, &path)?;
            let mut colors = Vec::with_capacity(options.len());
            for option in node
                .get("options")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
            {
                colors.push(match option.get("color") {
                    None | Some(Json::Null) => String::new(),
                    Some(Json::String(name)) if COLORS.contains(&name.as_str()) => name.clone(),
                    Some(_) => return Err(problem(&path, tr("an unknown colour"))),
                });
            }
            Kind::Segment { options, colors }
        }
        "date" => Kind::Date(DateKind::Date),
        "time" => Kind::Date(DateKind::Time),
        "datetime" => Kind::Date(DateKind::DateTime),
        "list" => list_kind(node, &path, depth, budget)?,
        _ => return Err(problem(&path, tr("unknown field type"))),
    };
    let initial = initial(&kind, node.get("value"), &path, budget)?;
    Ok(Field {
        id: id.to_owned(),
        label,
        hint,
        required,
        kind,
        initial,
        inline: budget.api >= 4 && node.get("inline").and_then(Json::as_bool) == Some(true),
    })
}

fn options(node: &Map<String, Json>, path: &str) -> Result<Vec<(String, String)>, String> {
    let bad = || {
        problem(
            path,
            tr("a select needs 1 to 1,000 options, each value once"),
        )
    };
    let list = node
        .get("options")
        .and_then(Json::as_array)
        .ok_or_else(bad)?;
    if list.is_empty() || list.len() > MAX_OPTIONS {
        return Err(bad());
    }
    let mut out: Vec<(String, String)> = Vec::with_capacity(list.len());
    for option in list {
        let (value, label) = match option {
            Json::String(value) => (value.clone(), value.clone()),
            Json::Object(option) => {
                let value = option.get("value").and_then(Json::as_str).ok_or_else(bad)?;
                let label = label_text(option, "label", path)?;
                let label = if label.is_empty() {
                    value.to_owned()
                } else {
                    label
                };
                (value.to_owned(), label)
            }
            _ => return Err(bad()),
        };
        if value.chars().count() > MAX_LABEL || out.iter().any(|(other, _)| *other == value) {
            return Err(bad());
        }
        out.push((value, crate::cleantext::one_line(&label)));
    }
    Ok(out)
}

fn list_kind(
    node: &Map<String, Json>,
    path: &str,
    depth: usize,
    budget: &mut Budget,
) -> Result<Kind, String> {
    if depth + 1 > MAX_DEPTH {
        return Err(fill(
            tr("lists nest at most {max} deep"),
            &[("max", &MAX_DEPTH.to_string())],
        ));
    }
    let (item, single) = match (node.get("item"), node.get("fields")) {
        (Some(item), None) => {
            // A single value: the item is a field without an id of its own.
            let mut item = item.clone();
            if let Some(object) = item.as_object_mut() {
                object.insert("id".into(), Json::String("value".into()));
            }
            let mut field = field(&item, path, 0, depth + 1, budget)?;
            field.id = String::new();
            if field.kind == Kind::Label {
                return Err(problem(path, tr("a list needs either item or fields")));
            }
            (vec![field], true)
        }
        (None, Some(list)) => {
            let item = fields(Some(list), path, depth + 1, budget)?;
            if item.iter().all(|field| field.kind == Kind::Label) {
                return Err(problem(path, tr("a list needs either item or fields")));
            }
            (item, false)
        }
        _ => return Err(problem(path, tr("a list needs either item or fields"))),
    };
    let max_items = match node.get("max_items") {
        None => MAX_ENTRIES,
        Some(max) => max
            .as_u64()
            .filter(|max| (1..=MAX_ENTRIES as u64).contains(max))
            .ok_or_else(|| problem(path, tr("max_items is no number from 1 to 5,000")))?
            as usize,
    };
    Ok(Kind::List {
        item,
        single,
        toggle: node.get("toggle").and_then(Json::as_bool).unwrap_or(false),
        invert: node.get("invert").and_then(Json::as_bool).unwrap_or(false),
        max_items,
        add_label: label_text(node, "add_label", path)?,
    })
}

/// The empty value of a field of `kind`.
fn empty(kind: &Kind) -> Value {
    match kind {
        Kind::Label => Value::None,
        Kind::Text { .. } | Kind::Number { .. } | Kind::Date(_) => Value::Text(String::new()),
        Kind::Switch => Value::Switch(false),
        Kind::Select { .. } | Kind::Segment { .. } => Value::Select(None),
        Kind::Multi { options } => Value::Multi(vec![false; options.len()]),
        Kind::List { .. } => Value::List(Vec::new()),
    }
}

/// The options of a choice of one (a select or a segment).
fn single_options(kind: &Kind) -> Option<&[(String, String)]> {
    match kind {
        Kind::Select { options } | Kind::Segment { options, .. } => Some(options),
        _ => None,
    }
}

/// The value a plugin sent for a field (`null` or missing: the empty one).
fn initial(
    kind: &Kind,
    value: Option<&Json>,
    path: &str,
    budget: &mut Budget,
) -> Result<Value, String> {
    let bad = || problem(path, tr("the value does not fit the field"));
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(empty(kind));
    };
    Ok(match kind {
        Kind::Label => Value::None,
        Kind::Text { .. } | Kind::Date(_) => {
            let text = value.as_str().ok_or_else(bad)?;
            if text.chars().count() > MAX_VALUE {
                return Err(bad());
            }
            Value::Text(text.to_owned())
        }
        Kind::Number { .. } => match value {
            Json::Number(n) => Value::Text(n.to_string()),
            _ => return Err(bad()),
        },
        Kind::Switch => Value::Switch(value.as_bool().ok_or_else(bad)?),
        Kind::Select { options } | Kind::Segment { options, .. } => {
            let chosen = value.as_str().ok_or_else(bad)?;
            Value::Select(Some(
                options
                    .iter()
                    .position(|(option, _)| option == chosen)
                    .ok_or_else(bad)?,
            ))
        }
        Kind::Multi { options } => {
            let mut chosen = vec![false; options.len()];
            for value in value.as_array().ok_or_else(bad)? {
                let value = value.as_str().ok_or_else(bad)?;
                let index = options
                    .iter()
                    .position(|(option, _)| option == value)
                    .ok_or_else(bad)?;
                chosen[index] = true;
            }
            Value::Multi(chosen)
        }
        Kind::List {
            item,
            single,
            toggle,
            invert,
            max_items,
            ..
        } => {
            let list = value.as_array().ok_or_else(bad)?;
            budget.entries += list.len();
            if list.len() > *max_items || budget.entries > MAX_TOTAL_ENTRIES {
                return Err(problem(path, tr("too many entries")));
            }
            let mut entries = Vec::with_capacity(list.len());
            for entry in list {
                let (enabled, inverted, inner) = if *toggle || *invert {
                    let wrapped = entry.as_object().ok_or_else(bad)?;
                    (
                        wrapped
                            .get("enabled")
                            .and_then(Json::as_bool)
                            .unwrap_or(true),
                        wrapped
                            .get("invert")
                            .and_then(Json::as_bool)
                            .unwrap_or(false),
                        wrapped.get("value"),
                    )
                } else {
                    (true, false, Some(entry))
                };
                // What an entry leaves out has the item field's own value (as a new entry).
                let values = if *single {
                    vec![match inner {
                        None => item[0].initial.clone(),
                        inner => initial(&item[0].kind, inner, path, budget)?,
                    }]
                } else {
                    let object = inner.and_then(Json::as_object);
                    let mut values = Vec::with_capacity(item.len());
                    for field in item {
                        values.push(match object.and_then(|object| object.get(&field.id)) {
                            None => field.initial.clone(),
                            inner => initial(&field.kind, inner, &join(path, &field.id), budget)?,
                        });
                    }
                    values
                };
                entries.push(Entry {
                    enabled,
                    invert: inverted,
                    values,
                });
            }
            Value::List(entries)
        }
    })
}

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

fn digits(text: &str) -> Option<u32> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn valid_date(text: &str) -> bool {
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return false;
    }
    let (Some(year), Some(month), Some(day)) = (digits(year), digits(month), digits(day)) else {
        return false;
    };
    (1..=crate::clock::month_days(year.into(), month.into())).contains(&u64::from(day))
}

fn valid_time(text: &str) -> bool {
    let parts: Vec<&str> = text.split(':').collect();
    let limits = [23, 59, 59];
    (2..=3).contains(&parts.len())
        && parts
            .iter()
            .zip(limits)
            .all(|(part, max)| part.len() == 2 && digits(part).is_some_and(|n| n <= max))
}

/// Whether `text` is a valid value of `kind` (ISO 8601 subset).
pub fn valid_date_kind(kind: DateKind, text: &str) -> bool {
    match kind {
        DateKind::Date => valid_date(text),
        DateKind::Time => valid_time(text),
        DateKind::DateTime => text
            .split_once('T')
            .is_some_and(|(date, time)| valid_date(date) && valid_time(time)),
    }
}

fn parse_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Text(text) => text.trim().is_empty(),
        Value::Select(chosen) => chosen.is_none(),
        Value::Multi(chosen) => !chosen.contains(&true),
        Value::List(entries) => entries.is_empty(),
        Value::None | Value::Switch(_) => false,
    }
}

/// What is wrong with the value of one field (not with the fields of its entries);
/// `show_required` adds the message for an empty required field.
pub fn problem_of(field: &Field, value: &Value, show_required: bool) -> Option<String> {
    if is_empty(value) {
        return (field.required && show_required)
            .then(|| tr("This field must not be empty.").to_owned());
    }
    match (&field.kind, value) {
        (Kind::Text { max_length, .. }, Value::Text(text))
            if text.chars().count() > *max_length =>
        {
            Some(count_text(
                *max_length,
                "Too long: at most 1 character.",
                "Too long: at most {count} characters.",
            ))
        }
        (Kind::Number { min, max, .. }, Value::Text(text)) => {
            let Some(n) = parse_number(text) else {
                return Some(tr("Not a number.").to_owned());
            };
            if let Some(min) = min.filter(|min| n < *min) {
                return Some(fill(tr("At least {min}."), &[("min", &min.to_string())]));
            }
            max.filter(|max| n > *max)
                .map(|max| fill(tr("At most {max}."), &[("max", &max.to_string())]))
        }
        (Kind::Date(kind), Value::Text(text)) if !valid_date_kind(*kind, text.trim()) => Some(
            fill(tr("Use the format {format}."), &[("format", kind.format())]),
        ),
        (Kind::List { max_items, .. }, Value::List(entries)) if entries.len() > *max_items => {
            Some(fill(
                tr("Too many entries: at most {max}."),
                &[("max", &max_items.to_string())],
            ))
        }
        _ => None,
    }
}

/// Every problem of the form, with the path of its field.
pub fn problems(fields: &[Field], values: &[Value], show_required: bool) -> Vec<(Path, String)> {
    let mut out = Vec::new();
    collect(fields, values, show_required, &mut Vec::new(), &mut out);
    out
}

fn collect(
    fields: &[Field],
    values: &[Value],
    show_required: bool,
    at: &mut Path,
    out: &mut Vec<(Path, String)>,
) {
    for (index, (field, value)) in fields.iter().zip(values).enumerate() {
        at.push(index);
        if let Some(message) = problem_of(field, value, show_required) {
            out.push((at.clone(), message));
        }
        if let (Kind::List { item, .. }, Value::List(entries)) = (&field.kind, value) {
            for (number, entry) in entries.iter().enumerate() {
                at.push(number);
                collect(item, &entry.values, show_required, at, out);
                at.pop();
            }
        }
        at.pop();
    }
}

// ---------------------------------------------------------------------------
// Values as JSON
// ---------------------------------------------------------------------------

fn value_json(field: &Field, value: &Value) -> Json {
    match (&field.kind, value) {
        (Kind::Number { .. }, Value::Text(text)) => match parse_number(text) {
            Some(n) if n.fract() == 0.0 && n.abs() < 9.0e15 => json!(n as i64),
            Some(n) => json!(n),
            None => Json::Null,
        },
        (Kind::Date(_), Value::Text(text)) => Json::String(text.trim().to_owned()),
        (_, Value::Text(text)) => Json::String(text.clone()),
        (_, Value::Switch(on)) => Json::Bool(*on),
        (Kind::Select { options } | Kind::Segment { options, .. }, Value::Select(chosen)) => chosen
            .and_then(|index| options.get(index))
            .map_or(Json::Null, |(value, _)| Json::String(value.clone())),
        (Kind::Multi { options }, Value::Multi(chosen)) => Json::Array(
            options
                .iter()
                .zip(chosen)
                .filter(|(_, on)| **on)
                .map(|((value, _), _)| Json::String(value.clone()))
                .collect(),
        ),
        (
            Kind::List {
                item,
                single,
                toggle,
                invert,
                ..
            },
            Value::List(entries),
        ) => Json::Array(
            entries
                .iter()
                .map(|entry| {
                    let inner = if *single {
                        item.first()
                            .zip(entry.values.first())
                            .map_or(Json::Null, |(field, value)| value_json(field, value))
                    } else {
                        Json::Object(values_json(item, &entry.values))
                    };
                    if *toggle || *invert {
                        json!({"enabled": entry.enabled, "invert": entry.invert, "value": inner})
                    } else {
                        inner
                    }
                })
                .collect(),
        ),
        _ => Json::Null,
    }
}

fn values_json(fields: &[Field], values: &[Value]) -> Map<String, Json> {
    fields
        .iter()
        .zip(values)
        .filter(|(field, _)| field.kind != Kind::Label)
        .map(|(field, value)| (field.id.clone(), value_json(field, value)))
        .collect()
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

fn same_kind(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::List { single: a, .. }, Kind::List { single: b, .. }) => a == b,
        (Kind::Date(a), Kind::Date(b)) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// The values for `new` fields: the user's value of a field with the same id and type stays,
/// unless the plugin sent another value for it than before (then the plugin's counts).
fn adopt(old: &[Field], values: &[Value], new: &[Field]) -> Vec<Value> {
    new.iter()
        .map(|field| {
            let kept = old
                .iter()
                .zip(values)
                .find(|(before, _)| before.id == field.id && same_kind(&before.kind, &field.kind));
            match kept {
                // Compared as the plugin wrote them (a select by its value, not its index).
                Some((before, value))
                    if value_json(before, &before.initial) == value_json(field, &field.initial) =>
                {
                    adopt_value(before, value, field)
                }
                _ => field.initial.clone(),
            }
        })
        .collect()
}

fn adopt_value(before: &Field, value: &Value, field: &Field) -> Value {
    match (&before.kind, &field.kind, value) {
        (old, new, Value::Select(chosen)) if single_options(new).is_some() => {
            let (old, new) = (
                single_options(old).unwrap_or(&[]),
                single_options(new).unwrap_or(&[]),
            );
            Value::Select(
                chosen
                    .and_then(|index| old.get(index))
                    .and_then(|(chosen, _)| new.iter().position(|(value, _)| value == chosen)),
            )
        }
        (Kind::Multi { options: old }, Kind::Multi { options: new }, Value::Multi(chosen)) => {
            Value::Multi(
                new.iter()
                    .map(|(value, _)| {
                        old.iter()
                            .zip(chosen)
                            .any(|((before, _), on)| *on && before == value)
                    })
                    .collect(),
            )
        }
        (
            Kind::List { item: old, .. },
            Kind::List {
                item: new,
                max_items,
                ..
            },
            Value::List(entries),
        ) => Value::List(
            entries
                .iter()
                .take(*max_items)
                .map(|entry| Entry {
                    enabled: entry.enabled,
                    invert: entry.invert,
                    values: adopt(old, &entry.values, new),
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// The field at `path` and its value.
fn slot<'a>(
    fields: &'a [Field],
    values: &'a mut [Value],
    path: &[usize],
) -> Option<(&'a Field, &'a mut Value)> {
    let (&index, rest) = path.split_first()?;
    let field = fields.get(index)?;
    let value = values.get_mut(index)?;
    match rest.split_first() {
        None => Some((field, value)),
        Some((&entry, rest)) => match (&field.kind, value) {
            (Kind::List { item, .. }, Value::List(entries)) => {
                slot(item, &mut entries.get_mut(entry)?.values, rest)
            }
            _ => None,
        },
    }
}

/// `value` written with as many decimals as `step` has.
fn format_number(value: f64, step: f64) -> String {
    let step = step.to_string();
    let decimals = step
        .split_once('.')
        .map_or(0, |(_, after)| after.len())
        .min(12);
    format!("{value:.decimals$}")
}

impl FormState {
    pub fn new(form: &Form) -> FormState {
        FormState {
            values: form
                .fields
                .iter()
                .map(|field| field.initial.clone())
                .collect(),
            show_required: false,
            base: form.fields.clone(),
        }
    }

    /// The plugin sent the form again: values of fields that are still there stay.
    pub fn refresh(&mut self, form: &Form) {
        self.values = adopt(&self.base, &self.values, &form.fields);
        self.base = form.fields.clone();
    }

    /// The values as the plugin gets them: `{"<id>": <value>, …}`.
    pub fn values_json(&self, form: &Form) -> Json {
        Json::Object(values_json(&form.fields, &self.values))
    }

    /// Every problem of the values (required fields only after a submit was tried).
    #[cfg(test)]
    pub fn problems(&self, form: &Form) -> Vec<(Path, String)> {
        problems(&form.fields, &self.values, self.show_required)
    }

    fn event(&self, form: &Form, name: &str) -> Json {
        json!({"event": name, "form": form.id, "values": self.values_json(form)})
    }

    /// Carries out what the user did; the event for the plugin, if there is one.
    pub fn update(&mut self, form: &Form, message: FormMsg) -> Option<Json> {
        if self.values.len() != form.fields.len() {
            self.refresh(form);
        }
        let changed = match message {
            // No submit button: Enter in a text field submits nothing either.
            FormMsg::Submit if form.submit.is_none() => return None,
            FormMsg::Submit => {
                if problems(&form.fields, &self.values, true).is_empty() {
                    return Some(self.event(form, "form_submit"));
                }
                self.show_required = true;
                return None;
            }
            FormMsg::Cancel => {
                *self = FormState::new(form);
                return Some(json!({"event": "form_cancel", "form": form.id}));
            }
            FormMsg::Edit(path, text) => match slot(&form.fields, &mut self.values, &path) {
                Some((_, Value::Text(value))) if *value != text => {
                    *value = text.chars().take(MAX_VALUE).collect();
                    true
                }
                _ => false,
            },
            FormMsg::Step(path, up) => match slot(&form.fields, &mut self.values, &path) {
                Some((field, Value::Text(value))) => {
                    let Kind::Number { min, max, step } = field.kind else {
                        return None;
                    };
                    let start = parse_number(value).unwrap_or(min.unwrap_or(0.0).max(0.0));
                    let mut next = if up { start + step } else { start - step };
                    if let Some(min) = min {
                        next = next.max(min);
                    }
                    if let Some(max) = max {
                        next = next.min(max);
                    }
                    let next = format_number(next, step);
                    let changed = *value != next;
                    *value = next;
                    changed
                }
                _ => false,
            },
            FormMsg::Switch(path, on) => match slot(&form.fields, &mut self.values, &path) {
                Some((_, Value::Switch(value))) if *value != on => {
                    *value = on;
                    true
                }
                _ => false,
            },
            FormMsg::Select(path, index) => match slot(&form.fields, &mut self.values, &path) {
                Some((field, Value::Select(value)))
                    if single_options(&field.kind).is_some_and(|options| index < options.len())
                        && *value != Some(index) =>
                {
                    *value = Some(index);
                    true
                }
                _ => false,
            },
            FormMsg::Toggle(path, index) => match slot(&form.fields, &mut self.values, &path) {
                Some((_, Value::Multi(chosen))) if index < chosen.len() => {
                    chosen[index] = !chosen[index];
                    true
                }
                _ => false,
            },
            FormMsg::Add(path) => match slot(&form.fields, &mut self.values, &path) {
                Some((
                    Field {
                        kind:
                            Kind::List {
                                item, max_items, ..
                            },
                        ..
                    },
                    Value::List(entries),
                )) if entries.len() < *max_items => {
                    entries.push(Entry {
                        enabled: true,
                        invert: false,
                        values: item.iter().map(|field| field.initial.clone()).collect(),
                    });
                    true
                }
                _ => false,
            },
            FormMsg::Remove(path, index) => match slot(&form.fields, &mut self.values, &path) {
                Some((_, Value::List(entries))) if index < entries.len() => {
                    entries.remove(index);
                    true
                }
                _ => false,
            },
            FormMsg::Move(path, index, up) => match slot(&form.fields, &mut self.values, &path) {
                Some((_, Value::List(entries))) => {
                    let other = if up {
                        index.checked_sub(1)
                    } else {
                        index.checked_add(1)
                    };
                    match other.filter(|other| *other < entries.len() && index < entries.len()) {
                        Some(other) => {
                            entries.swap(index, other);
                            true
                        }
                        None => false,
                    }
                }
                _ => false,
            },
            FormMsg::Enabled(path, index, on) => {
                self.toggle(form, &path, index, |entry| &mut entry.enabled, on)
            }
            FormMsg::Invert(path, index, on) => {
                self.toggle(form, &path, index, |entry| &mut entry.invert, on)
            }
        };
        (changed && form.live).then(|| self.event(form, "form_change"))
    }

    /// Sets the eye or the invert toggle of an entry; whether it changed.
    fn toggle(
        &mut self,
        form: &Form,
        path: &[usize],
        index: usize,
        flag: fn(&mut Entry) -> &mut bool,
        on: bool,
    ) -> bool {
        match slot(&form.fields, &mut self.values, path) {
            Some((_, Value::List(entries))) => match entries.get_mut(index).map(flag) {
                Some(value) if *value != on => {
                    *value = on;
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests of API 3 forms read them as an API 3 plugin does.
    fn parse(value: &Json) -> Result<Form, String> {
        super::parse(value, 3)
    }

    fn form(fields: Json) -> Form {
        parse(&json!({"type": "form", "id": "f", "fields": fields})).expect("a valid form")
    }

    /// A filter editor: a name, a severity and a list of patterns with eye and invert.
    fn filters() -> Json {
        json!({
            "type": "form", "id": "filters", "title": "Filters", "live": true,
            "cancel": true, "submit": "Apply",
            "fields": [
                {"type": "label", "label": "Alarm filters"},
                {"id": "name", "type": "text", "label": "Name", "required": true, "max_length": 10},
                {"id": "limit", "type": "number", "min": 0, "max": 2, "step": 0.5, "value": 1},
                {"id": "sound", "type": "switch", "value": true},
                {"id": "level", "type": "select", "options": ["low", {"value": "high", "label": "High"}], "value": "low"},
                {"id": "from", "type": "date"},
                {"id": "at", "type": "time", "value": "08:30"},
                {"id": "since", "type": "datetime"},
                {"id": "rules", "type": "list", "toggle": true, "invert": true,
                 "fields": [
                    {"id": "pattern", "type": "text", "required": true},
                    {"id": "field", "type": "select", "options": ["source", "text"]}
                 ],
                 "value": [{"enabled": false, "invert": true, "value": {"pattern": "a", "field": "text"}}]},
                {"id": "pairs", "type": "list", "fields": [{"id": "k", "type": "text", "value": "key"}], "value": [{}]},
                {"id": "tags", "type": "list", "item": {"type": "text"}, "value": ["x", "y", "z"]}
            ]
        })
    }

    #[test]
    fn every_field_type_is_read() {
        let form = parse(&filters()).unwrap();
        assert_eq!(form.id, "filters");
        assert_eq!(form.title, "Filters");
        assert!(form.live);
        assert_eq!(form.submit.as_deref(), Some("Apply"));
        assert_eq!(form.cancel.as_deref(), Some(""));
        let kinds: Vec<&Kind> = form.fields.iter().map(|field| &field.kind).collect();
        assert_eq!(kinds[0], &Kind::Label);
        assert!(matches!(kinds[1], Kind::Text { max_length: 10, .. }));
        assert_eq!(
            kinds[2],
            &Kind::Number {
                min: Some(0.0),
                max: Some(2.0),
                step: 0.5
            }
        );
        assert_eq!(kinds[3], &Kind::Switch);
        assert!(
            matches!(kinds[4], Kind::Select { options } if options[1] == ("high".into(), "High".into()))
        );
        assert_eq!(kinds[5], &Kind::Date(DateKind::Date));
        assert_eq!(kinds[6], &Kind::Date(DateKind::Time));
        assert_eq!(kinds[7], &Kind::Date(DateKind::DateTime));
        assert!(matches!(
            kinds[8],
            Kind::List {
                single: false,
                toggle: true,
                invert: true,
                ..
            }
        ));
        assert!(matches!(
            kinds[10],
            Kind::List {
                single: true,
                toggle: false,
                ..
            }
        ));
        let state = FormState::new(&form);
        assert_eq!(
            state.values_json(&form),
            json!({
                "name": "", "limit": 1, "sound": true, "level": "low", "from": "",
                "at": "08:30", "since": "",
                "rules": [{"enabled": false, "invert": true, "value": {"pattern": "a", "field": "text"}}],
                "pairs": [{"k": "key"}],
                "tags": ["x", "y", "z"]
            })
        );
        // Defaults: a submit button, no cancel button, no live changes.
        let plain = form_of(json!([]));
        assert_eq!(
            (plain.submit.as_deref(), plain.cancel, plain.live),
            (Some(""), None, false)
        );
    }

    fn form_of(fields: Json) -> Form {
        form(fields)
    }

    #[test]
    fn broken_trees_are_errors() {
        for bad in [
            json!(null),
            json!([]),
            json!({"type": "list", "id": "f", "fields": []}),
            json!({"type": "form", "fields": []}),
            json!({"type": "form", "id": "f"}),
            json!({"type": "form", "id": "f", "fields": [{"type": "text"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "magic"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "text"}, {"id": "a", "type": "switch"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "number", "min": 3, "max": 1}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "number", "step": 0}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "number", "value": "x"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "select", "options": []}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "select", "options": ["x", "x"]}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "select", "options": ["x"], "value": "y"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "list"}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "list", "item": {"type": "label"}}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "list", "item": {"type": "text"}, "max_items": 1, "value": ["a", "b"]}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "list", "toggle": true, "item": {"type": "text"}, "value": ["a"]}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "text", "label": 5}]}),
            json!({"type": "form", "id": "f", "fields": [{"id": "a", "type": "text", "max_length": 0}]}),
            json!({"type": "form", "id": "f", "submit": 3, "fields": []}),
            json!({"type": "form", "id": "a\u{7}", "fields": []}),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
        let error = parse(&json!({"type": "form", "id": "f", "fields": [
            {"id": "rules", "type": "list", "fields": [{"id": "x", "type": "nope"}]}
        ]}))
        .unwrap_err();
        assert!(error.contains("rules.x"), "{error}");
    }

    #[test]
    fn the_limits_hold_and_are_generous() {
        let many = |n: usize| {
            json!((0..n)
                .map(|i| json!({"id": format!("f{i}"), "type": "text"}))
                .collect::<Vec<_>>())
        };
        assert_eq!(form(many(MAX_FIELDS)).fields.len(), MAX_FIELDS);
        assert!(
            parse(&json!({"type": "form", "id": "f", "fields": many(MAX_FIELDS + 1)})).is_err()
        );
        // Lists nest four deep, not five.
        let nested = |depth: usize| {
            let mut node = json!({"id": "leaf", "type": "text"});
            for _ in 0..depth {
                node = json!({"id": "l", "type": "list", "fields": [node]});
            }
            json!({"type": "form", "id": "f", "fields": [node]})
        };
        assert!(parse(&nested(MAX_DEPTH)).is_ok());
        assert!(parse(&nested(MAX_DEPTH + 1)).is_err());
        // A deep tree is an error, not a stack overflow.
        let mut deep = json!({"id": "leaf", "type": "text"});
        for _ in 0..100 {
            deep = json!({"id": "l", "type": "list", "item": deep});
        }
        assert!(parse(&json!({"type": "form", "id": "f", "fields": [deep]})).is_err());
        // 5,000 entries in a list are fine, 5,001 are not.
        let entries = |n: usize| json!([{"id": "l", "type": "list", "item": {"type": "text"}, "value": vec!["x"; n]}]);
        let full = form(entries(MAX_ENTRIES));
        assert!(matches!(&full.fields[0].initial, Value::List(list) if list.len() == MAX_ENTRIES));
        assert!(
            parse(&json!({"type": "form", "id": "f", "fields": entries(MAX_ENTRIES + 1)})).is_err()
        );
        // The add button stops at max_items.
        let small =
            form(json!([{"id": "l", "type": "list", "item": {"type": "text"}, "max_items": 1}]));
        let mut state = FormState::new(&small);
        state.update(&small, FormMsg::Add(vec![0]));
        state.update(&small, FormMsg::Add(vec![0]));
        assert_eq!(state.values_json(&small), json!({"l": [""]}));
        // Long texts are refused in the tree and cut when typed.
        let long = "x".repeat(MAX_VALUE + 1);
        assert!(parse(&json!({"type": "form", "id": "f", "fields": [{"id": "t", "type": "text", "value": long}]})).is_err());
        let text = form(json!([{"id": "t", "type": "text"}]));
        let mut state = FormState::new(&text);
        state.update(&text, FormMsg::Edit(vec![0], long));
        assert_eq!(state.values[0], Value::Text("x".repeat(MAX_VALUE)));
    }

    #[test]
    fn a_refresh_keeps_the_users_values() {
        let mut tree = filters();
        let first = parse(&tree).unwrap();
        let mut state = FormState::new(&first);
        state.update(&first, FormMsg::Edit(vec![1], "mine".into()));
        state.update(&first, FormMsg::Select(vec![4], 1));
        state.update(&first, FormMsg::Edit(vec![8, 0, 0], "typed".into()));
        state.update(&first, FormMsg::Add(vec![10]));
        // The plugin sends the tree again: a new field in front, the options reordered, the
        // switch with another value, the tags field now a switch.
        tree["fields"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"id": "new", "type": "text", "value": "n"}));
        tree["fields"][5]["options"] = json!([{"value": "high"}, "low", "mid"]);
        tree["fields"][4]["value"] = json!(false);
        tree["fields"][11] = json!({"id": "tags", "type": "switch"});
        let second = parse(&tree).unwrap();
        state.refresh(&second);
        let values = state.values_json(&second);
        assert_eq!(values["new"], "n");
        assert_eq!(values["name"], "mine");
        assert_eq!(values["level"], "high");
        assert_eq!(
            values["sound"], false,
            "the plugin changed the value: it counts"
        );
        assert_eq!(values["rules"][0]["value"]["pattern"], "typed");
        assert_eq!(values["rules"][0]["enabled"], false);
        assert_eq!(values["tags"], false);
        // The same tree again changes nothing.
        let before = state.clone();
        state.refresh(&second);
        assert_eq!(state, before);
    }

    #[test]
    fn list_entries_are_added_removed_and_moved() {
        let form = form(
            json!([{"id": "l", "type": "list", "item": {"type": "text", "value": "new"}, "value": ["a", "b", "c"]}]),
        );
        let mut state = FormState::new(&form);
        let list = |state: &FormState| state.values_json(&form)["l"].clone();
        state.update(&form, FormMsg::Add(vec![0]));
        assert_eq!(list(&state), json!(["a", "b", "c", "new"]));
        state.update(&form, FormMsg::Move(vec![0], 3, true));
        assert_eq!(list(&state), json!(["a", "b", "new", "c"]));
        state.update(&form, FormMsg::Move(vec![0], 0, false));
        assert_eq!(list(&state), json!(["b", "a", "new", "c"]));
        // Past either end nothing moves.
        state.update(&form, FormMsg::Move(vec![0], 0, true));
        state.update(&form, FormMsg::Move(vec![0], 3, false));
        assert_eq!(list(&state), json!(["b", "a", "new", "c"]));
        state.update(&form, FormMsg::Remove(vec![0], 1));
        state.update(&form, FormMsg::Remove(vec![0], 9));
        assert_eq!(list(&state), json!(["b", "new", "c"]));
        state.update(&form, FormMsg::Edit(vec![0, 2, 0], "C".into()));
        assert_eq!(list(&state), json!(["b", "new", "C"]));
        // Stale paths and messages for other field types do nothing.
        for message in [
            FormMsg::Edit(vec![0], "x".into()),
            FormMsg::Edit(vec![0, 7, 0], "x".into()),
            FormMsg::Switch(vec![0, 0, 0], true),
            FormMsg::Select(vec![3], 0),
            FormMsg::Add(vec![0, 0, 0]),
            FormMsg::Step(vec![0, 0, 0], true),
            FormMsg::Enabled(vec![0], 99, false),
        ] {
            assert_eq!(state.update(&form, message), None);
        }
        assert_eq!(list(&state), json!(["b", "new", "C"]));
    }

    #[test]
    fn the_eye_and_invert_toggle_each_entry() {
        let form = parse(&filters()).unwrap();
        let mut state = FormState::new(&form);
        state.update(&form, FormMsg::Add(vec![8]));
        let event = state
            .update(&form, FormMsg::Invert(vec![8], 1, true))
            .unwrap();
        assert_eq!(
            event["values"]["rules"][1],
            json!({"enabled": true, "invert": true, "value": {"pattern": "", "field": null}})
        );
        let event = state
            .update(&form, FormMsg::Enabled(vec![8], 0, true))
            .unwrap();
        assert_eq!(event["values"]["rules"][0]["enabled"], true);
        // The same state again is no change and no event.
        assert_eq!(
            state.update(&form, FormMsg::Enabled(vec![8], 0, true)),
            None
        );
    }

    #[test]
    fn events_carry_the_form_and_its_values() {
        let form = parse(&filters()).unwrap();
        let mut state = FormState::new(&form);
        // A required field is empty: no submit, and the field now says so.
        assert!(state.problems(&form).is_empty());
        assert_eq!(state.update(&form, FormMsg::Submit), None);
        assert!(state.show_required);
        let paths: Vec<Path> = state
            .problems(&form)
            .into_iter()
            .map(|(path, _)| path)
            .collect();
        assert_eq!(paths, [vec![1]]);
        // A live form reports every change.
        let change = state
            .update(&form, FormMsg::Edit(vec![1], "Night".into()))
            .unwrap();
        assert_eq!(change["event"], "form_change");
        assert_eq!(change["form"], "filters");
        assert_eq!(change["values"]["name"], "Night");
        let submit = state.update(&form, FormMsg::Submit).unwrap();
        assert_eq!(submit["event"], "form_submit");
        assert_eq!(submit["values"], change["values"]);
        // Cancel puts back the plugin's values.
        let cancel = state.update(&form, FormMsg::Cancel).unwrap();
        assert_eq!(cancel, json!({"event": "form_cancel", "form": "filters"}));
        assert_eq!(state, FormState::new(&form));
        // A form that is not live speaks only on submit.
        let quiet = form_of(json!([{"id": "a", "type": "switch"}]));
        let mut state = FormState::new(&quiet);
        assert_eq!(state.update(&quiet, FormMsg::Switch(vec![0], true)), None);
        assert_eq!(
            state.update(&quiet, FormMsg::Submit),
            Some(json!({"event": "form_submit", "form": "f", "values": {"a": true}}))
        );
        // Without a submit button (`"submit": false`) Enter in a text field submits nothing.
        let editor = parse(&json!({"type": "form", "id": "e", "submit": false,
            "fields": [{"id": "a", "type": "text"}]}))
        .unwrap();
        let mut state = FormState::new(&editor);
        assert_eq!(state.update(&editor, FormMsg::Submit), None);
    }

    #[test]
    fn numbers_step_within_their_range_and_are_checked() {
        let form = parse(&filters()).unwrap();
        let mut state = FormState::new(&form);
        let limit = |state: &FormState| state.values_json(&form)["limit"].clone();
        state.update(&form, FormMsg::Step(vec![2], true));
        assert_eq!(limit(&state), json!(1.5));
        state.update(&form, FormMsg::Step(vec![2], true));
        state.update(&form, FormMsg::Step(vec![2], true));
        assert_eq!(limit(&state), json!(2));
        assert_eq!(state.values[2], Value::Text("2.0".into()));
        state.update(&form, FormMsg::Edit(vec![2], "abc".into()));
        assert_eq!(limit(&state), Json::Null);
        let field = &form.fields[2];
        assert_eq!(
            problem_of(field, &state.values[2], false).as_deref(),
            Some("Not a number.")
        );
        for (typed, problem) in [
            ("-1", Some("At least 0.")),
            ("3", Some("At most 2.")),
            ("NaN", Some("Not a number.")),
            ("0.5", None),
            ("", None),
        ] {
            assert_eq!(
                problem_of(field, &Value::Text(typed.into()), false).as_deref(),
                problem,
                "{typed}"
            );
        }
        state.update(&form, FormMsg::Step(vec![2], false));
        assert_eq!(limit(&state), json!(0));
    }

    #[test]
    fn dates_and_times_are_iso_8601() {
        for (kind, good, bad) in [
            (
                DateKind::Date,
                &["2026-12-27", "2024-02-29"][..],
                &[
                    "2025-02-29",
                    "2026-13-01",
                    "26-12-27",
                    "2026-1-01",
                    "",
                    "2026-12-27T08:00",
                ][..],
            ),
            (
                DateKind::Time,
                &["08:30", "23:59:59"][..],
                &["24:00", "8:30", "08:60", "08:30:60", "08"][..],
            ),
            (
                DateKind::DateTime,
                &["2026-12-27T08:30", "2026-12-27T08:30:05"][..],
                &["2026-12-27 08:30", "2026-12-27T", "T08:30"][..],
            ),
        ] {
            for text in good {
                assert!(valid_date_kind(kind, text), "{text}");
            }
            for text in bad {
                assert!(!valid_date_kind(kind, text), "{text}");
            }
        }
        let form = parse(&filters()).unwrap();
        assert_eq!(
            problem_of(&form.fields[5], &Value::Text("27.12.2026".into()), false).as_deref(),
            Some("Use the format YYYY-MM-DD.")
        );
    }

    #[test]
    fn no_input_makes_it_panic() {
        // Every byte of a valid tree cut away or swapped, and every message on every path.
        let text = filters().to_string();
        for at in 0..text.len() {
            for replacement in ["", "0", "[", "{", "\"", "null"] {
                let mut broken = text.clone();
                if broken.is_char_boundary(at) && broken.is_char_boundary(at + 1) {
                    broken.replace_range(at..at + 1, replacement);
                }
                if let Ok(value) = serde_json::from_str::<Json>(&broken) {
                    if let Ok(form) = parse(&value) {
                        let mut state = FormState::new(&form);
                        for path in [
                            vec![],
                            vec![0],
                            vec![8],
                            vec![8, 0],
                            vec![8, 0, 1],
                            vec![10, 2, 0],
                        ] {
                            for message in [
                                FormMsg::Edit(path.clone(), "1".into()),
                                FormMsg::Step(path.clone(), true),
                                FormMsg::Switch(path.clone(), true),
                                FormMsg::Select(path.clone(), 1),
                                FormMsg::Add(path.clone()),
                                FormMsg::Move(path.clone(), 0, false),
                                FormMsg::Invert(path.clone(), 0, true),
                                FormMsg::Remove(path.clone(), 0),
                            ] {
                                let _ = state.update(&form, message);
                            }
                        }
                        let _ = state.update(&form, FormMsg::Submit);
                        state.refresh(&parse(&filters()).unwrap());
                    }
                }
            }
        }
    }

    /// API 4 fields: a multiple choice, a segment with colour dots and inline fields.
    fn v4() -> Json {
        json!({"type": "form", "id": "v4", "live": true, "fields": [
            {"id": "q", "type": "text", "placeholder": "Search"},
            {"id": "state", "type": "segment", "inline": true, "options": [
                {"value": "open", "label": "Open", "color": "orange"},
                {"value": "done", "color": "success"},
                "all"
            ], "value": "all"},
            {"id": "kinds", "type": "multiselect", "required": true,
             "options": ["fire", "water", {"value": "storm", "label": "Storm"}],
             "value": ["storm", "fire"]}
        ]})
    }

    #[test]
    fn api_4_fields_are_read_only_from_api_4_on() {
        let form = super::parse(&v4(), 4).unwrap();
        assert!(!form.fields[0].inline && form.fields[1].inline);
        assert!(matches!(&form.fields[1].kind, Kind::Segment { colors, .. }
            if colors == &["orange".to_owned(), "success".into(), String::new()]));
        assert_eq!(form.fields[1].initial, Value::Select(Some(2)));
        assert_eq!(
            form.fields[2].initial,
            Value::Multi(vec![true, false, true])
        );
        // API 3 does not know the types (and ignores `inline`, as any key it does not know).
        assert!(super::parse(&v4(), 3).is_err());
        let mut plain = v4();
        plain["fields"].as_array_mut().unwrap().truncate(1);
        plain["fields"][0]["inline"] = json!(true);
        assert!(!super::parse(&plain, 3).unwrap().fields[0].inline);
        for bad in [
            json!({"id": "s", "type": "segment", "options": [{"value": "a", "color": "pink"}]}),
            json!({"id": "s", "type": "segment", "options": [{"value": "a", "color": 1}]}),
            json!({"id": "m", "type": "multiselect", "options": []}),
            json!({"id": "m", "type": "multiselect", "options": ["a", "a"]}),
            json!({"id": "m", "type": "multiselect", "options": ["a"], "value": "a"}),
            json!({"id": "m", "type": "multiselect", "options": ["a"], "value": ["b"]}),
        ] {
            let tree = json!({"type": "form", "id": "f", "fields": [bad]});
            assert!(super::parse(&tree, 4).is_err(), "{tree}");
        }
    }

    #[test]
    fn a_multiple_choice_and_a_segment_change_and_check() {
        let form = super::parse(&v4(), 4).unwrap();
        let mut state = FormState::new(&form);
        assert_eq!(state.values_json(&form)["kinds"], json!(["fire", "storm"]));
        let event = state.update(&form, FormMsg::Toggle(vec![2], 1)).unwrap();
        assert_eq!(event["values"]["kinds"], json!(["fire", "water", "storm"]));
        assert!(state.update(&form, FormMsg::Toggle(vec![2], 3)).is_none());
        let event = state.update(&form, FormMsg::Select(vec![1], 0)).unwrap();
        assert_eq!(event["values"]["state"], "open");
        assert!(state.update(&form, FormMsg::Select(vec![1], 3)).is_none());
        // Nothing chosen: a required multiple choice is empty.
        for index in [0, 2] {
            state.update(&form, FormMsg::Toggle(vec![2], index));
        }
        assert_eq!(state.values_json(&form)["kinds"], json!(["water"]));
        state.update(&form, FormMsg::Toggle(vec![2], 1));
        assert_eq!(state.values_json(&form)["kinds"], json!([]));
        assert!(state.update(&form, FormMsg::Submit).is_none());
        assert_eq!(state.problems(&form).len(), 1);
        // A refresh keeps the choices by value, with the options reordered.
        state.update(&form, FormMsg::Toggle(vec![2], 2));
        let mut tree = v4();
        tree["fields"][2]["options"] = json!(["fire", "hail", "storm", "water"]);
        tree["fields"][1]["options"] = json!(["all", "done", "open"]);
        let second = super::parse(&tree, 4).unwrap();
        state.refresh(&second);
        assert_eq!(
            state.values[2],
            Value::Multi(vec![false, false, true, false])
        );
        assert_eq!(state.values_json(&second)["state"], "open");
    }
}
