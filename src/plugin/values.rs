// SPDX-License-Identifier: GPL-3.0-or-later
//! The values of a plugin's settings (the sections of plugin.toml): one TOML file per plugin in
//! `<data>/plugin-settings/<id>.toml`. A value is checked against what the manifest declared (kind,
//! range, choices) when it is read and when it is set; a key the manifest does not declare is not
//! kept. Secret text fields never get here: the keyring keeps them (`secret.rs`).
//!
//! Plain Rust: the plugin worker reads and writes values through [`Values`] behind a lock.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use super::manifest::{Manifest, SettingItem, SettingKind, SettingValue};

pub const DIR: &str = "plugin-settings";
/// The longest text value (bytes).
pub const MAX_TEXT: usize = 8 << 10;
const MAX_FILE: u64 = 256 << 10;

pub fn path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(DIR).join(format!("{id}.toml"))
}

/// The declared items of a manifest by key.
fn items(m: &Manifest) -> BTreeMap<&str, &SettingItem> {
    m.settings
        .iter()
        .flat_map(|s| s.items.iter())
        .map(|i| (i.key.as_str(), i))
        .collect()
}

/// Whether the item is kept in the keyring and not in the file.
pub fn is_secret(item: &SettingItem) -> bool {
    matches!(item.kind, SettingKind::Text { secret: true, .. })
}

/// `value` as the item's kind allows it: the value, or why not.
pub fn check(item: &SettingItem, value: &SettingValue) -> Result<SettingValue, String> {
    match (&item.kind, value) {
        (SettingKind::Flag, SettingValue::Flag(_)) => Ok(value.clone()),
        (SettingKind::Integer { min, max, .. }, SettingValue::Integer(n)) => {
            if (min..=max).contains(&n) {
                Ok(value.clone())
            } else {
                Err(format!("{n} is not between {min} and {max}"))
            }
        }
        (SettingKind::Number { min, max, .. }, SettingValue::Number(n)) => {
            if n.is_finite() && *n >= *min && *n <= *max {
                Ok(value.clone())
            } else {
                Err(format!("{n} is not between {min} and {max}"))
            }
        }
        (SettingKind::Text { secret: false, .. }, SettingValue::Text(t)) => {
            if t.len() <= MAX_TEXT {
                Ok(value.clone())
            } else {
                Err(format!("the text is longer than {MAX_TEXT} bytes"))
            }
        }
        (SettingKind::Text { secret: true, .. }, _) => {
            Err("a secret is kept in the keyring, not in the settings".to_owned())
        }
        (SettingKind::Choice(list), SettingValue::Text(t)) => {
            if list.iter().any(|(v, _, _)| v == t) {
                Ok(value.clone())
            } else {
                Err("not one of the choices".to_owned())
            }
        }
        // An address of the schema in its normal form, or nothing.
        (SettingKind::NetTarget(schema), SettingValue::Text(t)) => {
            if t.trim().is_empty() {
                return Ok(SettingValue::Text(String::new()));
            }
            super::net::parse_target(t, schema).map(|entry| SettingValue::Text(entry.id()))
        }
        // The rows of a tree in their normal form; the page only shows them.
        (SettingKind::Tree, SettingValue::Text(t)) => {
            super::tree::parse(t).map(|rows| SettingValue::Text(super::tree::canonical(&rows)))
        }
        (SettingKind::Button { .. }, _) => Err("a button holds no value".to_owned()),
        (SettingKind::Color, SettingValue::Text(t)) => {
            if patina_tokens::Tokens::dark().color_named(t).is_some() {
                Ok(value.clone())
            } else {
                Err("not the name of a colour".to_owned())
            }
        }
        // An integer where a number is declared is fine (TOML and JSON write `3` for `3.0`).
        (SettingKind::Number { .. }, SettingValue::Integer(n)) => {
            check(item, &SettingValue::Number(*n as f64))
        }
        _ => Err("the value has the wrong type".to_owned()),
    }
}

