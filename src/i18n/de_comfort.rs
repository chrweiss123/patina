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
    (
        "Scrollback saved to {path} — it may contain sensitive data.",
        "Verlauf gespeichert unter {path} – er kann vertrauliche Daten enthalten.",
    ),
    (
        "Only the newest 64 MB of the scrollback were saved.",
        "Nur die neuesten 64 MB des Verlaufs wurden gespeichert.",
    ),
    (
        "Could not save the scrollback: {reason}",
        "Der Verlauf konnte nicht gespeichert werden: {reason}",
    ),
    (
        "Could not open the scrollback: {reason}",
        "Der Verlauf konnte nicht geöffnet werden: {reason}",
    ),
    (
        "A full-screen program is open; leave it to save or open the scrollback.",
        "Ein Vollbildprogramm ist offen; beende es, um den Verlauf zu speichern oder zu öffnen.",
    ),
    (
        "No private folder for the temporary file could be found.",
        "Es wurde kein privater Ordner für die temporäre Datei gefunden.",
    ),
    (
        "Neither $EDITOR nor less could be found.",
        "Weder $EDITOR noch less wurde gefunden.",
    ),
    (
        "The scrollback viewer could not be started.",
        "Die Verlaufsanzeige konnte nicht gestartet werden.",
    ),
    ("Scrollback: {name}", "Verlauf: {name}"),
    // Bookmarks
    ("Bookmark", "Lesezeichen"),
    ("Bookmark: {name}", "Lesezeichen: {name}"),
    ("Show bookmarks", "Lesezeichen anzeigen"),
    ("Remove all bookmarks", "Alle Lesezeichen entfernen"),
    ("Bookmark set.", "Lesezeichen gesetzt."),
    ("Bookmark removed.", "Lesezeichen entfernt."),
    (
        "A pane keeps at most 100 bookmarks.",
        "Ein Pane behält höchstens 100 Lesezeichen.",
    ),
    (
        "Bookmarks need a scrollback (Settings → Terminal).",
        "Lesezeichen brauchen einen Verlauf (Einstellungen → Terminal).",
    ),
    (
        "The bookmark has left the scrollback.",
        "Das Lesezeichen ist nicht mehr im Verlauf.",
    ),
    ("1 line up", "1 Zeile weiter oben"),
    ("{count} lines up", "{count} Zeilen weiter oben"),
    ("(empty line)", "(leere Zeile)"),
    ("Reset terminal", "Terminal zurücksetzen"),
    (
        "This pane cannot be split any further: the layout is nested {depth} levels deep.",
        "Dieses Pane lässt sich nicht weiter teilen: Das Layout ist {depth} Ebenen tief verschachtelt.",
    ),
    (
        "inventory.json was changed by another Patina process. Its version is loaded; your change was not saved. Please make it again.",
        "inventory.json wurde von einem anderen Patina-Prozess geändert. Dessen Fassung ist geladen; deine Änderung wurde nicht gespeichert. Bitte mach sie noch einmal.",
    ),
];
