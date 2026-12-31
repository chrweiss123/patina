// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations: accent color, theme editor, motion and accessibility texts.
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Accent color", "Akzentfarbe"),
    ("Patina default", "Patina-Standard"),
    ("Green", "Grün"),
    ("Violet", "Violett"),
    ("Orange", "Orange"),
    ("Rose", "Rosé"),
    ("Reset to default", "Auf Standard zurücksetzen"),
    (
        "Contrast on cards: {fill}:1 for buttons, {text}:1 for text.",
        "Kontrast auf Karten: {fill}:1 für Knöpfe, {text}:1 für Text.",
    ),
    (
        "Adjusted to {color} so it stays readable.",
        "Auf {color} angepasst, damit es lesbar bleibt.",
    ),
    ("Readable as chosen.", "Lesbar wie gewählt."),
    (
        "Enter a color as #rrggbb, for example #3b82f6.",
        "Gib eine Farbe als #rrggbb ein, zum Beispiel #3b82f6.",
    ),
    (
        "The accent of the color scheme. Pick one to replace it.",
        "Die Akzentfarbe des Farbschemas. Wähle eine, um sie zu ersetzen.",
    ),
];
