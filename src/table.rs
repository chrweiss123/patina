// SPDX-License-Identifier: GPL-3.0-or-later
//! The model of the table view ("Open as table"): the output of a command block read as a
//! table (CSV or TSV, a JSON array of objects, JSON lines) or as a tree (any other JSON object
//! or array), filtered, sorted and copied as CSV or Markdown.
//!
//! The output is whatever a program printed, so every reader here is bounded: at most
//! `MAX_BYTES` of input, `MAX_ROWS` rows, `MAX_COLUMNS` columns and `MAX_DEPTH` levels of
//! nesting (checked before the JSON parser runs). What is beyond the rows or columns is left
//! out and said so (`Model::cut`); input that is too large or too deep is not offered at all.
//! Cells lose control and invisible characters (only line breaks and tabs stay, for the CSV
//! copy), so nothing shown or copied can reorder text or reach a terminal as a sequence.
//!
//! Detection is meant to be sensible rather than clever: JSON when the text starts with `[`
//! or `{` and parses, JSON lines when every non-empty line is an object, CSV when a comma,
//! tab or semicolon splits a header of two or more columns and at least half of the rows have
//! as many fields. Everything else is not a table, and the action is not offered.

use std::cmp::Ordering;
use std::fmt;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::cleantext;

/// The most output read (a larger output is not offered).
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// The most rows kept (data rows; tree rows are the nodes below the top).
pub const MAX_ROWS: usize = 10_000;
/// The most columns kept.
pub const MAX_COLUMNS: usize = 100;
/// The deepest nesting of JSON arrays and objects read (a deeper text is not offered).
pub const MAX_DEPTH: usize = 32;
/// The longest path of a tree row kept, in characters (its start goes: the end names the node).
pub const MAX_PATH_CHARS: usize = 1000;
/// Share of CSV data rows (in per cent) that must have as many fields as the header (the
/// others are ragged: padded or widened).
const CSV_CONSISTENT_PERCENT: usize = 50;

/// What the output was read as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Comma (or semicolon) separated values with a header row.
    Csv,
    /// Tab separated values with a header row.
    Tsv,
    /// A JSON array of objects: one row per object, one column per key.
    JsonArray,
    /// One JSON object per line.
    JsonLines,
    /// Any other JSON object or array: one row per node, as path and value.
    JsonTree,
}

impl Format {
    /// The short name shown in the view (the same in every language).
    pub fn label(self) -> &'static str {
        match self {
            Format::Csv => "CSV",
            Format::Tsv => "TSV",
            Format::JsonArray => "JSON",
            Format::JsonLines => "JSON Lines",
            Format::JsonTree => "JSON",
        }
    }
}

/// A row of a tree: how deep its node is and its own name (the key, or `[index]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub depth: u16,
    pub name: String,
}

/// The output read as rows of cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub format: Format,
    /// The column names (a tree has `path` and `value`). Never empty.
    pub columns: Vec<String>,
    /// The rows, each with exactly one cell per column.
    pub rows: Vec<Vec<String>>,
    /// For a tree, one entry per row; empty for a table.
    pub tree: Vec<TreeNode>,
    /// More rows or columns than the limits: the rest is left out.
    pub cut: bool,
}

impl Model {
    pub fn is_tree(&self) -> bool {
        self.format == Format::JsonTree
    }
}

/// Reads `text` as a table or tree; `None` when it is neither (or too large or too deep).
pub fn parse(text: &str) -> Option<Model> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text).trim();
    if text.is_empty() {
        return None;
    }
    if text.starts_with(['[', '{']) && depth_within(text, MAX_DEPTH) {
        if let Ok(json) = serde_json::from_str::<Json>(text) {
            return from_json(json);
        }
        if text.starts_with('{') {
            if let Some(model) = json_lines(text) {
                return Some(model);
            }
        }
    }
    csv(text)
}

