// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (documentation from command blocks: the card, saving, the wiki upload).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menus, palette, AI panel
    (
        "Create documentation from blocks…",
        "Dokumentation aus Blöcken erstellen …",
    ),
    ("Documentation from command blocks", "Dokumentation aus Befehlsblöcken"),
    // Choosing the blocks
    ("Runbook", "Runbook"),
    ("Wiki article", "Wiki-Artikel"),
    ("Title (optional)", "Titel (optional)"),
    (
        "This pane has no finished command blocks (they need the shell integration).",
        "Dieser Bereich hat keine abgeschlossenen Befehlsblöcke (sie brauchen die Shell-Integration).",
    ),
    ("(command unknown)", "(Befehl unbekannt)"),
    ("{chosen} of {count} sent · {size}", "{chosen} von {count} gesendet · {size}"),
    ("1 block", "1 Block"),
    ("{count} blocks", "{count} Blöcke"),
    ("Select none", "Keinen auswählen"),
    ("Show what is sent", "Zeigen, was gesendet wird"),
    ("Hide what is sent", "Ausblenden, was gesendet wird"),
    (
        "Besides this, only the instructions for the AI are sent.",
        "Außerdem werden nur die Anweisungen für die KI gesendet.",
    ),
    ("{count} bytes", "{count} Bytes"),
    ("{size} KB", "{size} KB"),
    ("Write with AI", "Mit KI schreiben"),
    ("Too much is ticked; untick some blocks.", "Zu viel ausgewählt; wähle einige Blöcke ab."),
    // Waiting
    ("Writing…", "Schreibt …"),
    ("{provider} is writing…", "{provider} schreibt …"),
    // The result
    ("1 step", "1 Schritt"),
    ("{count} steps", "{count} Schritte"),
    (
        "Patina reads this as a runbook with {steps}.",
        "Patina liest das als Runbook mit {steps}.",
    ),
    (
        "The runbook has no steps (fenced code blocks).",
        "Das Runbook hat keine Schritte (umzäunte Codeblöcke).",
    ),
    (
        "The runbook is larger than Patina reads.",
        "Das Runbook ist größer, als Patina liest.",
    ),
    (
        "Patina would leave out parts of this runbook; fix the problems first.",
        "Patina würde Teile dieses Runbooks auslassen; behebe zuerst die Probleme.",
    ),
    ("Runbook name", "Name des Runbooks"),
    ("Save as runbook", "Als Runbook speichern"),
    (
        "Path of a Markdown file, e.g. ~/docs/restart.md",
        "Pfad einer Markdown-Datei, z. B. ~/docs/restart.md",
    ),
    ("Save as file", "Als Datei speichern"),
    ("Copied.", "Kopiert."),
    ("Documentation", "Dokumentation"),
    ("Type a name first.", "Gib zuerst einen Namen ein."),
    ("This name cannot be a file name.", "Dieser Name kann kein Dateiname sein."),
    (
        "The file must end in .md or .markdown.",
        "Die Datei muss auf .md oder .markdown enden.",
    ),
    (
        "Type a full path (starting with / or ~/).",
        "Gib einen vollständigen Pfad ein (beginnend mit / oder ~/).",
    ),
    (
        "There is no config folder to keep runbooks in.",
        "Es gibt keinen Konfigurationsordner für Runbooks.",
    ),
    ("Saved as {path}.", "Gespeichert als {path}."),
    (
        "The file could not be written: {error}",
        "Die Datei konnte nicht geschrieben werden: {error}",
    ),
    ("{path} exists. Write over it?", "{path} gibt es schon. Überschreiben?"),
    ("Overwrite", "Überschreiben"),
    // The wiki upload
    ("Upload to wiki…", "Ins Wiki hochladen …"),
    ("Wiki settings…", "Wiki-Einstellungen …"),
    ("Set up wiki upload…", "Wiki-Upload einrichten …"),
    ("Uploading…", "Lädt hoch …"),
    ("Wiki upload (BookStack)", "Wiki-Upload (BookStack)"),
    (
        "Pages go to a book of a BookStack wiki through its API. The address must be HTTPS. The token (id and secret, from your BookStack profile) is kept in the system keyring.",
        "Seiten gehen über die API in ein Buch eines BookStack-Wikis. Die Adresse muss HTTPS sein. Das Token (ID und Geheimnis, aus deinem BookStack-Profil) liegt im Schlüsselbund des Systems.",
    ),
    (
        "Address, e.g. https://wiki.example.org",
        "Adresse, z. B. https://wiki.example.org",
    ),
    ("Book id", "Buch-ID"),
    (
        "Token id (empty: keep the saved one)",
        "Token-ID (leer: die gespeicherte behalten)",
    ),
    (
        "Token secret (empty: keep the saved one)",
        "Token-Geheimnis (leer: das gespeicherte behalten)",
    ),
    ("Remove wiki upload", "Wiki-Upload entfernen"),
    (
        "Approve {url} as the wiki for uploads? Only pages you upload yourself go there, each after asking.",
        "{url} als Wiki für Uploads freigeben? Nur Seiten, die du selbst hochlädst, gehen dorthin, jede nach Rückfrage.",
    ),
    (
        "Upload the page “{title}” to the wiki at {url}?",
        "Die Seite „{title}“ ins Wiki unter {url} hochladen?",
    ),
    (
        "Type the id of the book the pages go to.",
        "Gib die ID des Buchs ein, in das die Seiten gehen.",
    ),
    (
        "Type both the token id and the token secret (no spaces).",
        "Gib Token-ID und Token-Geheimnis ein (ohne Leerzeichen).",
    ),
    (
        "There is no config folder to keep the wiki settings in.",
        "Es gibt keinen Konfigurationsordner für die Wiki-Einstellungen.",
    ),
    (
        "The wiki settings could not be saved: {error}",
        "Die Wiki-Einstellungen konnten nicht gespeichert werden: {error}",
    ),
    ("The wiki is set up for uploads.", "Das Wiki ist für Uploads eingerichtet."),
    ("Wiki upload removed.", "Wiki-Upload entfernt."),
    ("No wiki is set up for uploads.", "Es ist kein Wiki für Uploads eingerichtet."),
    (
        "The wiki's address is not approved; save it again to approve it.",
        "Die Adresse des Wikis ist nicht freigegeben; speichere sie erneut, um sie freizugeben.",
    ),
    (
        "No token is saved for the wiki; enter it in the wiki settings.",
        "Für das Wiki ist kein Token gespeichert; gib es in den Wiki-Einstellungen ein.",
    ),
    (
        "The wiki could not be reached: {error}",
        "Das Wiki war nicht erreichbar: {error}",
    ),
    (
        "The wiki answered with error {status}.",
        "Das Wiki antwortete mit Fehler {status}.",
    ),
    (
        "The wiki answered with error {status}: {text}",
        "Das Wiki antwortete mit Fehler {status}: {text}",
    ),
    ("Uploaded to the wiki: {page}", "Ins Wiki hochgeladen: {page}"),
    ("page {id}", "Seite {id}"),
    ("a new page", "eine neue Seite"),
];
