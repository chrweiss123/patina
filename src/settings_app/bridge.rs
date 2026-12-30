// SPDX-License-Identifier: GPL-3.0-or-later
//! `config::Settings` (the typed settings the program runs on) and the plain values of the
//! schema. The settings stay the source of truth at run time; the schema values are how they are
//! edited, searched, reset and written to `settings.toml`.

use super::table::{K, ROWS};
use crate::config::{self, Settings};
use patina_settings::Value;
use std::collections::BTreeMap;

/// The value of every plain setting in `settings`, by key.
pub fn plain_values(settings: &Settings) -> BTreeMap<String, Value> {
    let entries: BTreeMap<String, config::Value> = config::entries(&config::serialize(settings))
        .into_iter()
        .collect();
    ROWS.iter()
        .map(|row| {
            let value = entries.get(row.key).map_or_else(
                || match row.kind {
                    K::Texts | K::Paths | K::Set(_) => Value::List(Vec::new()),
                    _ => Value::Text(String::new()),
                },
                from_config,
            );
            (row.key.to_owned(), value)
        })
        .collect()
}

fn from_config(v: &config::Value) -> Value {
    match v {
        config::Value::Str(s) => Value::Text(s.clone()),
        config::Value::Bool(b) => Value::Bool(*b),
        config::Value::Int(i) => Value::Int(*i),
        // Through the text, so 13.1f32 is 13.1 and not 13.100000381.
        config::Value::Float(f) => Value::Float(f.to_string().parse().unwrap_or(f64::from(*f))),
        config::Value::Array(items) => {
            Value::List(items.iter().cloned().map(Value::Text).collect())
        }
    }
}

fn to_config(v: &Value) -> Option<config::Value> {
    Some(match v {
        Value::Bool(b) => config::Value::Bool(*b),
        Value::Int(i) => config::Value::Int(*i),
        Value::Float(f) => config::Value::Float(*f as f32),
        Value::Text(s) => config::Value::Str(s.clone()),
        Value::List(items) => config::Value::Array(
            items
                .iter()
                .map(|i| match i {
                    Value::Text(s) => Some(s.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
        ),
    })
}

/// The text `settings.toml` values become for the config reader (`[table]` / `name = value`).
fn config_text<'a>(values: impl IntoIterator<Item = (&'a str, &'a Value)>) -> String {
    let mut by_table: BTreeMap<&str, String> = BTreeMap::new();
    for (key, value) in values {
        let (Some((table, name)), Some(value)) = (key.split_once('.'), to_config(value)) else {
            continue;
        };
        by_table
            .entry(table)
            .or_default()
            .push_str(&format!("{name} = {}\n", config::value_text(&value)));
    }
    by_table
        .into_iter()
        .map(|(table, lines)| format!("[{table}]\n{lines}\n"))
        .collect()
}

/// `settings` with these values set. A value the settings refuse (out of range for them) keeps
/// its old value; read the values back with [`plain_values`] to see what counts.
pub fn apply<'a>(
    settings: &Settings,
    values: impl IntoIterator<Item = (&'a str, &'a Value)>,
) -> Settings {
    config::apply_keys(&config_text(values), settings)
}

/// Whether `key` is a plain setting of the core (it lives in `settings.toml`, not in the
/// config file).
pub fn is_plain(key: &str) -> bool {
    ROWS.iter().any(|row| row.key == key)
}
