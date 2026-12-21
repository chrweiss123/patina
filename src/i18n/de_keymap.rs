// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (keymap). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because the menus and tabs translate them already:
//! "Copy", "Paste", "Select all", "Split below", "Split beside", "Close pane",
//! "New tab", "Rename pane", "Settings", "Search".

pub const ENTRIES: &[(&str, &str)] = &[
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
    ("This key is reserved and cannot be used.", "Diese Taste ist reserviert und kann nicht verwendet werden."),
    ("Shortcuts need Ctrl or Alt.", "Kürzel brauchen Strg oder Alt."),
    (
        "This combination is a terminal control code and cannot be used.",
        "Diese Kombination ist ein Terminal-Steuerzeichen und kann nicht verwendet werden.",
    ),
    ("Already used by \"{action}\".", "Bereits belegt durch \"{action}\"."),
];
