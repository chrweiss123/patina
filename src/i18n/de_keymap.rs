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
    ("Open context menu", "Kontextmenü öffnen"),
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
        "Also used by {others}; your shortcut wins.",
        "Auch belegt durch {others}; Ihr Kürzel hat Vorrang.",
    ),
    (
        "Same shortcut as {others}.",
        "Gleiches Kürzel wie {others}.",
    ),
    (
        "This key cannot be written as a shortcut.",
        "Diese Taste lässt sich nicht als Kürzel schreiben.",
    ),
    ("There are too many shortcuts.", "Es gibt zu viele Kürzel."),
    ("shortcut is too long", "Kürzel ist zu lang"),
    (
        "Shortcut \"{shortcut}\" of \"{id}\" is also used by \"{other}\"; \"{id}\" wins.",
        "Kürzel \"{shortcut}\" von \"{id}\" ist auch von \"{other}\" belegt; \"{id}\" hat Vorrang.",
    ),
    (
        "Exclude or include this pane in the broadcast",
        "Diesen Pane vom Broadcast ausnehmen oder wieder einbeziehen",
    ),
    ("Leave workspace", "Arbeitsbereich verlassen"),
    ("Pin or unpin tab", "Tab anheften oder lösen"),
    (
        "Protect or unprotect tab",
        "Tab schützen oder Schutz aufheben",
    ),
    // Notices about the [keys] section of the config file.
    (
        "Unknown shortcut action \"{id}\" ignored.",
        "Unbekannte Kürzel-Aktion \"{id}\" ignoriert.",
    ),
    (
        "Invalid shortcut for \"{id}\" ({error}); using the default.",
        "Ungültiges Kürzel für \"{id}\" ({error}); der Standard gilt.",
    ),
    (
        "Shortcut \"{shortcut}\" for \"{id}\" is reserved; using the default.",
        "Kürzel \"{shortcut}\" für \"{id}\" ist reserviert; der Standard gilt.",
    ),
    (
        "Shortcut \"{shortcut}\" is used twice; \"{id}\" uses its default again.",
        "Kürzel \"{shortcut}\" ist doppelt belegt; \"{id}\" nutzt wieder den Standard.",
    ),
    ("empty shortcut", "leeres Kürzel"),
    ("shortcut has no key", "Kürzel ohne Taste"),
    ("unknown key \"{key}\"", "unbekannte Taste \"{key}\""),
    (
        "modifier \"{modifier}\" given twice",
        "Zusatztaste \"{modifier}\" doppelt angegeben",
    ),
];
