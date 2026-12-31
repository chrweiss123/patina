// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (Patina Secrets: the password managers of the Secrets page, the level
//! and the access log for scripts, entry names for scripts). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The "Sources" section (secret_sources/page.rs)
    (
        "Type the password (or choose the key file).",
        "Gib das Passwort ein (oder wähle die Schlüsseldatei).",
    ),
    (
        "Give the full path of the .kdbx file (starting with /).",
        "Gib den vollständigen Pfad der .kdbx-Datei an (beginnend mit /).",
    ),
    (
        "Give the full path of the key file (starting with /).",
        "Gib den vollständigen Pfad der Schlüsseldatei an (beginnend mit /).",
    ),
    ("Looking…", "Wird angesehen …"),
    ("Not available", "Nicht verfügbar"),
    ("Not logged in", "Nicht angemeldet"),
    ("scripts: {name}", "Skripte: {name}"),
    ("no unique name for scripts", "kein eindeutiger Name für Skripte"),
    (
        "Remove “{name}” from the list? The file itself stays.",
        "„{name}“ aus der Liste entfernen? Die Datei selbst bleibt.",
    ),
    (
        "Log in once with “bw login” in a terminal; then Patina can unlock it.",
        "Melde dich einmal mit „bw login“ in einem Terminal an; dann kann Patina entsperren.",
    ),
    ("Master password", "Master-Passwort"),
    ("Key file (optional)", "Schlüsseldatei (optional)"),
    (
        "Password managers Patina reads, never writes: names, users and URLs are listed, never values. Scripts ask for an entry by the name shown; the password filler offers entries of KeePass files and Bitwarden at matching prompts. They lock together with the vault.",
        "Passwortmanager, die Patina liest, aber nie beschreibt: Namen, Benutzer und URLs werden gelistet, nie Werte. Skripte fragen einen Eintrag mit dem angezeigten Namen an; das Passwort-Ausfüllen bietet Einträge aus KeePass-Dateien und Bitwarden an passenden Abfragen an. Sie sperren zusammen mit dem Tresor.",
    ),
    ("Search entries", "Einträge durchsuchen"),
    ("Add KeePass file", "KeePass-Datei hinzufügen"),
    ("KeePass file (.kdbx)", "KeePass-Datei (.kdbx)"),
    (
        "Patina remembers the paths, never the password.",
        "Patina merkt sich die Pfade, nie das Passwort.",
    ),
    ("Add and unlock", "Hinzufügen und entsperren"),
    (
        "No password manager found. “Add KeePass file” adds a .kdbx file.",
        "Kein Passwortmanager gefunden. „KeePass-Datei hinzufügen“ fügt eine .kdbx-Datei hinzu.",
    ),
    // The "Scripts" section
    ("Level for every script", "Stufe für jedes Skript"),
    (
        "Applies to every “patina secret get” and “patina run”; a secret's own level counts where it is stricter. Entries of password managers always ask at least.",
        "Gilt für jedes „patina secret get“ und „patina run“; die eigene Stufe eines Geheimnisses zählt, wo sie strenger ist. Einträge aus Passwortmanagern fragen immer mindestens nach.",
    ),
    ("Recent accesses", "Letzte Zugriffe"),
    ("Clear log", "Protokoll leeren"),
    ("Clear the access log?", "Das Zugriffsprotokoll leeren?"),
    ("No script has asked yet.", "Noch hat kein Skript angefragt."),
    ("Allowed, not delivered", "Erlaubt, nicht zugestellt"),
    ("Denied", "Abgelehnt"),
    ("Blocked", "Gesperrt"),
    (
        "Denied: no security key",
        "Abgelehnt: kein Sicherheitsschlüssel",
    ),
    ("Denied: no touch", "Abgelehnt: keine Berührung"),
    ("No answer in time", "Keine Antwort rechtzeitig"),
    ("Busy", "Beschäftigt"),
    ("Not understood", "Nicht verstanden"),
    ("Cancelled", "Abgebrochen"),
    // The application side (secret_sources/app.rs)
    ("{path} · key file {key}", "{path} · Schlüsseldatei {key}"),
    (
        "The file is removed from the list.",
        "Die Datei ist aus der Liste entfernt.",
    ),
    (
        "These paths cannot be used (full paths without tabs or line breaks).",
        "Diese Pfade gehen nicht (vollständige Pfade ohne Tabulatoren oder Zeilenumbrüche).",
    ),
    (
        "This file is in the list already.",
        "Diese Datei ist schon in der Liste.",
    ),
    (
        "A file with the same name is in the list already; scripts could not tell them apart. Rename one of them.",
        "Eine Datei mit demselben Namen ist schon in der Liste; Skripte könnten sie nicht unterscheiden. Benenne eine davon um.",
    ),
    ("At most 16 KeePass files.", "Höchstens 16 KeePass-Dateien."),
    // Names for scripts (secret_sources/name.rs)
    (
        "Unknown source: entries of password managers start with keyring:, kdbx: or bw:.",
        "Unbekannte Quelle: Einträge aus Passwortmanagern beginnen mit keyring:, kdbx: oder bw:.",
    ),
    (
        "The entry name after the source is empty.",
        "Der Eintragsname nach der Quelle ist leer.",
    ),
    (
        "The name is longer than 255 bytes.",
        "Der Name ist länger als 255 Bytes.",
    ),
    (
        "The entry name contains control characters or extra blanks.",
        "Der Eintragsname enthält Steuerzeichen oder überzählige Leerzeichen.",
    ),
    (
        "Unlock the vault to loosen the level for scripts.",
        "Entsperre den Tresor, um die Stufe für Skripte zu lockern.",
    ),
    (
        "The config file cannot loosen the vault or the AI assistant; use the settings.",
        "Die Konfigurationsdatei kann den Tresor und den KI-Assistenten nicht lockern; nutze die Einstellungen.",
    ),
];
