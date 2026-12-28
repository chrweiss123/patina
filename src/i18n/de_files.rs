// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the file browser and SFTP). Key = English text exactly as passed to
//! `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel", "Close",
//! "Delete", "Files", "Read again", "Replace", "This computer", "ssh could not be started:
//! {error}" and "ssh gave no usable answer.".

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Show or hide the file browser",
        "Dateibrowser ein- oder ausblenden",
    ),
    ("All places", "Alle Orte"),
    ("Folder above", "Übergeordneter Ordner"),
    ("this computer", "diesem Computer"),
    ("cd here", "cd hierher"),
    ("Download", "Herunterladen"),
    ("Upload", "Hochladen"),
    ("Rename", "Umbenennen"),
    ("Reading…", "Wird gelesen …"),
    ("This folder is empty.", "Dieser Ordner ist leer."),
    (
        "↑↓ choose · Enter open · Esc terminal",
        "↑↓ wählen · Enter öffnen · Esc Terminal",
    ),
    (
        "Enter open · ⌫ up · D download · U upload · C cd · F2 rename · Del delete",
        "Enter öffnen · ⌫ hoch · D herunterladen · U hochladen · C cd · F2 umbenennen · Entf löschen",
    ),
    (
        "The hosts of open ssh panes are listed here too.",
        "Die Hosts offener ssh-Bereiche werden hier ebenfalls aufgeführt.",
    ),
    (
        "Only the first {count} entries are listed.",
        "Nur die ersten {count} Einträge werden aufgelistet.",
    ),
    (
        "1 entry with an unusable name is not shown.",
        "1 Eintrag mit unbrauchbarem Namen wird nicht angezeigt.",
    ),
    (
        "{count} entries with unusable names are not shown.",
        "{count} Einträge mit unbrauchbaren Namen werden nicht angezeigt.",
    ),
    ("Downloads go to {folder}", "Downloads landen in {folder}"),
    (
        "Uploads go to {host}:{folder}",
        "Uploads landen in {host}:{folder}",
    ),
    (
        "Open a host to upload to it.",
        "Öffne einen Host, um dorthin hochzuladen.",
    ),
    (
        "Open a host first: uploads go to the folder opened there last.",
        "Öffne zuerst einen Host: Uploads landen im dort zuletzt geöffneten Ordner.",
    ),
    (
        "A copy is under way; wait for it to end.",
        "Eine Kopie läuft; warte, bis sie fertig ist.",
    ),
    ("Downloading {name}…", "{name} wird heruntergeladen …"),
    ("Uploading {name}…", "{name} wird hochgeladen …"),
    ("{done} of {total}", "{done} von {total}"),
    ("Downloaded {name} ({size}).", "{name} heruntergeladen ({size})."),
    ("Uploaded {name} ({size}).", "{name} hochgeladen ({size})."),
    (
        "Delete “{name}” on {place}? This cannot be undone.",
        "„{name}“ auf {place} löschen? Das lässt sich nicht rückgängig machen.",
    ),
    (
        "Only an empty folder can be deleted.",
        "Nur ein leerer Ordner kann gelöscht werden.",
    ),
    (
        "Rename “{name}” to “{new}” on {place}?",
        "„{name}“ auf {place} in „{new}“ umbenennen?",
    ),
    (
        "“{name}” exists already there. Replace it?",
        "„{name}“ gibt es dort schon. Ersetzen?",
    ),
    (
        "Ctrl+Enter confirms · Enter or Esc cancels",
        "Strg+Enter bestätigt · Enter oder Esc bricht ab",
    ),
    ("New name for “{name}”:", "Neuer Name für „{name}“:"),
    ("Type a name.", "Gib einen Namen ein."),
    (
        "A name cannot contain a slash or control characters.",
        "Ein Name darf keinen Schrägstrich und keine Steuerzeichen enthalten.",
    ),
    ("That name exists already.", "Diesen Namen gibt es schon."),
    (
        "This path has control characters; it is not typed.",
        "Dieser Pfad enthält Steuerzeichen; er wird nicht eingegeben.",
    ),
    (
        "Only the first {size} are shown.",
        "Nur die ersten {size} werden angezeigt.",
    ),
    ("Too large for a preview.", "Zu groß für eine Vorschau."),
    (
        "No preview for this kind of file.",
        "Keine Vorschau für diese Art von Datei.",
    ),
    ("No such file or folder.", "Datei oder Ordner nicht gefunden."),
    ("Permission denied.", "Zugriff verweigert."),
    (
        "This is a link; it is not followed.",
        "Das ist ein Link; ihm wird nicht gefolgt.",
    ),
    (
        "This name cannot be used on this computer.",
        "Dieser Name kann auf diesem Computer nicht verwendet werden.",
    ),
    (
        "The host of this copy is no longer connected.",
        "Der Host dieser Kopie ist nicht mehr verbunden.",
    ),
    ("Only files can be copied.", "Nur Dateien können kopiert werden."),
    (
        "The file browser works with ssh hosts only.",
        "Der Dateibrowser funktioniert nur mit ssh-Hosts.",
    ),
    ("No SFTP connection: {reason}", "Keine SFTP-Verbindung: {reason}"),
    (
        "No SFTP connection: the host does not offer SFTP.",
        "Keine SFTP-Verbindung: Der Host bietet kein SFTP an.",
    ),
    (
        "The host refused (code {code}).",
        "Der Host hat abgelehnt (Code {code}).",
    ),
    (
        "The host refused: {reason}",
        "Der Host hat abgelehnt: {reason}",
    ),
    (
        "The host sent an answer that is not valid SFTP.",
        "Der Host hat eine Antwort gesendet, die kein gültiges SFTP ist.",
    ),
    (
        "The SFTP connection broke: {reason}",
        "Die SFTP-Verbindung ist abgebrochen: {reason}",
    ),
];
