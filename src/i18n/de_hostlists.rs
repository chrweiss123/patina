// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host lists: the user of a list, find and replace in the "Open hosts"
//! dialog, copying host names). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("{unique} of {total} unique", "{unique} von {total} eindeutig"),
    ("No user", "Keiner"),
    ("Own user", "Eigener"),
    ("Own login name", "Eigener Anmeldename"),
    ("Other user", "Anderer"),
    (
        "Hosts without their own user@host use the ssh default.",
        "Hosts ohne eigenes user@host nehmen den ssh-Standard.",
    ),
    (
        "Hosts without their own user@host use your login name ({user}).",
        "Hosts ohne eigenes user@host nehmen deinen Anmeldenamen ({user}).",
    ),
    (
        "Your login name is unknown here; hosts without their own user@host use the ssh default.",
        "Dein Anmeldename ist hier nicht bekannt; Hosts ohne eigenes user@host nehmen den ssh-Standard.",
    ),
    (
        "Hosts without their own user@host use this user.",
        "Hosts ohne eigenes user@host nehmen diesen Benutzer.",
    ),
    ("Find and replace", "Suchen und ersetzen"),
    ("Find", "Suchen"),
    ("Find (empty: append)", "Suchen (leer: anhängen)"),
    ("Replace with", "Ersetzen durch"),
    ("Only at the end", "Nur am Ende"),
    ("Undo", "Rückgängig"),
    ("No host changes", "Kein Host ändert sich"),
    ("1 host changes", "1 Host ändert sich"),
    ("{count} hosts change", "{count} Hosts ändern sich"),
    ("{count} would not be valid", "{count} wären ungültig"),
    ("{host} (not valid)", "{host} (ungültig)"),
    (
        "Replace writes the list one entry per line; comments are removed.",
        "Ersetzen schreibt die Liste neu, ein Eintrag pro Zeile; Kommentare entfallen.",
    ),
    (
        "One per line, or separated by spaces or commas; user@host gives a host its own user",
        "Einer pro Zeile oder getrennt durch Leerzeichen oder Kommas; user@host gibt einem Host einen eigenen Benutzer",
    ),
    // Copy host names (tab menu, broadcast menu, palette)
    ("Copy host names", "Hostnamen kopieren"),
    ("Host names copied: {n}", "{n} Hostnamen kopiert"),
    ("Host name copied", "Hostname kopiert"),
    ("No host names to copy", "Keine Hostnamen zum Kopieren"),
];
