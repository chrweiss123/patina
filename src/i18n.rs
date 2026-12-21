// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal translation layer. The English text is the key; the only other
//! language is German. Texts with variables use `{name}` placeholders that the
//! caller fills in with `str::replace` after `tr()`.
//!
//! German entries live in `i18n/de_<area>.rs` (one file per feature area, so
//! parallel work does not collide). Missing entries fall back to English.

// Scaffold: remove this once the UI uses `tr()` everywhere.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU8, Ordering};

mod de_config;
mod de_core;
mod de_fixes;
mod de_keymap;
mod de_palette;
mod de_panes;

const TABLES: [&[(&str, &str)]; 6] = [
    de_core::ENTRIES,
    de_fixes::ENTRIES,
    de_config::ENTRIES,
    de_keymap::ENTRIES,
    de_palette::ENTRIES,
    de_panes::ENTRIES,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Sets the language used by `tr()` (takes effect on the next redraw).
pub fn set_language(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

pub fn language() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::De as u8 { Lang::De } else { Lang::En }
}

/// Language from the locale variables: the first non-empty one of
/// `LC_ALL`, `LC_MESSAGES`, `LANG` decides; English is the fallback.
pub fn detect_system_language() -> Lang {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty());
    match value {
        Some(value) => lang_from_locale(&value),
        None => Lang::En,
    }
}

/// `de`, `de_DE.UTF-8`, `de_AT@euro` → German; everything else → English.
pub fn lang_from_locale(locale: &str) -> Lang {
    let code = locale.split(['_', '.', '@']).next().unwrap_or("");
    if code.eq_ignore_ascii_case("de") { Lang::De } else { Lang::En }
}

/// Translates an English UI text; unknown texts and English mode return it unchanged.
pub fn tr(text: &'static str) -> &'static str {
    if language() == Lang::En {
        return text;
    }
    TABLES
        .iter()
        .flat_map(|table| table.iter())
        .find(|(english, _)| *english == text)
        .map_or(text, |(_, german)| german)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found: Vec<&str> = text.match_indices('{').filter_map(|(start, _)| {
            text[start..].find('}').map(|end| &text[start..start + end + 1])
        }).collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn locale_detection() {
        assert_eq!(lang_from_locale("de_DE.UTF-8"), Lang::De);
        assert_eq!(lang_from_locale("de"), Lang::De);
        assert_eq!(lang_from_locale("de_AT@euro"), Lang::De);
        assert_eq!(lang_from_locale("en_US.UTF-8"), Lang::En);
        assert_eq!(lang_from_locale("C"), Lang::En);
        assert_eq!(lang_from_locale(""), Lang::En);
    }

    #[test]
    fn catalogs_are_consistent() {
        let mut seen = std::collections::HashSet::new();
        for (english, german) in TABLES.iter().flat_map(|table| table.iter()) {
            assert!(seen.insert(*english), "duplicate key: {english}");
            assert_eq!(placeholders(english), placeholders(german), "placeholders differ: {english}");
            assert!(!german.is_empty(), "empty translation: {english}");
        }
    }
}
