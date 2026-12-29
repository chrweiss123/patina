// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (documentation links in the host picker, the file browser following
//! the focused pane's folder and its setting).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Host picker
    ("Docs ({count})", "Doku ({count})"),
    ("Documentation for {host}:", "Dokumentation für {host}:"),
    // File browser, setting
    (
        "File browser follows the pane's folder",
        "Dateibrowser folgt dem Ordner des Panes",
    ),
    (
        "While the file browser is open, it shows the folder of the focused pane when that changes: the folder its shell reports (OSC 7) or, for a local shell, the one the system knows. A host's folder is only shown while the file browser is connected to that pane's host; it never connects by itself.",
        "Solange der Dateibrowser offen ist, zeigt er den Ordner des aktiven Panes, sobald sich dieser ändert: den Ordner, den seine Shell meldet (OSC 7), bei einer lokalen Shell sonst den, den das System kennt. Den Ordner eines Hosts zeigt er nur, solange er mit dem Host dieses Panes verbunden ist; er verbindet sich nie von selbst.",
    ),
];
