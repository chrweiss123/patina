// SPDX-License-Identifier: GPL-3.0-or-later
//! The rows of a `tree` setting (plugin API 7.1): a short list, up to three levels deep, that a
//! plugin writes with `settings.set` as JSON text and the settings page shows read-only:
//!
//! ```json
//! [{"label":"web-01","value":"3 open","color":"danger","children":[{"label":"disk full"}]}]
//! ```
//!
//! Nothing here can draw outside a row: text only, bounded, no hidden characters, the colour one
//! of the design tokens the manifest allows for a choice.

use serde::{Deserialize, Serialize};

use super::manifest::CHOICE_COLORS;
use crate::cleantext::is_hidden;

/// Rows of all levels together.
pub const MAX_ROWS: usize = 200;
/// Levels (the rows of the list, their children, and theirs).
pub const MAX_LEVELS: usize = 3;
/// Characters of a label or a value.
pub const MAX_TEXT: usize = 120;
/// Bytes of the whole text.
pub const MAX_BYTES: usize = 32 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Row>,
}

fn text_ok(t: &str) -> bool {
    t.chars().count() <= MAX_TEXT && !t.chars().any(|c| is_hidden(c) || c.is_control())
}

fn check(rows: &[Row], level: usize, count: &mut usize) -> Result<(), String> {
    if level > MAX_LEVELS {
        return Err(format!("more than {MAX_LEVELS} levels"));
    }
    for row in rows {
        *count += 1;
        if *count > MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
        if row.label.is_empty() || !text_ok(&row.label) || !text_ok(&row.value) {
            return Err(format!(
                "a label is empty, or a label or value is longer than {MAX_TEXT} characters or has control characters"
            ));
        }
        if let Some(color) = &row.color {
            if !CHOICE_COLORS.contains(&color.as_str()) {
                return Err(format!("{color:?} is none of {}", CHOICE_COLORS.join(", ")));
            }
        }
        check(&row.children, level + 1, count)?;
    }
    Ok(())
}

/// The rows of `text` (empty text: none), or why it is refused.
pub fn parse(text: &str) -> Result<Vec<Row>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    if text.len() > MAX_BYTES {
        return Err(format!("the text is longer than {MAX_BYTES} bytes"));
    }
    let rows: Vec<Row> =
        serde_json::from_str(text).map_err(|e| format!("not a list of rows: {e}"))?;
    check(&rows, 1, &mut 0)?;
    Ok(rows)
}

/// The rows in their normal form (what is kept).
pub fn canonical(rows: &[Row]) -> String {
    if rows.is_empty() {
        return String::new();
    }
    serde_json::to_string(rows).unwrap_or_default()
}

/// The rows with their level (1 to [`MAX_LEVELS`]), in reading order.
pub fn flat(rows: &[Row]) -> Vec<(usize, &Row)> {
    fn walk<'a>(rows: &'a [Row], level: usize, out: &mut Vec<(usize, &'a Row)>) {
        for row in rows {
            out.push((level, row));
            walk(&row.children, level + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(rows, 1, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_kept_in_their_normal_form() {
        let text = r#" [ {"label":"a","value":"","children":[{"label":"b","color":"danger"}]} ] "#;
        let rows = parse(text).unwrap();
        let normal = canonical(&rows);
        assert_eq!(
            normal,
            r#"[{"label":"a","children":[{"label":"b","color":"danger"}]}]"#
        );
        assert_eq!(parse(&normal).unwrap(), rows);
        assert_eq!(
            flat(&rows)
                .iter()
                .map(|(l, r)| (*l, r.label.as_str()))
                .collect::<Vec<_>>(),
            [(1, "a"), (2, "b")]
        );
        assert_eq!(parse("").unwrap(), []);
        assert_eq!(canonical(&[]), "");
    }

    #[test]
    fn what_could_misuse_the_page_is_refused() {
        let deep = r#"[{"label":"1","children":[{"label":"2","children":[{"label":"3","children":[{"label":"4"}]}]}]}]"#;
        let many = format!("[{}]", vec![r#"{"label":"x"}"#; MAX_ROWS + 1].join(","));
        let long = format!(r#"[{{"label":"{}"}}]"#, "x".repeat(MAX_TEXT + 1));
        for (text, why) in [
            (deep, "levels"),
            (many.as_str(), "rows"),
            (long.as_str(), "longer"),
            (r#"[{"label":""}]"#, "empty"),
            (r#"[{"label":"a\nb"}]"#, "control"),
            (r#"[{"label":"a\u202eb"}]"#, "control"),
            (r##"[{"label":"a","color":"#ff0000"}]"##, "none of"),
            (r#"[{"label":"a","style":"x"}]"#, "unknown"),
            (r#"{"label":"a"}"#, "list"),
            ("[", "list"),
        ] {
            assert!(parse(text).is_err(), "{why}: {text}");
        }
        assert!(parse(&"[".repeat(100_000)).is_err());
        assert!(
            parse(&" ".repeat(MAX_BYTES + 1)).is_ok(),
            "blank text is no rows"
        );
    }
}
