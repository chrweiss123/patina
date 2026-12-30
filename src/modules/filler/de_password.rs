// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (password filler: the offer below a pane, its notices, the shortcut).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The shortcut
    ("Insert the saved password", "Gespeichertes Passwort einfügen"),
    // The offer below the pane
    ("Password", "Passwort"),
    (
        "Saved password for {who} available ({key} inserts it)",
        "Gespeichertes Passwort für {who} vorhanden ({key} fügt es ein)",
    ),
    (
        "Saved password for {who} available",
        "Gespeichertes Passwort für {who} vorhanden",
    ),
    (
        "Saved password available ({key} inserts it)",
        "Gespeichertes Passwort vorhanden ({key} fügt es ein)",
    ),
    ("Saved password available", "Gespeichertes Passwort vorhanden"),
    ("this prompt", "diese Abfrage"),
    ("Entry {number}", "Eintrag {number}"),
    ("Insert and send", "Einfügen und senden"),
    (
        "A saved password for {who} may be in the locked keyring",
        "Ein gespeichertes Passwort für {who} liegt vielleicht im gesperrten Schlüsselbund",
    ),
    ("Looking in the keyring…", "Suche im Schlüsselbund …"),
    ("Waiting for the keyring…", "Warte auf den Schlüsselbund …"),
    (
        "Password inserted. Press Enter to send it.",
        "Passwort eingefügt. Mit Enter absenden.",
    ),
    ("Password sent.", "Passwort gesendet."),
    // Notices
    (
        "No saved password for {who} in the keyring.",
        "Kein gespeichertes Passwort für {who} im Schlüsselbund.",
    ),
    (
        "The password was not inserted: the pane no longer waits at that prompt.",
        "Das Passwort wurde nicht eingefügt: Das Pane wartet nicht mehr an dieser Abfrage.",
    ),
    (
        "The password could not be written to the terminal.",
        "Das Passwort konnte nicht an das Terminal geschrieben werden.",
    ),
    ("The saved password is empty.", "Das gespeicherte Passwort ist leer."),
    ("The saved password is too long.", "Das gespeicherte Passwort ist zu lang."),
    (
        "The saved password contains control characters (such as a line break); Patina does not type it.",
        "Das gespeicherte Passwort enthält Steuerzeichen (etwa einen Zeilenumbruch); Patina tippt es nicht ein.",
    ),
];
