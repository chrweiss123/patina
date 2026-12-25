// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the evidence log: starting, stopping, settings, policy). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Evidence log", "Nachweis-Protokoll"),
    ("Evidence logs", "Nachweis-Protokolle"),
    ("Start or stop the evidence log", "Nachweis-Protokoll starten oder beenden"),
    ("Start evidence log", "Nachweis-Protokoll starten"),
    ("Stop evidence log", "Nachweis-Protokoll beenden"),
    (
        "Evidence log: {path}. It holds commands and output with UTC times (never keystrokes) and may contain secrets shown on screen.",
        "Nachweis-Protokoll: {path}. Es enthält Befehle und Ausgaben mit UTC-Zeitstempeln (nie Tastenanschläge) und kann sichtbare Geheimnisse enthalten.",
    ),
    ("Evidence log saved: {path}", "Nachweis-Protokoll gespeichert: {path}"),
    (
        "Evidence log stopped: {reason}. Saved so far: {path}",
        "Nachweis-Protokoll beendet: {reason}. Bis hierhin gespeichert: {path}",
    ),
    (
        "Could not start the evidence log: {reason}.",
        "Das Nachweis-Protokoll konnte nicht gestartet werden: {reason}.",
    ),
    (
        "Evidence log started automatically for {host}.",
        "Nachweis-Protokoll für {host} automatisch gestartet.",
    ),
    (
        "Evidence logs are turned off by the system policy.",
        "Nachweis-Protokolle sind durch die Systemrichtlinie abgeschaltet.",
    ),
    ("Folder for evidence logs", "Ordner für Nachweis-Protokolle"),
    (
        "Where evidence logs are saved (readable only by you). Empty: the default shown in grey. The logs can contain sensitive data.",
        "Speicherort der Nachweis-Protokolle (nur für dich lesbar). Leer: der graue Standardordner. Die Protokolle können sensible Daten enthalten.",
    ),
    ("Delete evidence logs after", "Nachweis-Protokolle löschen nach"),
    (
        "Logs in the folder that were last written longer ago are deleted, at start and once a day. Only files Patina named, never running logs. Off: kept forever.",
        "Protokolle im Ordner, die länger nicht mehr geschrieben wurden, werden gelöscht – beim Start und einmal am Tag. Nur Dateien mit Patinas Namen, nie laufende Protokolle. Aus: sie bleiben für immer.",
    ),
    ("Start automatically for hosts", "Automatisch starten für Hosts"),
    ("e.g. *-live-*", "z. B. *-live-*"),
    (
        "Host patterns separated by commas, as for live hosts. Empty: never starts by itself.",
        "Host-Muster, durch Kommas getrennt, wie bei Live-Hosts. Leer: startet nie von selbst.",
    ),
    (
        "The patterns are too long (at most 200 characters).",
        "Die Muster sind zu lang (höchstens 200 Zeichen).",
    ),
    ("Redact by default", "Standardmäßig schwärzen"),
    (
        "Ticked in the export and used by “Copy block as evidence”.",
        "Im Export vorausgewählt und von „Block als Nachweis kopieren“ verwendet.",
    ),
    ("IP addresses", "IP-Adressen"),
    ("User names", "Benutzernamen"),
    ("Tokens and passwords", "Tokens und Passwörter"),
    ("E-mail addresses", "E-Mail-Adressen"),
    ("Own patterns", "Eigene Muster"),
    (
        "One regular expression per line (no look-around, no backreferences).",
        "Ein regulärer Ausdruck pro Zeile (keine Lookarounds, keine Rückverweise).",
    ),
    ("Line {line}: {error}", "Zeile {line}: {error}"),
    ("Only the first 16 patterns are used.", "Nur die ersten 16 Muster werden verwendet."),
    ("The pattern contains invisible characters.", "Das Muster enthält unsichtbare Zeichen."),
];
