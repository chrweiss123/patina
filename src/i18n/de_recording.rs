// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (recording the output of a pane). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Record output", "Ausgabe aufzeichnen"),
    ("Stop recording", "Aufzeichnung beenden"),
    ("Recording", "Aufzeichnung"),
    ("Recording folder", "Ordner für Aufzeichnungen"),
    ("Folder for recordings", "Ordner für Aufzeichnungen"),
    (
        "Where Record output saves its text files (plain text, readable only by you). Empty: the default shown in grey. The recordings can contain sensitive data.",
        "Hier speichert „Ausgabe aufzeichnen“ seine Textdateien (reiner Text, nur für dich lesbar). Leer: der graue Standardordner. Die Aufzeichnungen können sensible Daten enthalten.",
    ),
    ("The folder is too long (at most 200 characters).", "Der Ordner ist zu lang (höchstens 200 Zeichen)."),
    (
        "Use an absolute path (or one starting with ~/); otherwise the default folder is used.",
        "Nimm einen absoluten Pfad (oder einen mit ~/ am Anfang); sonst gilt der Standardordner.",
    ),
    (
        "Recording to {path} — the log may contain sensitive data (e.g. typed commands, secrets shown on screen).",
        "Aufzeichnung nach {path} — das Protokoll kann sensible Daten enthalten (z. B. getippte Befehle, auf dem Bildschirm sichtbare Geheimnisse).",
    ),
    ("Recording saved: {path}", "Aufzeichnung gespeichert: {path}"),
    ("Recording stopped: {reason}. Saved so far: {path}", "Aufzeichnung beendet: {reason}. Bis hierhin gespeichert: {path}"),
    ("Could not start the recording: {reason}.", "Die Aufzeichnung konnte nicht gestartet werden: {reason}."),
    (
        "The recording folder {folder} is not an absolute path; the default folder is used.",
        "Der Aufzeichnungsordner {folder} ist kein absoluter Pfad; es gilt der Standardordner.",
    ),
    (
        "No folder for recordings could be found (no home folder).",
        "Es wurde kein Ordner für Aufzeichnungen gefunden (kein Home-Ordner).",
    ),
    ("the disk is full", "der Datenträger ist voll"),
    ("permission denied", "Zugriff verweigert"),
    ("the quota is used up", "die Quota ist aufgebraucht"),
    ("the output came faster than it could be written", "die Ausgabe kam schneller, als sie geschrieben werden konnte"),
    ("the recording folder is a symbolic link", "der Aufzeichnungsordner ist ein symbolischer Link"),
    ("the recording folder is not a folder", "der Aufzeichnungsordner ist kein Ordner"),
    ("the recording folder belongs to another user", "der Aufzeichnungsordner gehört einem anderen Benutzer"),
    ("other users can write to the recording folder", "andere Benutzer können in den Aufzeichnungsordner schreiben"),
    (
        "Other users had access to the recording folder {folder}; it is private now (mode 700).",
        "Andere Benutzer hatten Zugriff auf den Aufzeichnungsordner {folder}; er ist jetzt privat (Modus 700).",
    ),
    ("Delete recordings after", "Aufzeichnungen löschen nach"),
    (
        "Recordings in the folder that were last written longer ago are deleted, at start and once a day. Only files Patina named, never running recordings. Off: kept forever.",
        "Aufzeichnungen im Ordner, die länger nicht mehr geschrieben wurden, werden gelöscht – beim Start und einmal am Tag. Nur Dateien mit Patinas Namen, nie laufende Aufzeichnungen. Aus: sie bleiben für immer.",
    ),
    ("Off", "Aus"),
    ("days", "Tage"),
];