/// Whether the arrays and objects of a JSON text nest at most `max` deep (strings skipped).
/// Runs before the parser, so a deep text costs no recursion.
fn depth_within(text: &str, max: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > max {
                    return false;
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    true
}

// ---------------------------------------------------------------------------
// JSON
// ---------------------------------------------------------------------------

/// A JSON value that keeps the order of an object's keys (serde_json's own map sorts them,
/// and a table's columns should come in the order the program printed them).
#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    /// The number as JSON writes it.
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Json, E> {
        Ok(Json::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Json, E> {
        Ok(Json::Number(value.to_string()))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Json, E> {
        Ok(Json::Number(value.to_string()))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Json, E> {
        Ok(Json::Number(
            serde_json::Number::from_f64(value)
                .map_or_else(|| "null".to_owned(), |n| n.to_string()),
        ))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Json, E> {
        Ok(Json::String(value.to_owned()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Json, E> {
        Ok(Json::String(value))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut entries = Vec::new();
        while let Some((key, value)) = map.next_entry()? {
            entries.push((key, value));
        }
        Ok(Json::Object(entries))
    }
}

/// A JSON text as a table (an array of objects) or a tree (any other non-empty array or
/// object); a bare value or an empty array or object is neither.
fn from_json(json: Json) -> Option<Model> {
    match json {
        Json::Array(items)
            if !items.is_empty() && items.iter().all(|item| matches!(item, Json::Object(_))) =>
        {
            let objects = items.into_iter().map(|item| match item {
                Json::Object(entries) => entries,
                _ => Vec::new(),
            });
            // Objects without keys give no columns: not a table.
            Some(object_table(Format::JsonArray, objects)).filter(|model| !model.columns.is_empty())
        }
        Json::Array(ref items) if !items.is_empty() => Some(tree(&json)),
        Json::Object(ref entries) if !entries.is_empty() => Some(tree(&json)),
        _ => None,
    }
}

/// One JSON object per non-empty line, two lines or more.
fn json_lines(text: &str) -> Option<Model> {
    let mut objects = Vec::new();
    let mut cut = false;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if objects.len() == MAX_ROWS {
            cut = true;
            break;
        }
        match serde_json::from_str::<Json>(line).ok()? {
            Json::Object(entries) => objects.push(entries),
            _ => return None,
        }
    }
    if objects.len() < 2 {
        return None;
    }
    let mut model = object_table(Format::JsonLines, objects.into_iter());
    model.cut |= cut;
    // Objects without keys give no columns: not a table.
    Some(model).filter(|model| !model.columns.is_empty())
}

/// Objects as rows: the columns are their keys in the order they first appear.
fn object_table(format: Format, objects: impl Iterator<Item = Vec<(String, Json)>>) -> Model {
    let mut columns: Vec<String> = Vec::new();
    let mut raw_rows: Vec<Vec<(String, Json)>> = Vec::new();
    let mut cut = false;
    for entries in objects {
        if raw_rows.len() == MAX_ROWS {
            cut = true;
            break;
        }
        for (key, _) in &entries {
            if !columns.contains(key) {
                if columns.len() == MAX_COLUMNS {
                    cut = true;
                } else {
                    columns.push(key.clone());
                }
            }
        }
        raw_rows.push(entries);
    }
    let rows = raw_rows
        .iter()
        .map(|entries| {
            columns
                .iter()
                .map(|column| {
                    // A key twice in one object: its first value counts.
                    entries
                        .iter()
                        .find(|(key, _)| key == column)
                        .map(|(_, value)| cell_of(value))
                        .unwrap_or_default()
                })
                .collect()
        })
        .collect();
    Model {
        format,
        columns: columns.iter().map(|name| clean(name)).collect(),
        rows,
        tree: Vec::new(),
        cut,
    }
}

/// A value as a cell: a string as it is, a number or `true`/`false`/`null` as JSON writes it,
/// an array or object as compact JSON.
fn cell_of(value: &Json) -> String {
    match value {
        Json::String(text) => clean(text),
        Json::Array(_) | Json::Object(_) => {
            let mut out = String::new();
            write_compact(value, &mut out);
            clean(&out)
        }
        other => scalar_text(other),
    }
}

fn scalar_text(value: &Json) -> String {
    match value {
        Json::Null => "null".to_owned(),
        Json::Bool(value) => value.to_string(),
        Json::Number(number) => number.clone(),
        Json::String(text) => clean(text),
        Json::Array(items) => format!("[{}]", items.len()),
        Json::Object(entries) => format!("{{{}}}", entries.len()),
    }
}

fn write_compact(value: &Json, out: &mut String) {
    match value {
        Json::String(text) => out.push_str(&quoted(text)),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_compact(item, out);
            }
            out.push(']');
        }
        Json::Object(entries) => {
            out.push('{');
            for (index, (key, item)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&quoted(key));
                out.push(':');
                write_compact(item, out);
            }
            out.push('}');
        }
        other => out.push_str(&scalar_text(other)),
    }
}

/// A string in JSON quotes and escapes.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// The nodes below the top of a JSON array or object, depth first: each with its path
/// (`items[0].name`) and its value (a container shows its size, `[3]` or `{2}`).
fn tree(json: &Json) -> Model {
    let mut model = Model {
        format: Format::JsonTree,
        columns: vec!["path".to_owned(), "value".to_owned()],
        rows: Vec::new(),
        tree: Vec::new(),
        cut: false,
    };
    add_children(json, "", 0, &mut model);
    model
}

fn add_children(json: &Json, path: &str, depth: u16, model: &mut Model) {
    let children: Vec<(String, String, &Json)> = match json {
        Json::Array(items) => items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let name = format!("[{index}]");
                (bounded_path(format!("{path}{name}")), name, item)
            })
            .collect(),
        Json::Object(entries) => entries
            .iter()
            .map(|(key, item)| (bounded_path(join_key(path, key)), clean(key), item))
            .collect(),
        _ => return,
    };
    for (child_path, name, item) in children {
        if model.rows.len() == MAX_ROWS {
            model.cut = true;
            return;
        }
        model.rows.push(vec![clean(&child_path), scalar_text(item)]);
        model.tree.push(TreeNode { depth, name });
        add_children(item, &child_path, depth.saturating_add(1), model);
    }
}

/// `path` without its start beyond [`MAX_PATH_CHARS`] characters (`…` in its place): every
/// node below a long key would otherwise repeat it.
fn bounded_path(path: String) -> String {
    let count = path.chars().count();
    if count <= MAX_PATH_CHARS {
        return path;
    }
    std::iter::once('…')
        .chain(path.chars().skip(count - MAX_PATH_CHARS + 1))
        .collect()
}

/// `path.key`, or `path["key"]` for a key that is not a plain name.
fn join_key(path: &str, key: &str) -> String {
    let plain = key
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && key
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-');
    match (plain, path.is_empty()) {
        (true, true) => key.to_owned(),
        (true, false) => format!("{path}.{key}"),
        (false, _) => format!("{path}[{}]", quoted(key)),
    }
}

// ---------------------------------------------------------------------------
// CSV
// ---------------------------------------------------------------------------

/// The records of a delimited text (RFC 4180: fields in double quotes may hold the delimiter,
/// line breaks and doubled quotes). Empty lines are skipped; a record keeps at most
/// `MAX_COLUMNS` fields and at most `max_records` records are read. `None` for a quote that
/// never ends. The bool: something was left out.
fn records(text: &str, delimiter: char, max_records: usize) -> Option<(Vec<Vec<String>>, bool)> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let (mut in_quotes, mut was_quoted, mut cut) = (false, false, false);
    let mut chars = text.chars().peekable();
    let end_field = |record: &mut Vec<String>, field: &mut String, cut: &mut bool| {
        if record.len() < MAX_COLUMNS {
            record.push(clean(field));
        } else {
            *cut = true;
        }
        field.clear();
    };
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !was_quoted => {
                in_quotes = true;
                was_quoted = true;
            }
            c if c == delimiter => {
                end_field(&mut record, &mut field, &mut cut);
                was_quoted = false;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                let blank = record.is_empty() && field.is_empty() && !was_quoted;
                if !blank {
                    end_field(&mut record, &mut field, &mut cut);
                    out.push(std::mem::take(&mut record));
                    if out.len() == max_records {
                        // Only blank lines may follow.
                        cut |= chars.any(|c| !c.is_whitespace());
                        return Some((out, cut));
                    }
                }
                was_quoted = false;
            }
            c => field.push(c),
        }
    }
    if in_quotes {
        return None;
    }
    if !record.is_empty() || !field.is_empty() || was_quoted {
        end_field(&mut record, &mut field, &mut cut);
        out.push(record);
    }
    Some((out, cut))
}

