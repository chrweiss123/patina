// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (recording the output of a pane). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Record output", "Ausgabe aufzeichnen"),
    ("Stop recording", "Aufzeichnung beenden"),
    ("The folder is too long (at most 200 characters).", "Der Ordner ist zu lang (höchstens 200 Zeichen)."),
    (
        "Use an absolute path (or one starting with ~/); otherwise the default folder is used.",
        "Nimm einen absoluten Pfad (oder einen mit ~/ am Anfang); sonst gilt der Standardordner.",
    ),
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
    ("Off", "Aus"),
    ("days", "Tage"),
];
