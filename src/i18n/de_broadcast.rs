// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host groups and broadcast). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Toggle broadcast input line",
        "Broadcast-Eingabezeile ein/aus",
    ),
    ("Broadcast", "Broadcast"),
    ("Broadcast off", "Broadcast aus"),
    ("Broadcast · {n} of {total}", "Broadcast · {n} von {total}"),
    ("Exclude from broadcast", "Vom Broadcast ausnehmen"),
    ("Include in broadcast", "In Broadcast aufnehmen"),
    (
        "Paste 1 line into {panes} panes?",
        "1 Zeile in {panes} Panes einfügen?",
    ),
    (
        "Paste {lines} lines into {panes} panes?",
        "{lines} Zeilen in {panes} Panes einfügen?",
    ),
    ("Send", "Senden"),
    ("Cancel", "Abbrechen"),
    (
        "Could not start the pane.",
        "Das Pane konnte nicht gestartet werden.",
    ),
    (
        "Could not start 1 of {total} panes.",
        "1 von {total} Panes konnte nicht gestartet werden.",
    ),
    (
        "Could not start {count} of {total} panes.",
        "{count} von {total} Panes konnten nicht gestartet werden.",
    ),
    (
        "No pane receives this input: the text stays in the line.",
        "Kein Pane empfängt diese Eingabe: Der Text bleibt in der Zeile.",
    ),
];