/// A delimited text with a header row: the first of comma, tab and semicolon that splits the
/// header into two columns or more and gives at least half of the data rows the header's width.
fn csv(text: &str) -> Option<Model> {
    [',', '\t', ';']
        .into_iter()
        .filter(|delimiter| text.contains(*delimiter))
        .find_map(|delimiter| csv_with(text, delimiter))
}

fn csv_with(text: &str, delimiter: char) -> Option<Model> {
    let (mut records, mut cut) = records(text, delimiter, MAX_ROWS + 1)?;
    if records.len() < 2 || records[0].len() < 2 {
        return None;
    }
    let width = records[0].len();
    let data = records.len() - 1;
    let consistent = records[1..].iter().filter(|r| r.len() == width).count();
    if consistent * 100 < data * CSV_CONSISTENT_PERCENT {
        return None;
    }
    // Ragged rows: short ones get empty cells, long ones add columns.
    let columns_count = records.iter().map(Vec::len).max().unwrap_or(width);
    let mut header = records.remove(0);
    header.resize(columns_count, String::new());
    let columns = header
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let name = name.trim().to_owned();
            if name.is_empty() {
                (index + 1).to_string()
            } else {
                name
            }
        })
        .collect();
    for record in &mut records {
        record.resize(columns_count, String::new());
    }
    cut |= records.len() > MAX_ROWS;
    records.truncate(MAX_ROWS);
    Some(Model {
        format: if delimiter == '\t' {
            Format::Tsv
        } else {
            Format::Csv
        },
        columns,
        rows: records,
        tree: Vec::new(),
        cut,
    })
}

