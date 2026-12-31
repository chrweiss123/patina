// SPDX-License-Identifier: GPL-3.0-or-later
//! The search of the settings window: the items of the schema (`patina_settings::Store::search`
//! over the texts of the window) and the parts of the custom pages (`terms.rs`). The query only
//! lives in the window's state.

use super::schema;
use super::terms::{self, Anchor, Feature, MAX_HITS, MIN_QUERY_CHARS};
use super::titles::{Catalog, SearchTitles};
use crate::i18n::tr;
use crate::settings_ui::Category;
use patina_settings::{Schema, Store};

/// What a hit leads to on its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    /// The row with this title (as shown).
    Row(String),
    /// The heading with this title (as shown).
    Section(String),
    /// The page itself.
    Page,
}

/// One hit: where it is and what it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub page: Category,
    pub label: String,
    /// "Page › Section", as the hit shows it.
    pub place: String,
    pub advanced: bool,
    pub goal: Goal,
    /// Opens the page of a module or plugin (its section id) instead of `page`.
    pub extra: Option<String>,
}

fn place_of(page: Category, group: Option<&'static str>) -> String {
    let section = page.section();
    let page_name = if section.pages().len() > 1 {
        format!("{} › {}", section.label(), page.label())
    } else {
        page.label().to_owned()
    };
    match group {
        Some(group) => format!("{page_name} › {}", tr(group)),
        None => page_name,
    }
}

/// The hits for `query`: items of the schema first, then the parts of the custom pages.
pub fn find(
    schema: &Schema,
    catalog: &Catalog,
    when: &patina_when::Context,
    query: &str,
    ready: impl Fn(Feature) -> bool,
) -> Vec<Found> {
    let query = query.trim();
    if query.chars().count() < MIN_QUERY_CHARS {
        return Vec::new();
    }
    let mut found = Vec::new();
    // A term of a custom page that names the same thing as an item says better where it is
    // on its page (a heading, not a row): the item takes its anchor.
    let mut taken = std::collections::BTreeSet::new();
    for hit in Store::search(schema, &SearchTitles(catalog), query) {
        let Some(item) = schema.item(&hit.key) else {
            continue;
        };
        let label = catalog.shown(&item.title);
        let row = schema::row_of(&hit.key);
        let term = row.and_then(|row| {
            terms::ENTRIES
                .iter()
                .position(|e| e.page == row.page && e.label == row.title)
        });
        if let Some(index) = term {
            taken.insert(index);
        }
        if !item.visible(when) {
            continue;
        }
        match (row, term.and_then(|i| terms::ENTRIES.get(i))) {
            (Some(_), Some(entry)) => found.push(found_of_term(entry)),
            (Some(row), None) => found.push(Found {
                page: row.page,
                place: place_of(row.page, row.group),
                advanced: row.advanced,
                goal: goal_of_item(&hit.key, &label),
                label,
                extra: None,
            }),
            (None, _) => {
                let section = schema.section_of(&hit.key);
                found.push(Found {
                    page: Category::Plugins,
                    place: section.map(|s| catalog.shown(&s.title)).unwrap_or_default(),
                    advanced: false,
                    goal: Goal::Row(label.clone()),
                    label,
                    extra: section.map(|s| s.id.clone()),
                });
            }
        }
    }
    for index in terms::search(query, ready) {
        if taken.contains(&index) {
            continue;
        }
        let Some(entry) = terms::ENTRIES.get(index) else {
            continue;
        };
        found.push(found_of_term(entry));
    }
    found.truncate(MAX_HITS);
    found
}

fn found_of_term(entry: &terms::Entry) -> Found {
    Found {
        page: entry.page,
        label: tr(entry.label).to_owned(),
        place: entry.location(),
        advanced: entry.advanced,
        goal: match entry.anchor {
            Anchor::Row(label) => Goal::Row(tr(label).to_owned()),
            Anchor::Section(title) => Goal::Section(tr(title).to_owned()),
            Anchor::Page => Goal::Page,
        },
        extra: None,
    }
}

/// Where an item is on its page: most are rows; the colour scheme and the font are drawn under
/// a heading of the page.
fn goal_of_item(key: &str, label: &str) -> Goal {
    match key {
        "appearance.scheme" => Goal::Section(tr("Color scheme").to_owned()),
        "appearance.accent" => Goal::Section(tr("Accent color").to_owned()),
        "appearance.font_size" => Goal::Section(tr("Font").to_owned()),
        _ => Goal::Row(label.to_owned()),
    }
}
