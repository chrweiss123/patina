// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (keymap). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already:
//! "Copy", "Paste", "Select all", "Split below", "Split beside", "Close pane"
//! (de_core), "Rename pane" (de_panes), "Settings" (de_settings).

pub const ENTRIES: &[(&str, &str)] = &[
    ("New tab", "Neuer Tab"),
    ("Search", "Suchen"),
    ("Next tab", "Nächster Tab"),
    ("Previous tab", "Vorheriger Tab"),
    ("Move tab left", "Tab nach links verschieben"),
    ("Move tab right", "Tab nach rechts verschieben"),
    ("Focus pane left", "Pane links fokussieren"),
    ("Focus pane right", "Pane rechts fokussieren"),
    ("Focus pane above", "Pane darüber fokussieren"),
    ("Focus pane below", "Pane darunter fokussieren"),
    ("Zoom in", "Vergrößern"),
    ("Zoom out", "Verkleinern"),
    ("Reset zoom", "Zoom zurücksetzen"),
    ("Delete word left", "Wort links löschen"),
    ("Delete word right", "Wort rechts löschen"),
    ("Word left", "Ein Wort nach links"),
    ("Word right", "Ein Wort nach rechts"),
    (
        "This key is reserved and cannot be used.",
        "Diese Taste ist reserviert und kann nicht verwendet werden.",
    ),
    (
        "Shortcuts need Ctrl or Alt.",
        "Kürzel brauchen Strg oder Alt.",
    ),
    (
        "This combination is a terminal control code and cannot be used.",
        "Diese Kombination ist ein Terminal-Steuerzeichen und kann nicht verwendet werden.",
    ),
    (
        "Already used by \"{action}\".",
        "Bereits belegt durch \"{action}\".",
    ),
];
