// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations of the entries table and of "Unlock with the vault". Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Entries & sources", "Einträge & Quellen"),
    (
        "Every password of the vault and of the connected password managers in one list.",
        "Alle Passwörter aus dem Tresor und den verbundenen Passwortmanagern in einer Liste.",
    ),
    ("Stored in", "Quelle"),
    ("URL / used by", "URL / genutzt bei"),
    ("Level", "Stufe"),
    ("New source", "Neue Quelle"),
    ("New entry", "Neuer Eintrag"),
    ("Columns", "Spalten"),
    ("Columns shown:", "Angezeigte Spalten:"),
    ("Name, user, URL, group …", "Name, Benutzer, URL, Gruppe …"),
    ("Settings of this source", "Einstellungen dieser Quelle"),
    ("locked", "gesperrt"),
    ("not available", "nicht verfügbar"),
    ("not logged in", "nicht angemeldet"),
    ("removed when applied", "wird beim Übernehmen entfernt"),
    ("working …", "läuft …"),
    ("Unlock with the vault", "Mit dem Tresor entsperren"),
    (
        "The file's key (never its password) is kept encrypted in the vault. While the vault is unlocked, the file is open; when the vault locks, it closes and its key is wiped from memory.",
        "Der Schlüssel der Datei (nie ihr Passwort) liegt verschlüsselt im Tresor. Ist der Tresor entsperrt, ist die Datei offen; sperrt der Tresor, wird sie geschlossen und ihr Schlüssel im Speicher gelöscht.",
    ),
    (
        "Unlock the file once; then its key can be kept in the vault, and the file opens and closes with the vault.",
        "Entsperre die Datei einmal; dann kann ihr Schlüssel im Tresor liegen, und die Datei öffnet und schließt sich mit dem Tresor.",
    ),
    ("Read only", "Nur lesen"),
    (
        "Patina reads KeePass files, it never writes them.",
        "Patina liest KeePass-Dateien, es schreibt sie nie.",
    ),
    (
        "Read only: Patina never changes the file.",
        "Nur lesen: Patina verändert die Datei nie.",
    ),
    ("Unlock {name}", "{name} entsperren"),
    ("Copy the user", "Benutzer kopieren"),
    ("Copy the password", "Passwort kopieren"),
    ("Copy the one-time code", "Einmal-Code kopieren"),
    (
        "No entries yet. “New entry” adds a secret to the vault; “New source” adds a KeePass file.",
        "Noch keine Einträge. „Neuer Eintrag“ legt ein Geheimnis im Tresor an; „Neue Quelle“ fügt eine KeePass-Datei hinzu.",
    ),
    ("No entry matches.", "Kein Eintrag passt."),
    (
        "{names} locked (not in the list)",
        "{names} gesperrt (nicht in der Liste)",
    ),
    (
        "Copied values leave the clipboard after {seconds} s",
        "Kopiertes wird nach {seconds} s aus der Zwischenablage gelöscht",
    ),
    (
        "Copied values stay on the clipboard (no time set)",
        "Kopiertes bleibt in der Zwischenablage (keine Zeit eingestellt)",
    ),
    (
        "Choose an entry to see its details.",
        "Wähle einen Eintrag, um seine Details zu sehen.",
    ),
    ("One-time code (OTP)", "Einmal-Code (OTP)"),
    ("The code runs out in {seconds} s", "Der Code läuft in {seconds} s ab"),
    ("Level: {level} · changed {when}", "Stufe: {level} · geändert {when}"),
    ("Scripts: {name}", "Skripte: {name}"),
    ("No unique name for scripts", "Kein eindeutiger Name für Skripte"),
    ("today", "heute"),
    ("yesterday", "gestern"),
    ("{n} d ago", "vor {n} T."),
    ("{n} w ago", "vor {n} W."),
    ("{n} mo ago", "vor {n} M."),
    ("{n} y ago", "vor {n} J."),
    ("Copied.", "Kopiert."),
    ("The entry has no one-time code.", "Der Eintrag hat keinen Einmal-Code."),
    (
        "Unlock the file first; then it can unlock with the vault.",
        "Entsperre die Datei zuerst; dann kann sie sich mit dem Tresor entsperren.",
    ),
    (
        "This file now opens and closes with the vault.",
        "Diese Datei öffnet und schließt sich jetzt mit dem Tresor.",
    ),
    (
        "The vault no longer keeps the key of this file.",
        "Der Tresor bewahrt den Schlüssel dieser Datei nicht mehr auf.",
    ),
];
