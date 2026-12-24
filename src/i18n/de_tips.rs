// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (hover help of the icon buttons). Key = English text exactly as
//! passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "New tab", "Search"
//! (de_keymap), "Close" (de_core), "Settings" (de_settings), "Broadcast menu"
//! (de_broadcast_menu), "Close tab", "Close window" and the tab colours (de_tabs).

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "New tab from a profile or layout",
        "Neuer Tab aus Profil oder Layout",
    ),
    ("Minimise", "Minimieren"),
    ("Maximise", "Maximieren"),
    ("Restore", "Wiederherstellen"),
    ("Match case", "Groß-/Kleinschreibung beachten"),
    ("Previous match", "Vorheriger Treffer"),
    ("Next match", "Nächster Treffer"),
    ("Close search", "Suche schließen"),
    ("Decrease", "Verringern"),
    ("Increase", "Erhöhen"),
    ("No colour", "Keine Farbe"),
];
