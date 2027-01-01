// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the Updates card, the update notice bar and "Report a problem" on the
//! General page). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Updates card
    ("Updates", "Updates"),
    ("Patina {version}", "Patina {version}"),
    ("Patina {version} is available", "Patina {version} ist verfügbar"),
    ("installed {version}", "installiert {version}"),
    ("Patina {version} is installed", "Patina {version} ist installiert"),
    (
        "Signature checked ✓ · Restart Patina to use it.",
        "Signatur geprüft ✓ · Starte Patina neu, um die neue Version zu nutzen.",
    ),
    (
        "The package is checked against Patina's signature key before it is installed; running shells stay open.",
        "Das Paket wird vor der Installation mit Patinas Signaturschlüssel geprüft; laufende Shells bleiben offen.",
    ),
    ("Open releases page", "Release-Seite öffnen"),
    ("Downloading …", "Lade herunter …"),
    ("Checking the signature …", "Prüfe die Signatur …"),
    (
        "Installing … (your password may be asked)",
        "Installiere … (eventuell wird dein Passwort abgefragt)",
    ),
    ("Try again", "Erneut versuchen"),
    ("Copied", "Kopiert"),
    ("Show update log", "Update-Protokoll anzeigen"),
    ("Hide update log", "Update-Protokoll ausblenden"),
    ("last checked: {when}", "zuletzt gesucht: {when}"),
    ("today {time}", "heute {time}"),
    (
        "No update entries in the log yet.",
        "Noch keine Update-Einträge im Log.",
    ),
    (
        "Installed from a package repository? Then Patina shows the matching command here, e.g. sudo pacman -Syu patina.",
        "Aus den Paketquellen installiert? Dann zeigt Patina hier den passenden Befehl, z. B. sudo pacman -Syu patina.",
    ),
    (
        "Installed from the AUR: update it with your AUR helper.",
        "Aus dem AUR installiert: aktualisiere es mit deinem AUR-Helfer.",
    ),
    (
        "Installed from the Patina package repository: update it with your package manager.",
        "Aus der Patina-Paketquelle installiert: aktualisiere es mit deiner Paketverwaltung.",
    ),
    // Failures: what failed, what to do
    (
        "The search for updates failed",
        "Die Suche nach Updates ist fehlgeschlagen",
    ),
    ("The download failed", "Der Download ist fehlgeschlagen"),
    (
        "The signature check failed",
        "Die Signaturprüfung ist fehlgeschlagen",
    ),
    ("The installation failed", "Die Installation ist fehlgeschlagen"),
    (
        "Check the internet connection and try again later.",
        "Prüfe die Internetverbindung und versuche es später erneut.",
    ),
    (
        "Nothing was installed. Try again later; if it keeps failing, report a problem.",
        "Es wurde nichts installiert. Versuche es später erneut; wenn es weiter fehlschlägt, melde ein Problem.",
    ),
    (
        "Nothing was changed. Install the package by hand (see the message) or download it from the releases page.",
        "Es wurde nichts geändert. Installiere das Paket von Hand (siehe Meldung) oder lade es von der Release-Seite herunter.",
    ),
    // Notice bar
    (
        "Downloading Patina {version} … {progress}",
        "Lade Patina {version} herunter … {progress}",
    ),
    (
        "Checking the signature of Patina {version} …",
        "Prüfe die Signatur von Patina {version} …",
    ),
    (
        "Installing Patina {version} … (your password may be asked)",
        "Installiere Patina {version} … (eventuell wird dein Passwort abgefragt)",
    ),
    (
        "Patina {version} is installed · signature checked. Restart Patina to use it.",
        "Patina {version} ist installiert · Signatur geprüft. Starte Patina neu, um die neue Version zu nutzen.",
    ),
    // Report a problem
    ("Report a problem", "Problem melden"),
    (
        "Creates a diagnostic report (version, system, configuration check, last log lines, cleaned). You see it first and decide what goes along; then a prefilled issue opens on GitHub. Nothing is sent automatically.",
        "Erstellt einen Diagnosebericht (Version, System, Konfigurationsprüfung, letzte Log-Zeilen, bereinigt). Du siehst ihn vorher und entscheidest, was mitgeht. Danach öffnet sich ein vorausgefülltes Issue auf GitHub. Es wird nichts automatisch gesendet.",
    ),
    ("Open log folder", "Log-Ordner öffnen"),
    ("Create diagnostic report …", "Diagnosebericht erstellen …"),
    ("Collecting …", "Sammle …"),
    ("System and desktop", "System und Desktop"),
    (
        "Configuration check (patina --check-config)",
        "Konfigurationsprüfung (patina --check-config)",
    ),
    ("Last {count} log lines", "Letzte {count} Log-Zeilen"),
    (
        "Version and package type always go along. Home folders, host and user names, addresses and secrets are masked. Check the text before you share it.",
        "Version und Pakettyp gehen immer mit. Home-Ordner, Host- und Benutzernamen, Adressen und Geheimnisse sind maskiert. Prüfe den Text, bevor du ihn teilst.",
    ),
    ("Save as file", "Als Datei speichern"),
    ("Open issue on GitHub", "Issue auf GitHub öffnen"),
    (
        "The report is on the clipboard.",
        "Der Bericht ist in der Zwischenablage.",
    ),
    (
        "Saved as {name}. Attach this file to the issue.",
        "Gespeichert als {name}. Hänge diese Datei an das Issue an.",
    ),
    (
        "The report could not be saved: {error}",
        "Der Bericht konnte nicht gespeichert werden: {error}",
    ),
    (
        "The issue opened in your browser.",
        "Das Issue ist in deinem Browser geöffnet.",
    ),
    (
        "The issue opened in your browser. The report is too long for the link: save it as a file and attach it to the issue (“Attach files”).",
        "Das Issue ist in deinem Browser geöffnet. Der Bericht ist zu lang für den Link: Speichere ihn als Datei und hänge ihn an das Issue an („Datei anhängen“).",
    ),
    (
        "The browser could not be opened. Copy the report or save it instead.",
        "Der Browser konnte nicht geöffnet werden. Kopiere den Bericht oder speichere ihn stattdessen.",
    ),
    (
        "There is no log folder (no state folder).",
        "Es gibt keinen Log-Ordner (kein Statusordner).",
    ),
    (
        "The log folder could not be opened.",
        "Der Log-Ordner konnte nicht geöffnet werden.",
    ),
];
