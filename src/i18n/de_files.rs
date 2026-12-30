// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the file browser and SFTP). Key = English text exactly as passed to
//! `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel", "Close",
//! "Delete", "Files", "Read again", "Replace", "This computer", "ssh could not be started:
//! {error}" and "ssh gave no usable answer.".

pub const ENTRIES: &[(&str, &str)] = &[
    ("this computer", "diesem Computer"),
    ("Upload", "Hochladen"),
    ("Reading…", "Wird gelesen …"),
    (
        "Downloaded {name} ({size}).",
        "{name} heruntergeladen ({size}).",
    ),
    ("Uploaded {name} ({size}).", "{name} hochgeladen ({size})."),
    (
        "Only the first {size} are shown.",
        "Nur die ersten {size} werden angezeigt.",
    ),
    (
        "No preview for this kind of file.",
        "Keine Vorschau für diese Art von Datei.",
    ),
    (
        "No such file or folder.",
        "Datei oder Ordner nicht gefunden.",
    ),
    ("Permission denied.", "Zugriff verweigert."),
    (
        "This is a link; it is not followed.",
        "Das ist ein Link; ihm wird nicht gefolgt.",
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
