// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the "Open hosts" dialog). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Open host list…", "Hostliste öffnen …"),
    ("Open hosts", "Hosts öffnen"),
    (
        "Paste or type host names: one per line or separated by spaces, tabs, commas or semicolons. user@host keeps its own user.",
        "Füge Hostnamen ein oder tippe sie: einen pro Zeile oder getrennt durch Leerzeichen, Tabs, Kommas oder Semikolons. user@host behält seinen eigenen Benutzer.",
    ),
    ("No hosts yet", "Noch keine Hosts"),
    ("1 host", "1 Host"),
    ("{count} hosts", "{count} Hosts"),
    ("Not valid ({count}): {list}", "Ungültig ({count}): {list}"),
    ("User", "Benutzer"),
    ("ssh default", "ssh-Standard"),
    ("Not a valid user name.", "Kein gültiger Benutzername."),
    ("Save as host list", "Als Hostliste speichern"),
    ("List name", "Listenname"),
    ("Enter a name for the list (up to 100 characters).", "Gib einen Namen für die Liste ein (bis zu 100 Zeichen)."),
    ("Replaces the existing list with this name.", "Ersetzt die vorhandene Liste mit diesem Namen."),
    ("Ctrl+Enter opens, Esc cancels.", "Strg+Eingabe öffnet, Esc bricht ab."),
    ("Open", "Öffnen"),
    ("Pasted", "Eingefügt"),
    ("Pasted list", "Eingefügte Liste"),
    ("Recognized", "Erkannt"),
    ("{count} invalid", "{count} ungültig"),
    ("Hosts ({count})", "Hosts ({count})"),
];