/// A cell without control and invisible characters; line breaks and tabs stay (the CSV copy
/// keeps them, the view shows one line).
fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !cleantext::is_hidden(*c))
        .collect()
}

// ---------------------------------------------------------------------------
// Filter, sort, copy
// ---------------------------------------------------------------------------

/// How the view is sorted: the column and whether it goes down (largest first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: usize,
    pub descending: bool,
}

/// The rows shown, in order: those with a cell containing `filter` (case ignored; all rows
/// for an empty filter), sorted by `sort` (a stable sort: equal cells keep their order). A
/// tree is never sorted (its rows are in tree order).
pub fn shown_rows(model: &Model, filter: &str, sort: Option<Sort>) -> Vec<usize> {
    let needle = filter.trim().to_lowercase();
    let mut shown: Vec<usize> = (0..model.rows.len())
        .filter(|&index| {
            needle.is_empty()
                || model.rows[index]
                    .iter()
                    .any(|cell| cell.to_lowercase().contains(&needle))
        })
        .collect();
    if let Some(sort) = sort.filter(|sort| !model.is_tree() && sort.column < model.columns.len()) {
        shown.sort_by(|&a, &b| {
            let order = compare_cells(&model.rows[a][sort.column], &model.rows[b][sort.column]);
            if sort.descending {
                order.reverse()
            } else {
                order
            }
        });
    }
    shown
}

/// A cell as a number, if it is one (finite, blanks around it ignored).
fn number(cell: &str) -> Option<f64> {
    cell.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// The order of two cells going up: numbers by value before text, text without case (then
/// exactly), empty cells last.
pub fn compare_cells(a: &str, b: &str) -> Ordering {
    let (a_empty, b_empty) = (a.trim().is_empty(), b.trim().is_empty());
    if a_empty || b_empty {
        return a_empty.cmp(&b_empty);
    }
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a
            .to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b)),
    }
}

