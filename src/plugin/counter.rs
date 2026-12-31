// SPDX-License-Identifier: GPL-3.0-or-later
//! The number of a counter item in a bar. A plugin sends it on the channel of the item
//! (`events.publish`, the name of the channel is the item's id) as text: a whole number, or a
//! JSON object `{"value": 3, "color": "success"}`. What comes in is untrusted, so the reading
//! is strict: one whole number within `i64`, a colour of the plugin colour tokens or none, and
//! nothing else is looked at.

/// The longest text that is looked at.
pub const MAX_LEN: usize = 256;

/// The colours a counter may have: the names of the plugin API (`color` of the WIT file).
pub const COLORS: [&str; 10] = [
    "default", "dim", "accent", "success", "warning", "danger", "info", "yellow", "orange",
    "purple",
];

/// A counter as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub value: i64,
    /// One of [`COLORS`].
    pub color: &'static str,
}

/// The reading slot of the counter `index` of an item that has several.
pub fn slot(channel: &str, index: usize) -> String {
    format!("{channel}#{index}")
}

/// The most counters of one item.
pub const MAX_COUNTERS: usize = 16;

/// The readings of an item with several counters: a JSON list with one entry per counter that
/// changes, each a whole number or an object as for one counter, or `null` to leave the counter
/// as it is. Never longer than `previous`. `None` when anything is wrong (nothing changes then).
pub fn parse_list(data: &str, previous: &[Reading]) -> Option<Vec<Reading>> {
    if data.len() > MAX_LEN * MAX_COUNTERS {
        return None;
    }
    let serde_json::Value::Array(list) = serde_json::from_str(data.trim()).ok()? else {
        return None;
    };
    if list.len() > previous.len() {
        return None;
    }
    let mut out = previous.to_vec();
    for (i, entry) in list.iter().enumerate() {
        if entry.is_null() {
            continue;
        }
        out[i] = parse(&entry.to_string(), previous[i].color)?;
    }
    Some(out)
}

/// The colour token `name` names, if it is one.
pub fn color_of(name: &str) -> Option<&'static str> {
    COLORS.iter().copied().find(|c| *c == name)
}

/// The reading of `data`, or `None` when it is neither a whole number nor an object with a whole
/// `value` (and, if there is a `color`, a known one). `previous` is the colour that stays when
/// the data has none.
pub fn parse(data: &str, previous: &'static str) -> Option<Reading> {
    if data.len() > MAX_LEN {
        return None;
    }
    let text = data.trim();
    if let Ok(value) = text.parse::<i64>() {
        return Some(Reading {
            value,
            color: previous,
        });
    }
    let serde_json::Value::Object(map) = serde_json::from_str(text).ok()? else {
        return None;
    };
    let value = map.get("value")?.as_i64()?;
    let color = match map.get("color") {
        None => previous,
        Some(serde_json::Value::String(name)) => color_of(name)?,
        Some(_) => return None,
    };
    Some(Reading { value, color })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(data: &str) -> Option<(i64, &'static str)> {
        parse(data, "default").map(|r| (r.value, r.color))
    }

    #[test]
    fn a_whole_number_or_an_object_with_one_is_read() {
        assert_eq!(read("42"), Some((42, "default")));
        assert_eq!(read("  -7\n"), Some((-7, "default")));
        assert_eq!(read(&i64::MAX.to_string()), Some((i64::MAX, "default")));
        assert_eq!(read(r#"{"value": 3}"#), Some((3, "default")));
        assert_eq!(
            read(r#"{"value": 3, "color": "success", "more": [1]}"#),
            Some((3, "success"))
        );
        // The colour stays when the data has none.
        assert_eq!(parse("5", "danger").map(|r| r.color), Some("danger"));
        assert_eq!(
            parse(r#"{"value":5}"#, "danger").map(|r| r.color),
            Some("danger")
        );
    }

    #[test]
    fn everything_else_is_refused() {
        for bad in [
            "",
            "x",
            "1.5",
            "1e3",
            "0x10",
            "9223372036854775808",
            "[1]",
            "null",
            r#""3""#,
            r#"{"value": "3"}"#,
            r#"{"value": 1.5}"#,
            r#"{"value": 1e30}"#,
            r#"{"color": "red"}"#,
            r#"{"value": 1, "color": "magenta"}"#,
            r#"{"value": 1, "color": "red"}"#,
            r#"{"value": 1, "color": 3}"#,
            r#"{"value": 1, "color": null}"#,
        ] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
        let long = format!("{}1", " ".repeat(MAX_LEN));
        assert_eq!(read(&long), None);
    }

    #[test]
    fn every_colour_is_one_the_plugin_api_can_name() {
        for name in COLORS {
            assert_eq!(color_of(name), Some(name));
        }
        assert_eq!(color_of("red"), None);
    }
}
