// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (documentation from command blocks: the Confluence file and upload).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Saving
    (
        "Path of a file: .md for Markdown, .xhtml for Confluence",
        "Pfad einer Datei: .md für Markdown, .xhtml für Confluence",
    ),
    (
        "The file must end in .md, .markdown or .xhtml.",
        "Die Datei muss auf .md, .markdown oder .xhtml enden.",
    ),
    // The buttons and questions of the card
    ("Upload to Confluence…", "Zu Confluence hochladen …"),
    ("Confluence settings…", "Confluence-Einstellungen …"),
    ("Set up Confluence upload…", "Upload zu Confluence einrichten …"),
    (
        "Upload the page “{title}” to the space {space} of Confluence at {url}?",
        "Die Seite „{title}“ in den Bereich {space} von Confluence unter {url} hochladen?",
    ),
    (
        "Approve {url} as the Confluence site for uploads? Only pages you upload yourself go there, each after asking.",
        "{url} als Confluence-Ziel für Uploads freigeben? Dorthin gehen nur Seiten, die du selbst hochlädst, jede nach Rückfrage.",
    ),
    // The setup form
    ("Confluence upload", "Upload zu Confluence"),
    (
        "Pages go to a space of Confluence through its REST API. The address must be HTTPS; for Confluence Cloud it ends in /wiki. Cloud takes the e-mail of your account and an API token, Data Center a personal access token (leave the e-mail empty). The token is kept in the system keyring.",
        "Seiten gehen über die REST-API in einen Bereich von Confluence. Die Adresse muss HTTPS sein; bei Confluence Cloud endet sie auf /wiki. Cloud braucht die E-Mail-Adresse deines Kontos und ein API-Token, Data Center ein persönliches Zugriffstoken (E-Mail leer lassen). Das Token liegt im Schlüsselbund des Systems.",
    ),
    (
        "Address, e.g. https://example.atlassian.net/wiki",
        "Adresse, z. B. https://example.atlassian.net/wiki",
    ),
    ("Space key", "Bereichsschlüssel"),
    ("Parent page id (optional)", "ID der übergeordneten Seite (optional)"),
    ("E-mail (Cloud only)", "E-Mail (nur Cloud)"),
    (
        "API token or personal access token (empty: keep the saved one)",
        "API-Token oder persönliches Zugriffstoken (leer: gespeichertes behalten)",
    ),
    ("Remove Confluence upload", "Upload zu Confluence entfernen"),
    (
        "Type the key of the space the pages go to.",
        "Gib den Schlüssel des Bereichs ein, in den die Seiten gehen.",
    ),
    (
        "The parent page id is a number (or empty).",
        "Die ID der übergeordneten Seite ist eine Zahl (oder leer).",
    ),
    (
        "Type the token, and for Confluence Cloud the e-mail address of your account (no spaces).",
        "Gib das Token ein und bei Confluence Cloud die E-Mail-Adresse deines Kontos (ohne Leerzeichen).",
    ),
    ("Confluence is set up for uploads.", "Confluence ist für Uploads eingerichtet."),
    ("Confluence upload removed.", "Upload zu Confluence entfernt."),
    // The upload
    (
        "No token is saved for Confluence; enter it in the Confluence settings.",
        "Für Confluence ist kein Token gespeichert; gib es in den Confluence-Einstellungen ein.",
    ),
    (
        "The Confluence token was saved for another address; enter it again in the Confluence settings.",
        "Das Confluence-Token wurde für eine andere Adresse gespeichert; gib es in den Confluence-Einstellungen neu ein.",
    ),
];