/// The header and `shown` rows as CSV: a field with a comma, quote, line break or blanks at
/// either end goes in double quotes, a quote in it is doubled. Lines end in `\n`. With
/// `guard` each cell first goes through [`formula_guard`].
pub fn to_csv(model: &Model, shown: &[usize], guard: bool) -> String {
    let mut out = String::new();
    let mut line = |cells: &mut dyn Iterator<Item = &String>| {
        let fields: Vec<String> = cells
            .map(|cell| {
                if guard {
                    csv_field(&formula_guard(cell))
                } else {
                    csv_field(cell)
                }
            })
            .collect();
        out.push_str(&fields.join(","));
        out.push('\n');
    };
    line(&mut model.columns.iter());
    for &index in shown {
        if let Some(row) = model.rows.get(index) {
            line(&mut row.iter());
        }
    }
    out
}

/// `cell` safe to open in a spreadsheet (CSV injection): one that starts with `=`, `+`, `-`,
/// `@`, a tab or a carriage return gets a leading `'`, so the spreadsheet shows it as text
/// and never runs it as a formula. A plain number (`-5`, `+1.5e3`) stays as it is: no
/// spreadsheet reads it as more than a number.
pub fn formula_guard(cell: &str) -> std::borrow::Cow<'_, str> {
    let risky = cell.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let plain_number = cell
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'))
        && cell.parse::<f64>().is_ok_and(f64::is_finite);
    if risky && !plain_number {
        format!("'{cell}").into()
    } else {
        cell.into()
    }
}

