// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (read-only secret providers: Secret Service, KeePass files, Bitwarden;
//! their names and errors). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Provider names
    ("System keyring (Secret Service)", "System-Schlüsselbund (Secret Service)"),
    ("Bitwarden (bw)", "Bitwarden (bw)"),
    // Errors
    ("The password manager is locked.", "Der Passwortmanager ist gesperrt."),
    (
        "Wrong password or key file (or the database file was changed).",
        "Falsches Passwort oder falsche Schlüsseldatei (oder die Datenbankdatei wurde verändert).",
    ),
    ("Not supported: {what}", "Nicht unterstützt: {what}"),
    ("The data is damaged: {what}", "Die Daten sind beschädigt: {what}"),
    ("Over a limit: {what}", "Über einer Grenze: {what}"),
    ("The entry was not found.", "Der Eintrag wurde nicht gefunden."),
    ("The entry has no password.", "Der Eintrag hat kein Passwort."),
    (
        "The password manager failed: {error}",
        "Der Passwortmanager meldet einen Fehler: {error}",
    ),
    // What is missing
    (
        "No system keyring (Secret Service) found.",
        "Kein System-Schlüsselbund (Secret Service) gefunden.",
    ),
    ("The database file cannot be read.", "Die Datenbankdatei kann nicht gelesen werden."),
    ("The key file cannot be read.", "Die Schlüsseldatei kann nicht gelesen werden."),
    (
        "The Bitwarden program bw is not installed. Patina never installs it; install the Bitwarden CLI yourself to use it.",
        "Das Bitwarden-Programm bw ist nicht installiert. Patina installiert es nie; installiere die Bitwarden-CLI selbst, um sie zu nutzen.",
    ),
    (
        "Log in to Bitwarden first: run bw login in a terminal.",
        "Melde dich zuerst bei Bitwarden an: Führe bw login in einem Terminal aus.",
    ),
    // What is not supported
    ("KDBX 3.1 and older", "KDBX 3.1 und älter"),
    ("KeePass 1.x databases (.kdb)", "KeePass-1.x-Datenbanken (.kdb)"),
    ("KDBX versions newer than 4.x", "KDBX-Versionen neuer als 4.x"),
    ("the Twofish cipher", "die Twofish-Verschlüsselung"),
    ("this cipher", "diese Verschlüsselung"),
    ("this compression", "diese Kompression"),
    (
        "this version of the KDF parameters",
        "diese Version der Schlüsselableitungs-Parameter",
    ),
    ("this key derivation function", "diese Schlüsselableitungsfunktion"),
    ("this Argon2 version", "diese Argon2-Version"),
    (
        "Argon2 with a secret key or associated data",
        "Argon2 mit geheimem Schlüssel oder zugehörigen Daten",
    ),
    ("the Salsa20 inner stream", "der innere Salsa20-Strom"),
    ("this inner stream", "dieser innere Strom"),
    // Where the data is damaged
    ("not a KeePass database", "keine KeePass-Datenbank"),
    ("header", "Kopfbereich"),
    ("key derivation parameters", "Schlüsselableitungs-Parameter"),
    ("block stream", "Blockstrom"),
    ("encrypted data", "verschlüsselte Daten"),
    ("compressed data", "komprimierte Daten"),
    ("inner header", "innerer Kopfbereich"),
    ("protected value", "geschützter Wert"),
    ("XML document", "XML-Dokument"),
    ("two entries have the same id", "zwei Einträge haben dieselbe ID"),
    ("key file", "Schlüsseldatei"),
    ("output of bw", "Ausgabe von bw"),
    // Which limit
    ("number of entries", "Anzahl der Einträge"),
    ("key derivation rounds", "Runden der Schlüsselableitung"),
    ("key derivation memory", "Speicher der Schlüsselableitung"),
    ("key derivation work", "Aufwand der Schlüsselableitung"),
    ("file size", "Dateigröße"),
    ("key file size", "Größe der Schlüsseldatei"),
    ("decompressed size", "entpackte Größe"),
    ("XML size", "XML-Größe"),
    ("number of attachments", "Anzahl der Anhänge"),
    ("XML nesting", "XML-Verschachtelung"),
    ("password length", "Passwortlänge"),
    ("this kind of one-time code", "diese Art von Einmal-Code"),
    ("one-time code", "Einmal-Code"),
];
