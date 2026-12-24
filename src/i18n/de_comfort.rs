// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (comfort: shortcut overview, reopening closed tabs and panes, saving
//! and opening the scrollback, bookmarks). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "No shortcut" (de_keysui),
//! "Tab" (de_palette), "1 pane" and "{count} panes" (de_layouts), "Open context menu",
//! "Close pane" (de_keymap, de_core), "Next match", "Previous match", "Match case" (de_tips),
//! "Connect" (de_picker), "Reconnect" (de_groups).

pub const ENTRIES: &[(&str, &str)] = &[
    // Actions
    ("Show keyboard shortcuts", "Tastenkürzel anzeigen"),
    (
        "Reopen closed tab or pane",
        "Geschlossenen Tab oder Pane wieder öffnen",
    ),
    ("Toggle bookmark", "Lesezeichen setzen oder entfernen"),
    ("Previous bookmark", "Vorheriges Lesezeichen"),
    ("Next bookmark", "Nächstes Lesezeichen"),
    // Shortcut overview
    ("Search shortcuts", "Tastenkürzel suchen"),
    ("Own shortcut", "Eigene Belegung"),
    ("Menu key", "Menütaste"),
    (
        "Close menus, cards and the search bar",
        "Menüs, Karten und die Suchleiste schließen",
    ),
    ("In the search bar", "In der Suchleiste"),
    (
        "In a host pane that is not connected",
        "In einem Host-Pane ohne Verbindung",
    ),
    (
        "In a host pane whose connection ended",
        "In einem Host-Pane, dessen Verbindung beendet ist",
    ),
    // Reopen closed tabs and panes
    ("Closed", "Geschlossen"),
    ("Pane", "Pane"),
    ("Reopen: {name}", "Wieder öffnen: {name}"),
    ("Nothing to reopen.", "Nichts zum Wiederöffnen."),
    (
        "The closed tab or pane could not be opened again.",
        "Der geschlossene Tab oder Pane konnte nicht wieder geöffnet werden.",
    ),
    // Scrollback
    ("Save scrollback to a file", "Verlauf in Datei speichern"),
    (
        "Open scrollback in a new pane",
        "Verlauf in neuem Pane öffnen",
    ),
    // Bookmarks
    ("Bookmark", "Lesezeichen"),
    ("Bookmark: {name}", "Lesezeichen: {name}"),
    ("Show bookmarks", "Lesezeichen anzeigen"),
    ("Remove all bookmarks", "Alle Lesezeichen entfernen"),
];
