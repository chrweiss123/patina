// SPDX-License-Identifier: GPL-3.0-or-later
//! Installed monospace fonts, read from the font database that the renderer
//! already holds (no extra process, no extra dependency).

use std::sync::OnceLock;

use iced::advanced::graphics::text::font_system;

/// Family names of all installed monospace fonts (including the bundled one),
/// sorted and without duplicates. Read once and cached.
pub fn installed_monospace() -> Vec<String> {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(read_families).clone()
}

fn read_families() -> Vec<String> {
    let mut system = font_system().write().expect("font system not poisoned");
    // Only the first family name of a face: the English US name comes first.
    let names = system
        .raw()
        .db()
        .faces()
        .filter(|face| face.monospaced)
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()));
    normalize(names)
}

/// Sorts case-insensitively, drops duplicates and empty names.
fn normalize(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = names.into_iter().filter(|name| !name.trim().is_empty()).collect();
    names.sort_by_key(|name| (name.to_lowercase(), name.clone()));
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_is_listed_sorted_and_unique() {
        // Loads the bundled fonts into the renderer's font database.
        let _ = crate::view::measure_cell(14.0);
        let fonts = installed_monospace();
        assert!(fonts.iter().any(|name| name == "DejaVu Sans Mono"), "{fonts:?}");
        let mut expected = fonts.clone();
        expected.sort_by_key(|name| (name.to_lowercase(), name.clone()));
        expected.dedup();
        assert_eq!(fonts, expected);
    }

    #[test]
    fn normalize_sorts_and_dedupes() {
        let names = ["b", "A", "b", "", "a"].map(String::from);
        assert_eq!(normalize(names), ["A", "a", "b"]);
    }
}
