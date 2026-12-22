// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (core). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Update banner
    (
        "Patina {version} is available.",
        "Patina {version} ist verfügbar.",
    ),
    (
        "Patina {version} is available. {hint}",
        "Patina {version} ist verfügbar. {hint}",
    ),
    (
        "Downloading and verifying Patina {version}…",
        "Patina {version} wird heruntergeladen und geprüft …",
    ),
    (
        "Patina {version} is installed. Restart Patina to use it.",
        "Patina {version} ist installiert. Starte Patina neu, um es zu verwenden.",
    ),
    (
        "Update failed: {error}",
        "Aktualisierung fehlgeschlagen: {error}",
    ),
    ("Update now", "Jetzt aktualisieren"),
    ("Later", "Später"),
    ("Close", "Schließen"),
    // Update errors and hints
    (
        "Update through your AUR helper, e.g.: yay -Syu patina-bin",
        "Aktualisiere über deinen AUR-Helfer, z. B.: yay -Syu patina-bin",
    ),
    (
        "Download the new package from {url}",
        "Lade das neue Paket von {url} herunter",
    ),
    (
        "Release response unreadable: {error}",
        "Antwort zur Version nicht lesbar: {error}",
    ),
    (
        "Release {tag} contains no matching package",
        "Version {tag} enthält kein passendes Paket",
    ),
    (
        "Release {tag} contains no signature",
        "Version {tag} enthält keine Signatur",
    ),
    (
        "Download URL not trusted",
        "Download-Adresse nicht vertrauenswürdig",
    ),
    ("{url}: {error}", "{url}: {error}"),
    (
        "Public key invalid: {error}",
        "Öffentlicher Schlüssel ungültig: {error}",
    ),
    (
        "Signature unreadable: {error}",
        "Signatur nicht lesbar: {error}",
    ),
    ("Signature invalid: {error}", "Signatur ungültig: {error}"),
    (
        "Signature belongs to a different release",
        "Die Signatur gehört zu einer anderen Version",
    ),
    (
        "The downloaded file is not a package for this installation",
        "Die heruntergeladene Datei ist kein Paket für diese Installation",
    ),
    (
        "This installation kind has no self-update",
        "Diese Installationsart unterstützt keine Selbstaktualisierung",
    ),
    (
        "Self-update not possible",
        "Selbstaktualisierung nicht möglich",
    ),
    (
        "Invalid path of the AppImage file",
        "Ungültiger Pfad der AppImage-Datei",
    ),
    (
        "{path} cannot be replaced: {error}",
        "{path} kann nicht ersetzt werden: {error}",
    ),
    (
        "{path} not writable: {error}",
        "{path} ist nicht beschreibbar: {error}",
    ),
    ("Manually: sudo {command}", "Manuell: sudo {command}"),
    (
        "Installation ended with {status}. {manual}",
        "Die Installation endete mit {status}. {manual}",
    ),
    (
        "pkexec could not be started ({error}). {manual}",
        "pkexec konnte nicht gestartet werden ({error}). {manual}",
    ),
    (
        "{program} was not found. Install the package by hand.",
        "{program} wurde nicht gefunden. Installiere das Paket von Hand.",
    ),
    ("HOME is not set", "HOME ist nicht gesetzt"),
    (
        "{path} cannot be created: {error}",
        "{path} kann nicht angelegt werden: {error}",
    ),
    ("Background task aborted", "Hintergrundaufgabe abgebrochen"),
    ("Response is not text", "Die Antwort ist kein Text"),
    ("Signature is not text", "Die Signatur ist kein Text"),
    // Context menu
    ("Copy", "Kopieren"),
    ("Paste", "Einfügen"),
    ("Select all", "Alles auswählen"),
    ("Split below", "Darunter teilen"),
    ("Split beside", "Daneben teilen"),
    ("Close pane", "Pane schließen"),
    // Search bar
    ("Search…", "Suchen …"),
    ("No matches", "Keine Treffer"),
];
