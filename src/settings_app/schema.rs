// SPDX-License-Identifier: GPL-3.0-or-later
//! The schema of the core settings, built from `table.rs`.

use super::bridge;
use super::table::{Row, K, ROWS, SECTIONS};
use patina_settings::{Choice, Item, Kind, Schema, Section, Value};

/// The message id of the title of a row (`settings.<key>.title`, dots and underscores as dashes).
pub(super) fn title_id(key: &str) -> String {
    format!("settings-{}-title", key.replace(['.', '_'], "-"))
}

pub(super) fn help_id(key: &str) -> String {
    format!("settings-{}-help", key.replace(['.', '_'], "-"))
}

pub(super) fn choice_id(key: &str, value: &str) -> String {
    format!("settings-{}-choice-{}", key.replace(['.', '_'], "-"), value)
}

pub(super) fn section_id(section: &str) -> String {
    format!("settings-section-{section}")
}

fn choices(key: &str, list: &[(&str, &str)]) -> Vec<Choice> {
    list.iter()
        .map(|(value, _)| Choice::new(value, &choice_id(key, value)))
        .collect()
}

pub(super) fn kind_of(row: &Row) -> Kind {
    match row.kind {
        K::Bool => Kind::Bool,
        K::Int(min, max, step) => Kind::Int { min, max, step },
        K::Float(min, max, step) => Kind::Float { min, max, step },
        K::Text => Kind::Text {
            secret: false,
            multiline: false,
        },
        K::Path => Kind::Path,
        K::Choice(list) => Kind::Choice(choices(row.key, list)),
        K::Texts => Kind::List(Box::new(Kind::Text {
            secret: false,
            multiline: false,
        })),
        K::Paths => Kind::List(Box::new(Kind::Path)),
        K::Set(list) => Kind::List(Box::new(Kind::Choice(choices(row.key, list)))),
    }
}

fn item_of(row: &Row, default: Value) -> Item {
    let mut item = Item::new(row.key, &title_id(row.key), kind_of(row), default);
    if row.help.is_some() {
        item = item.help(&help_id(row.key));
    }
    if let Some(expr) = row.when {
        item = item.when(expr);
    }
    if let Some(right) = row.lock {
        item = item.lock(right);
    }
    if row.restart {
        item = item.restart();
    }
    item
}

/// The sections of the core: every plain setting of the 2.x config file, with the defaults of
/// `config::Settings`. An empty section is left out.
pub fn core_sections() -> Vec<Section> {
    let defaults = bridge::plain_values(&crate::config::Settings::default());
    SECTIONS
        .iter()
        .filter_map(|def| {
            let mut section = Section::new(def.id, def.owner, &section_id(def.id), def.order);
            for row in ROWS.iter().filter(|r| r.section == def.id) {
                let default = defaults
                    .get(row.key)
                    .cloned()
                    .unwrap_or_else(|| panic!("{} has no default", row.key));
                section = section.item(item_of(row, default));
            }
            (!section.items.is_empty()).then_some(section)
        })
        .collect()
}

/// The schema of the core alone.
pub fn core_schema() -> Schema {
    core_sections()
        .into_iter()
        .fold(Schema::builder(), |b, s| b.section(s))
        .build()
        .expect("the core schema is valid")
}

/// The schema of the core without the sections of the modules that are off (the settings window
/// of a module that is switched off shows nothing of it; its values stay in `settings.toml`).
pub fn core_schema_for(modules: &crate::commands_facts::ModuleSet) -> Schema {
    core_sections()
        .into_iter()
        .filter(|section| modules.is_enabled(section.owner.as_str()))
        .fold(Schema::builder(), |b, s| b.section(s))
        .build()
        .expect("the core schema is valid")
}

/// Whether a section is one of the core (built from the table), not one a plugin added.
pub fn is_core_section(id: &str) -> bool {
    SECTIONS.iter().any(|def| def.id == id)
}

/// The row of a core key.
pub(super) fn row_of(key: &str) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.key == key)
}