fn csv_field(cell: &str) -> String {
    let needs_quotes = cell.contains([',', '"', '\n', '\r'])
        || cell.starts_with(char::is_whitespace)
        || cell.ends_with(char::is_whitespace);
    if needs_quotes {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

/// The header and `shown` rows as a Markdown table: each cell on one line, Markdown's special
/// characters (`|` among them) escaped, so a cell can neither end its column nor format.
pub fn to_markdown(model: &Model, shown: &[usize]) -> String {
    let line = |cells: &mut dyn Iterator<Item = &String>| {
        let cells: Vec<String> = cells.map(|cell| markdown_cell(cell)).collect();
        format!("| {} |\n", cells.join(" | "))
    };
    let mut out = line(&mut model.columns.iter());
    out.push_str(&format!(
        "|{}\n",
        " --- |".repeat(model.columns.len().max(1))
    ));
    for &index in shown {
        if let Some(row) = model.rows.get(index) {
            out.push_str(&line(&mut row.iter()));
        }
    }
    out
}

fn markdown_cell(cell: &str) -> String {
    crate::copyfmt::escape_markdown(&cleantext::one_line(cell))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Model {
        parse(text).unwrap_or_else(|| panic!("a table: {text:?}"))
    }

    fn cells(model: &Model) -> Vec<Vec<&str>> {
        model
            .rows
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn csv_reads_quotes_embedded_newlines_and_doubled_quotes() {
        let model =
            table("name,note\r\n\"Smith, J\",\"says \"\"hi\"\"\nand goes\"\r\nlee,plain\r\n");
        assert_eq!(model.format, Format::Csv);
        assert_eq!(model.columns, ["name", "note"]);
        assert_eq!(
            cells(&model),
            [
                vec!["Smith, J", "says \"hi\"\nand goes"],
                vec!["lee", "plain"]
            ]
        );
        assert!(!model.cut);
    }

    #[test]
    fn csv_takes_ragged_rows_bom_and_unicode() {
        let model =
            table("\u{FEFF}stadt,größe,\nMünchen,1.5\nKöln,1.1,x,überzählig\nBonn,0.3,\nUlm,,\n");
        assert_eq!(model.columns, ["stadt", "größe", "3", "4"]);
        assert_eq!(
            cells(&model),
            [
                vec!["München", "1.5", "", ""],
                vec!["Köln", "1.1", "x", "überzählig"],
                vec!["Bonn", "0.3", "", ""],
                vec!["Ulm", "", "", ""]
            ]
        );
    }

    #[test]
    fn tsv_and_semicolons_are_found() {
        assert_eq!(table("a\tb\n1\t2\n").format, Format::Tsv);
        let model = table("a;b\n1,5;2\n");
        assert_eq!(model.format, Format::Csv);
        assert_eq!(cells(&model), [vec!["1,5", "2"]]);
    }

    #[test]
    fn plain_output_is_no_table() {
        for text in [
            "",
            "   \n ",
            "total 0\ndrwxr-xr-x 2 root root 40 Dec 27 10:00 .\n",
            "one line, with a comma",
            "a,b\n",
            "Hello, world.\nThis line, as you see, has more commas, than the first.\nNone here\n",
            "a,\"b\nc,d\n",
            "42",
            "\"text\"",
            "[]",
            "{}",
            "{\"a\":1}\nnot json\n",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn json_arrays_of_objects_keep_the_key_order() {
        let model = table(
            r#"[{"name":"web","port":443,"tags":["a","b"],"up":true},
                {"name":"db","port":5432,"extra":null}]"#,
        );
        assert_eq!(model.format, Format::JsonArray);
        assert_eq!(model.columns, ["name", "port", "tags", "up", "extra"]);
        assert_eq!(
            cells(&model),
            [
                vec!["web", "443", "[\"a\",\"b\"]", "true", ""],
                vec!["db", "5432", "", "", "null"]
            ]
        );
    }

    #[test]
    fn objects_without_keys_are_no_table() {
        assert!(parse("{}\n{}\n\n").is_none());
        assert!(parse("[{}, {}]").is_none());
    }

    #[test]
    fn json_lines_are_a_table() {
        let model = table("{\"a\":1,\"b\":\"x\"}\n\n{\"b\":\"y\",\"c\":2.5}\n");
        assert_eq!(model.format, Format::JsonLines);
        assert_eq!(model.columns, ["a", "b", "c"]);
        assert_eq!(cells(&model), [vec!["1", "x", ""], vec!["", "y", "2.5"]]);
    }

    #[test]
    fn other_json_is_a_tree_with_paths() {
        let model = table(
            r#"{"server":{"name":"web 1","ports":[80,443]},"odd key":"v\u001b[31m","ok":true}"#,
        );
        assert!(model.is_tree());
        assert_eq!(model.columns, ["path", "value"]);
        assert_eq!(
            cells(&model),
            [
                vec!["server", "{2}"],
                vec!["server.name", "web 1"],
                vec!["server.ports", "[2]"],
                vec!["server.ports[0]", "80"],
                vec!["server.ports[1]", "443"],
                vec!["[\"odd key\"]", "v[31m"],
                vec!["ok", "true"]
            ]
        );
        let depths: Vec<u16> = model.tree.iter().map(|node| node.depth).collect();
        assert_eq!(depths, [0, 1, 1, 2, 2, 0, 0]);
        assert_eq!(model.tree[3].name, "[0]");
        // An array of mixed items is a tree too.
        assert!(table("[1, {\"a\": 2}]").is_tree());
    }

    #[test]
    fn a_long_key_does_not_make_every_path_below_it_long() {
        // Each of the items' paths would repeat the key: 10,000 items under a key of a few
        // MiB would need tens of GiB.
        let key = "k ".repeat(5_000);
        let items = vec!["1"; 1_000].join(",");
        let model = table(&format!("{{\"{key}\":[{items}]}}"));
        assert_eq!(model.rows.len(), 1_001);
        assert!(model
            .rows
            .iter()
            .all(|row| row[0].chars().count() <= MAX_PATH_CHARS));
        // The end of a path is kept: it names the node.
        assert!(model.rows[1_000][0].ends_with("\"][999]"));
        assert!(model.rows[1_000][0].starts_with('…'));
    }

    #[test]
    fn hidden_characters_are_dropped_from_cells() {
        let model = table("a,b\n\"x\u{202E}y\u{7}\",\"tab\there\"\n");
        assert_eq!(cells(&model), [vec!["xy", "tab\there"]]);
    }

    #[test]
    fn the_limits_hold() {
        // Too large, too deep: not offered.
        let large = format!("a,b\n{}", "1,2\n".repeat(MAX_BYTES / 4));
        assert_eq!(parse(&large), None);
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(parse(&deep), None);
        let deep_ok = format!(
            "[{{\"a\":{}1{}}}]",
            "[".repeat(MAX_DEPTH - 2),
            "]".repeat(MAX_DEPTH - 2)
        );
        assert!(parse(&deep_ok).is_some());
        // Brackets inside strings do not count.
        assert!(depth_within(&format!("[\"{}\"]", "[".repeat(100)), 2));
        // More rows and columns than kept: cut.
        let rows = format!("a,b\n{}", "1,2\n".repeat(MAX_ROWS + 5));
        let model = table(&rows);
        assert_eq!(model.rows.len(), MAX_ROWS);
        assert!(model.cut);
        let wide_header: Vec<String> = (0..MAX_COLUMNS + 3).map(|i| format!("c{i}")).collect();
        let wide = format!("{}\n{}\n", wide_header.join(","), wide_header.join(","));
        let model = table(&wide);
        assert_eq!(model.columns.len(), MAX_COLUMNS);
        assert!(model.cut);
        assert!(model.rows.iter().all(|row| row.len() == MAX_COLUMNS));
        let objects: Vec<String> = (0..MAX_ROWS + 1)
            .map(|i| format!("{{\"n\":{i}}}"))
            .collect();
        let model = table(&format!("[{}]", objects.join(",")));
        assert_eq!((model.rows.len(), model.cut), (MAX_ROWS, true));
        let model = table(&objects.join("\n"));
        assert_eq!(
            (model.format, model.rows.len(), model.cut),
            (Format::JsonLines, MAX_ROWS, true)
        );
        let keys: Vec<String> = (0..MAX_COLUMNS + 1)
            .map(|i| format!("\"k{i}\":1"))
            .collect();
        let model = table(&format!("[{{{}}}]", keys.join(",")));
        assert_eq!((model.columns.len(), model.cut), (MAX_COLUMNS, true));
        let items: Vec<String> = (0..MAX_ROWS + 1).map(|i| i.to_string()).collect();
        let model = table(&format!("{{\"a\":[{}]}}", items.join(",")));
        assert_eq!((model.rows.len(), model.cut), (MAX_ROWS, true));
    }

    #[test]
    fn sorting_knows_numbers_and_keeps_empty_cells_last() {
        let model = table("n,name\n10,b\n9,A\n,c\n1e1,a\nx,B\n-2,d\n");
        let column = |sort| -> Vec<String> {
            shown_rows(&model, "", Some(sort))
                .into_iter()
                .map(|i| model.rows[i][0].clone())
                .collect()
        };
        assert_eq!(
            column(Sort {
                column: 0,
                descending: false
            }),
            ["-2", "9", "10", "1e1", "x", ""]
        );
        assert_eq!(
            column(Sort {
                column: 0,
                descending: true
            }),
            ["", "x", "10", "1e1", "9", "-2"]
        );
        let names: Vec<&str> = shown_rows(
            &model,
            "",
            Some(Sort {
                column: 1,
                descending: false,
            }),
        )
        .into_iter()
        .map(|i| model.rows[i][1].as_str())
        .collect();
        assert_eq!(names, ["A", "a", "B", "b", "c", "d"]);
        // Out of range or a tree: the order stays.
        assert_eq!(
            shown_rows(
                &model,
                "",
                Some(Sort {
                    column: 9,
                    descending: false
                })
            ),
            [0, 1, 2, 3, 4, 5]
        );
        let tree = table("{\"b\":1,\"a\":2}");
        assert_eq!(
            shown_rows(
                &tree,
                "",
                Some(Sort {
                    column: 0,
                    descending: false
                })
            ),
            [0, 1]
        );
    }

    #[test]
    fn the_filter_looks_in_every_cell_without_case() {
        let model = table("host,state\nweb-01,UP\ndb-01,down\nWEB-02,down\n");
        assert_eq!(shown_rows(&model, "web", None), [0, 2]);
        assert_eq!(shown_rows(&model, " DOWN ", None), [1, 2]);
        assert_eq!(shown_rows(&model, "", None), [0, 1, 2]);
        assert!(shown_rows(&model, "nothing", None).is_empty());
        let sorted = shown_rows(
            &model,
            "down",
            Some(Sort {
                column: 0,
                descending: false,
            }),
        );
        assert_eq!(sorted, [1, 2]);
    }

    #[test]
    fn csv_copy_quotes_what_needs_it_and_reads_back() {
        let model = table("a,b\n\"x, y\",\"say \"\"hi\"\"\"\n\" pad\",\"two\nlines\"\nplain,1\n");
        let csv = to_csv(&model, &[2, 0, 1], false);
        assert_eq!(
            csv,
            "a,b\nplain,1\n\"x, y\",\"say \"\"hi\"\"\"\n\" pad\",\"two\nlines\"\n"
        );
        let again = table(&csv);
        assert_eq!(
            again.rows,
            [
                model.rows[2].clone(),
                model.rows[0].clone(),
                model.rows[1].clone()
            ]
        );
        assert_eq!(to_csv(&model, &[], false), "a,b\n");
        assert_eq!(to_csv(&model, &[], true), "a,b\n");
    }

    #[test]
    fn the_formula_guard_defuses_spreadsheet_formulas() {
        for (cell, guarded) in [
            ("=1+1", "'=1+1"),
            ("+cmd|' /C calc'!A0", "'+cmd|' /C calc'!A0"),
            ("-2+3", "'-2+3"),
            ("@SUM(A1)", "'@SUM(A1)"),
            ("\t=x", "'\t=x"),
            ("\r=x", "'\r=x"),
            ("-", "'-"),
            ("-inf", "'-inf"),
            ("-NaN", "'-NaN"),
            ("-5", "-5"),
            ("+1.5e3", "+1.5e3"),
            ("a=b", "a=b"),
            (" =x", " =x"),
            ("", ""),
        ] {
            assert_eq!(formula_guard(cell), guarded, "{cell:?}");
        }
        // In the copy the guard comes before the quoting; the header is guarded too.
        let model = table("=h,b\n\"=HYPERLINK(\"\"x\"\"),1\",-3\n@a,ok\n");
        assert_eq!(
            to_csv(&model, &[0, 1], true),
            "'=h,b\n\"'=HYPERLINK(\"\"x\"\"),1\",-3\n'@a,ok\n"
        );
        assert_eq!(
            to_csv(&model, &[0, 1], false),
            "=h,b\n\"=HYPERLINK(\"\"x\"\"),1\",-3\n@a,ok\n"
        );
    }

    #[test]
    fn markdown_copy_escapes_pipes_and_keeps_one_line_per_row() {
        let model = table("cmd,out\n\"a|b\",\"x\ny\"\n*s*,`c`\n");
        assert_eq!(
            to_markdown(&model, &[0, 1]),
            "| cmd | out |\n| --- | --- |\n| a\\|b | x y |\n| \\*s\\* | \\`c\\` |\n"
        );
        let tree = table("{\"a\":{\"b\":1}}");
        assert_eq!(
            to_markdown(&tree, &[1]),
            "| path | value |\n| --- | --- |\n| a.b | 1 |\n"
        );
    }

    #[test]
    fn records_reject_an_open_quote_and_keep_empty_quoted_fields() {
        assert_eq!(records("a,\"b", ',', 10), None);
        let (rows, cut) = records("a,\"\"\n\n\nb,c", ',', 10).unwrap();
        assert_eq!(rows, [vec!["a", ""], vec!["b", "c"]]);
        assert!(!cut);
        let (rows, cut) = records("a\nb\nc\n", ',', 2).unwrap();
        assert_eq!((rows.len(), cut), (2, true));
        let (_, cut) = records("a\nb\n\n  \n", ',', 2).unwrap();
        assert!(!cut);
    }
}
