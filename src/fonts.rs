// SPDX-License-Identifier: GPL-3.0-or-later
//! The bundled fonts (static TrueType files, SIL OFL / Bitstream Vera) and the
//! installed monospace fonts, read from the font database that the renderer
//! already holds (no extra process, no extra dependency).

use std::sync::OnceLock;

use iced::advanced::graphics::text::font_system;
use iced::font::Weight;
use iced::Font;

/// All bundled font files (see `assets/fonts`), so rendering and cell metrics are
/// the same everywhere. Static files only: variable fonts do not give reliable
/// weights in the renderer's text stack.
pub const FONT_FILES: [&[u8]; 11] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-Bold.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-Oblique.ttf"),
    include_bytes!("../assets/fonts/DejaVuSansMono-BoldOblique.ttf"),
];

/// Family of the bundled default terminal font.
pub const TERMINAL_FAMILY: &str = "JetBrains Mono";
/// Family of the bundled alternative terminal font.
#[cfg(test)]
pub const DEJAVU_FAMILY: &str = "DejaVu Sans Mono";

/// The UI font (Regular); also the application's default font.
pub const UI_FONT: Font = Font::with_name("Inter");
/// UI font, Medium weight (tab labels, buttons).
pub const UI_MEDIUM: Font = Font {
    weight: Weight::Medium,
    ..UI_FONT
};
/// UI font, SemiBold weight (headings).
pub const UI_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..UI_FONT
};
/// The default terminal font (used when no family is configured).
pub const TERMINAL_FONT: Font = Font::with_name(TERMINAL_FAMILY);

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
    let mut names: Vec<String> = names
        .into_iter()
        .filter(|name| !name.trim().is_empty())
        .collect();
    names.sort_by_key(|name| (name.to_lowercase(), name.clone()));
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_are_listed_sorted_and_unique() {
        // Loads the bundled fonts into the renderer's font database.
        let _ = crate::view::measure_cell(14.0);
        let fonts = installed_monospace();
        assert!(fonts.iter().any(|name| name == DEJAVU_FAMILY), "{fonts:?}");
        assert!(
            fonts.iter().any(|name| name == TERMINAL_FAMILY),
            "{fonts:?}"
        );
        assert!(
            !fonts.iter().any(|name| name.starts_with("Inter")),
            "the UI font is not monospaced: {fonts:?}"
        );
        let mut expected = fonts.clone();
        expected.sort_by_key(|name| (name.to_lowercase(), name.clone()));
        expected.dedup();
        assert_eq!(fonts, expected);
    }

    #[test]
    fn ui_font_weights_resolve_to_distinct_static_faces() {
        let _ = crate::view::measure_cell(14.0);
        let mut system = font_system().write().expect("font system not poisoned");
        let db = system.raw().db();
        let weight_of = |font: Font| {
            let query = iced::advanced::graphics::text::cosmic_text::fontdb::Query {
                families: &[
                    iced::advanced::graphics::text::cosmic_text::fontdb::Family::Name("Inter"),
                ],
                weight: iced::advanced::graphics::text::cosmic_text::fontdb::Weight(
                    match font.weight {
                        Weight::Medium => 500,
                        Weight::Semibold => 600,
                        _ => 400,
                    },
                ),
                ..Default::default()
            };
            let id = db.query(&query).expect("Inter face");
            db.face(id).expect("face").weight.0
        };
        assert_eq!(weight_of(UI_FONT), 400);
        assert_eq!(weight_of(UI_MEDIUM), 500);
        assert_eq!(weight_of(UI_SEMIBOLD), 600);
    }

    #[test]
    fn normalize_sorts_and_dedupes() {
        let names = ["b", "A", "b", "", "a"].map(String::from);
        assert_eq!(normalize(names), ["A", "a", "b"]);
    }
}
