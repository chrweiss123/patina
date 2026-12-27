// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (table view of a command block's output). Key = English text exactly
//! as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Open as table", "Als Tabelle öffnen"),
    (
        "Only when the output is CSV or JSON",
        "Nur wenn die Ausgabe CSV oder JSON ist",
    ),
    (
        "Command block: open as table",
        "Befehlsblock: als Tabelle öffnen",
    ),
    ("Table view", "Tabellenansicht"),
    ("Table", "Tabelle"),
    ("Tree", "Baum"),
    ("Filter rows…", "Zeilen filtern …"),
    ("Copy as CSV", "Als CSV kopieren"),
    ("1 row", "1 Zeile"),
    ("{count} rows", "{count} Zeilen"),
    ("{shown} of {count} rows", "{shown} von {count} Zeilen"),
    (
        "No row matches the filter.",
        "Keine Zeile passt zum Filter.",
    ),
    (
        "The first {drawn} of {count} rows are shown; the filter and the copies cover all of them.",
        "Die ersten {drawn} von {count} Zeilen werden gezeigt; Filter und Kopien umfassen alle.",
    ),
    (
        "Only the first {rows} rows and {columns} columns were read.",
        "Nur die ersten {rows} Zeilen und {columns} Spalten wurden gelesen.",
    ),
    ("Copied 1 row as CSV.", "1 Zeile als CSV kopiert."),
    (
        "Copied {count} rows as CSV.",
        "{count} Zeilen als CSV kopiert.",
    ),
    ("Copied 1 row as Markdown.", "1 Zeile als Markdown kopiert."),
    (
        "Copied {count} rows as Markdown.",
        "{count} Zeilen als Markdown kopiert.",
    ),
];
