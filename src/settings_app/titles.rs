// SPDX-License-Identifier: GPL-3.0-or-later
//! The texts of the schema: the English text of a message id is the key of the translation
//! tables (`tr()`); modules and plugins add the texts of their own sections.

use super::schema::{choice_id, help_id, section_id, title_id};
use super::table::{K, ROWS, SECTIONS};
use crate::i18n::{other_language, tr, tr_in};
use patina_ids::{ModuleId, MsgRef};
use patina_settings::Titles;
use std::collections::HashMap;
use std::sync::OnceLock;

/// message id -> English text of the core.
fn core_texts() -> &'static HashMap<String, &'static str> {
    static TEXTS: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    TEXTS.get_or_init(|| {
        let mut map = HashMap::new();
        for def in SECTIONS {
            map.insert(section_id(def.id), def.title);
        }
        for row in ROWS {
            map.insert(title_id(row.key), row.title);
            if let Some(help) = row.help {
                map.insert(help_id(row.key), help);
            }
            if let K::Choice(list) | K::Set(list) = row.kind {
                for (value, title) in list {
                    map.insert(choice_id(row.key, value), title);
                }
            }
        }
        map
    })
}

/// message id of a title -> the words that find the item besides its title (both languages).
fn core_words() -> &'static HashMap<String, &'static str> {
    static WORDS: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    WORDS.get_or_init(|| {
        ROWS.iter()
            .filter(|row| !row.words.is_empty())
            .map(|row| (title_id(row.key), row.words))
            .collect()
    })
}

/// The texts of the window: the core's and those added by modules and plugins (already in the
/// shown language: a module or plugin brings its own catalogue).
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    added: HashMap<String, String>,
}

impl Catalog {
    /// A text of a module or plugin section.
    pub fn add(&mut self, id: &str, text: &str) {
        self.added.insert(id.to_owned(), text.to_owned());
    }

    /// The text as shown now. An unknown id shows as itself, never as nothing.
    pub fn shown(&self, id: &MsgRef) -> String {
        match core_texts().get(id.as_str()) {
            Some(english) => tr(english).to_owned(),
            None => self
                .added
                .get(id.as_str())
                .cloned()
                .unwrap_or_else(|| id.as_str().to_owned()),
        }
    }
}

/// What the search compares: the text in the shown and in the other language, so a German word
/// finds the English interface and the other way round.
pub struct SearchTitles<'a>(pub &'a Catalog);

impl Titles for SearchTitles<'_> {
    fn text(&self, _owner: &ModuleId, id: &MsgRef) -> String {
        match core_texts().get(id.as_str()) {
            Some(english) => format!(
                "{} {} {}",
                tr(english),
                tr_in(other_language(), english),
                core_words().get(id.as_str()).copied().unwrap_or_default()
            ),
            None => self.0.shown(id),
        }
    }
}

/// The English texts of the core, for the translation test.
#[cfg(test)]
pub(super) fn english_texts() -> impl Iterator<Item = &'static str> {
    core_texts().values().copied()
}
