// SPDX-License-Identifier: GPL-3.0-or-later
//! Minimal translation layer. The English text is the key; the only other
//! language is German. Texts with variables use `{name}` placeholders that the
//! caller fills in with `str::replace` after `tr()`.
//!
//! German entries live in `i18n/de_<area>.rs` (one file per feature area, so
//! parallel work does not collide). Missing entries fall back to English.

use std::sync::atomic::{AtomicU8, Ordering};

mod de_config;
mod de_core;
mod de_fixes;
mod de_keymap;
mod de_palette;
mod de_panes;
mod de_settings;
mod de_keysui;
mod de_terminal;

const TABLES: [&[(&str, &str)]; 9] = [
    de_core::ENTRIES,
    de_fixes::ENTRIES,
    de_config::ENTRIES,
    de_keymap::ENTRIES,
    de_palette::ENTRIES,
    de_panes::ENTRIES,
    de_settings::ENTRIES,
    de_keysui::ENTRIES,
    de_terminal::ENTRIES,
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

/// Applies the language setting: `None` = automatic (system language).
/// This is the single seam between the settings and the translation layer.
#[allow(dead_code)] // called by the settings once they exist
pub fn apply_language(setting: Option<Lang>) {
    set_language(setting.unwrap_or_else(detect_system_language));
}

#[allow(dead_code)] // used by the settings dialog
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

/// Replaces `{name}` placeholders in a (translated) template.
pub fn fill(template: &str, args: &[(&str, &str)]) -> String {
    args.iter().fold(template.to_owned(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// German names of the modifier and key words in a chord label.
const GERMAN_KEYS: &[(&str, &str)] = &[
    ("Ctrl", "Strg"),
    ("Shift", "Umschalt"),
    ("PageUp", "Bild↑"),
    ("PageDown", "Bild↓"),
    ("Enter", "Eingabe"),
    ("Backspace", "Rücktaste"),
    ("Delete", "Entf"),
    ("Insert", "Einfg"),
    ("Home", "Pos1"),
    ("End", "Ende"),
    ("Escape", "Esc"),
    ("Space", "Leertaste"),
];

/// Translates the key names of an English chord label such as
/// "Ctrl+Shift+PageUp" ("Strg+Umschalt+Bild↑" in German). Unknown parts
/// (letters, "Alt", "Comma", …) stay unchanged.
pub fn tr_chord(label: &str) -> String {
    if language() == Lang::En {
        return label.to_owned();
    }
    label
        .split('+')
        .map(|part| GERMAN_KEYS.iter().find(|(english, _)| *english == part).map_or(part, |(_, german)| german))
        .collect::<Vec<_>>()
        .join("+")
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

    /// The language is a process-wide global: reset it after each change.
    struct ResetLanguage;
    impl Drop for ResetLanguage {
        fn drop(&mut self) {
            set_language(Lang::En);
        }
    }

    #[test]
    fn tr_follows_the_selected_language() {
        let _reset = ResetLanguage;
        set_language(Lang::En);
        assert_eq!(tr("Copy"), "Copy");
        set_language(Lang::De);
        assert_eq!(tr("Copy"), "Kopieren");
        assert_eq!(tr("Close pane"), "Pane schließen");
        // Unknown texts fall back to English.
        assert_eq!(tr("No such text"), "No such text");
        set_language(Lang::En);
        assert_eq!(tr("Copy"), "Copy");
    }

    #[test]
    fn apply_language_overrides_the_system_language() {
        let _reset = ResetLanguage;
        apply_language(Some(Lang::De));
        assert_eq!(language(), Lang::De);
        apply_language(Some(Lang::En));
        assert_eq!(language(), Lang::En);
    }

    #[test]
    fn chord_labels_are_translated() {
        let _reset = ResetLanguage;
        assert_eq!(tr_chord("Ctrl+Shift+PageUp"), "Ctrl+Shift+PageUp");
        set_language(Lang::De);
        assert_eq!(tr_chord("Ctrl+Shift+C"), "Strg+Umschalt+C");
        assert_eq!(tr_chord("Ctrl+Shift+PageUp"), "Strg+Umschalt+Bild↑");
        assert_eq!(tr_chord("Ctrl+PageDown"), "Strg+Bild↓");
        assert_eq!(tr_chord("Alt+Comma"), "Alt+Comma");
        assert_eq!(tr_chord("F11"), "F11");
    }

    #[test]
    fn fill_replaces_placeholders() {
        assert_eq!(fill("a {x} b {y} {x}", &[("x", "1"), ("y", "2")]), "a 1 b 2 1");
    }

    fn has_german(text: &str) -> bool {
        TABLES.iter().flat_map(|table| table.iter()).any(|(english, _)| *english == text)
    }

    #[test]
    fn core_ui_texts_have_german_translations() {
        // Texts passed to `tr()` as literals in these files.
        for source in [
            include_str!("updater.rs"),
            include_str!("search.rs"),
            include_str!("settings_ui.rs"),
            include_str!("settings_pages.rs"),
        ] {
            for part in source.split("tr(\"").skip(1) {
                let key = &part[..part.find('"').expect("closing quote")];
                assert!(has_german(key), "missing German text: {key}");
            }
        }
        // Texts that reach `tr()` through variables.
        for entry in crate::menu::items(true, &crate::keymap::Keymap::default()) {
            if let crate::menu::Item::Entry(entry) = entry {
                assert!(has_german(entry.label), "missing German text: {}", entry.label);
            }
        }
        for key in ["Update now", "Later", "Close"] {
            assert!(has_german(key), "missing German text: {key}");
        }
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