/// The values of one plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    manifest: Manifest,
    set: BTreeMap<String, SettingValue>,
}

impl Values {
    /// Only the defaults of the manifest.
    pub fn defaults(manifest: &Manifest) -> Values {
        Values {
            manifest: manifest.clone(),
            set: BTreeMap::new(),
        }
    }

    /// Reads the file of the plugin; what does not fit the manifest is left out (with the
    /// problems named). A missing file is not a problem.
    pub fn load(data_dir: &Path, manifest: &Manifest) -> (Values, Vec<String>) {
        let mut v = Values::defaults(manifest);
        let mut problems = Vec::new();
        let text = match crate::config::read_bounded(&path(data_dir, &manifest.id), MAX_FILE) {
            Ok(Some(text)) => text,
            Ok(None) => return (v, problems),
            Err(e) => {
                problems.push(format!("{}: {e}", manifest.id));
                return (v, problems);
            }
        };
        let table: toml::Table = match text.parse() {
            Ok(t) => t,
            Err(e) => {
                problems.push(format!("{}: settings file: {}", manifest.id, e.message()));
                return (v, problems);
            }
        };
        let declared = items(manifest);
        for (key, raw) in table {
            let Some(item) = declared.get(key.as_str()) else {
                problems.push(format!("{}: unknown setting {key}", manifest.id));
                continue;
            };
            let value = match raw {
                toml::Value::Boolean(b) => SettingValue::Flag(b),
                toml::Value::Integer(n) => SettingValue::Integer(n),
                toml::Value::Float(n) => SettingValue::Number(n),
                toml::Value::String(t) => SettingValue::Text(t),
                _ => {
                    problems.push(format!("{}: setting {key}: wrong type", manifest.id));
                    continue;
                }
            };
            match check(item, &value) {
                Ok(value) => {
                    v.set.insert(key, value);
                }
                Err(e) => problems.push(format!("{}: setting {key}: {e}", manifest.id)),
            }
        }
        (v, problems)
    }

    /// The value of `key`: the one set, or the default; `None` for a key the manifest does not
    /// declare.
    pub fn get(&self, key: &str) -> Option<SettingValue> {
        let item = *items(&self.manifest).get(key)?;
        Some(
            self.set
                .get(key)
                .cloned()
                .unwrap_or_else(|| item.default.clone()),
        )
    }

    /// Sets a value (checked); `Ok(true)` when it changed.
    pub fn set(&mut self, key: &str, value: SettingValue) -> Result<bool, String> {
        let declared = items(&self.manifest);
        let item = declared
            .get(key)
            .ok_or_else(|| "no such setting".to_owned())?;
        let value = check(item, &value)?;
        let before = self.get(key);
        if value == item.default {
            self.set.remove(key);
        } else {
            self.set.insert(key.to_owned(), value);
        }
        Ok(self.get(key) != before)
    }

    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let p = path(data_dir, &self.manifest.id);
        if self.set.is_empty() {
            return match std::fs::remove_file(&p) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let mut table = toml::Table::new();
        for (k, v) in &self.set {
            table.insert(
                k.clone(),
                match v {
                    SettingValue::Flag(b) => toml::Value::Boolean(*b),
                    SettingValue::Integer(n) => toml::Value::Integer(*n),
                    SettingValue::Number(n) => toml::Value::Float(*n),
                    SettingValue::Text(t) => toml::Value::String(t.clone()),
                },
            );
        }
        let text = format!(
            "# The values of this plugin's settings (Patina).\n{}",
            toml::to_string(&table).map_err(io::Error::other)?
        );
        crate::config::write_atomic(&p, |f| io::Write::write_all(f, text.as_bytes()))
    }
}

/// Removes the file of a plugin that is removed.
pub fn remove(data_dir: &Path, id: &str) -> io::Result<()> {
    match std::fs::remove_file(path(data_dir, id)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
