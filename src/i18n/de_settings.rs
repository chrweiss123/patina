// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (settings dialog). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Context menu, window button and dialog
    ("Settings", "Einstellungen"),
    // Categories
    ("General", "Allgemein"),
    ("Appearance", "Darstellung"),
    ("Terminal", "Terminal"),
    // Also the page title of the shortcut editor; if its catalog has the entry too, keep one.
    ("Keyboard shortcuts", "Tastenkürzel"),
    // General
    ("Language", "Sprache"),
    ("Automatic", "Automatisch"),
    ("Check for updates automatically", "Automatisch nach Updates suchen"),
    (
        "PATINA_NO_UPDATE is set: updates are not checked, whatever is chosen here.",
        "PATINA_NO_UPDATE ist gesetzt: Es wird nicht nach Updates gesucht, egal was hier eingestellt ist.",
    ),
    ("Restore session at startup", "Sitzung beim Start wiederherstellen"),
    ("Reopens tabs, splits, folders and pane names.", "Stellt Tabs, Teilungen, Ordner und Pane-Namen wieder her."),
    // Appearance
    ("Color scheme", "Farbschema"),
    ("Patina Dark", "Patina Dunkel"),
    ("Patina Light", "Patina Hell"),
    ("Follow system", "Wie System"),
    ("Font", "Schrift"),
    ("Default (DejaVu Sans Mono)", "Standard (DejaVu Sans Mono)"),
    ("Font size", "Schriftgröße"),
    ("The same value as zoom (Ctrl+Plus / Ctrl+Minus).", "Derselbe Wert wie der Zoom (Strg+Plus / Strg+Minus)."),
    ("Enter a number from {min} to {max}.", "Gib eine Zahl von {min} bis {max} ein."),
    // Terminal
    ("Cursor shape", "Cursorform"),
    ("Block", "Block"),
    ("Beam", "Strich"),
    ("Underline", "Unterstrich"),
    ("Cursor blink", "Cursor blinkt"),
    ("Scrollback lines", "Zeilen im Verlauf"),
    ("Enter a whole number from {min} to {max}.", "Gib eine ganze Zahl von {min} bis {max} ein."),
    ("Copy on select", "Beim Markieren kopieren"),
    (
        "Also copy to the clipboard when text is selected (the primary selection is always set).",
        "Beim Markieren auch in die Zwischenablage kopieren (die Primary-Selection wird immer gesetzt).",
    ),
];
