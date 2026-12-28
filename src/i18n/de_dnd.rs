// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (files dropped on a pane, `dnd.rs`, `dnd_app.rs`). Key = English text
//! exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel", "Replace" and
//! "Upload".

pub const ENTRIES: &[(&str, &str)] = &[
    ("Type a folder.", "Gib einen Ordner ein."),
    (
        "A folder cannot contain control characters.",
        "Ein Ordner darf keine Steuerzeichen enthalten.",
    ),
    (
        "Finish or cancel the open upload first.",
        "Schließe zuerst das offene Hochladen ab oder brich es ab.",
    ),
    (
        "Close the open dialog first; the drop was ignored.",
        "Schließe zuerst den offenen Dialog; das Ablegen wurde ignoriert.",
    ),
    (
        "Files cannot be dropped on tmux panes.",
        "Auf tmux-Bereichen lassen sich keine Dateien ablegen.",
    ),
    (
        "Files can be uploaded to ssh hosts only.",
        "Dateien lassen sich nur auf ssh-Hosts hochladen.",
    ),
    (
        "An ssh or tsh connection runs in this pane: a path of this computer would mean nothing \
         there. Open the host from Patina to upload files.",
        "In diesem Bereich läuft eine ssh- oder tsh-Verbindung: Ein Pfad dieses Computers hätte \
         dort keine Bedeutung. Öffne den Host aus Patina, um Dateien hochzuladen.",
    ),
    (
        "This is not a folder on the host.",
        "Das ist kein Ordner auf dem Host.",
    ),
    (
        "The upload was cancelled.",
        "Das Hochladen wurde abgebrochen.",
    ),
    (
        "The connection to the host broke.",
        "Die Verbindung zum Host ist abgebrochen.",
    ),
    (
        "Upload to the live host {host}?",
        "Auf den Live-Host {host} hochladen?",
    ),
    ("Upload to {host}?", "Auf {host} hochladen?"),
    (
        "These files exist in the folder on the host. Replace them?",
        "Diese Dateien gibt es im Ordner auf dem Host schon. Ersetzen?",
    ),
    ("exists", "vorhanden"),
    ("Folder on the host", "Ordner auf dem Host"),
    (
        "Presentation mode hides the folder; switch it off to change it.",
        "Der Präsentationsmodus verbirgt den Ordner; schalte ihn aus, um den Ordner zu ändern.",
    ),
    ("Connecting…", "Wird verbunden …"),
    (
        "Uploading… {done} of {total}",
        "Wird hochgeladen … {done} von {total}",
    ),
    ("Cancelling…", "Wird abgebrochen …"),
    (
        "This host is marked live. Enter does not upload here.",
        "Dieser Host ist als live markiert. Enter lädt hier nicht hoch.",
    ),
    (
        "Ctrl+Enter replaces; Enter and Esc keep the files on the host.",
        "Strg+Enter ersetzt; Enter und Esc behalten die Dateien auf dem Host.",
    ),
    (
        "Ctrl+Enter uploads, Esc cancels.",
        "Strg+Enter lädt hoch, Esc bricht ab.",
    ),
    (
        "A file that exists on the host is never replaced without asking. Enter uploads, Esc \
         cancels.",
        "Eine Datei, die es auf dem Host schon gibt, wird nie ohne Rückfrage ersetzt. Enter lädt \
         hoch, Esc bricht ab.",
    ),
    ("Keep them", "Behalten"),
    ("Upload to live host", "Auf Live-Host hochladen"),
    (
        "1 path has control or invisible characters; it was left out.",
        "1 Pfad enthält Steuer- oder unsichtbare Zeichen; er wurde ausgelassen.",
    ),
    (
        "{count} paths have control or invisible characters; they were left out.",
        "{count} Pfade enthalten Steuer- oder unsichtbare Zeichen; sie wurden ausgelassen.",
    ),
    (
        "1 folder or special file was left out: only files are uploaded.",
        "1 Ordner oder Spezialdatei wurde ausgelassen: Nur Dateien werden hochgeladen.",
    ),
    (
        "{count} folders or special files were left out: only files are uploaded.",
        "{count} Ordner oder Spezialdateien wurden ausgelassen: Nur Dateien werden hochgeladen.",
    ),
    (
        "1 file cannot be read; it was left out.",
        "1 Datei lässt sich nicht lesen; sie wurde ausgelassen.",
    ),
    (
        "{count} files cannot be read; they were left out.",
        "{count} Dateien lassen sich nicht lesen; sie wurden ausgelassen.",
    ),
    (
        "1 file was uploaded to {host}.",
        "1 Datei wurde auf {host} hochgeladen.",
    ),
    (
        "{count} files were uploaded to {host}.",
        "{count} Dateien wurden auf {host} hochgeladen.",
    ),
    ("1 file was uploaded.", "1 Datei wurde hochgeladen."),
    (
        "{count} files were uploaded.",
        "{count} Dateien wurden hochgeladen.",
    ),
    (
        "Cancelled: the file on the host was left as it was.",
        "Abgebrochen: Die Datei auf dem Host blieb unverändert.",
    ),
    (
        "No free name for the new copy on the host.",
        "Kein freier Name für die neue Kopie auf dem Host.",
    ),
    (
        "The old file was removed, but the new copy could not take its name ({error}); it is on the host as {file}.",
        "Die alte Datei wurde entfernt, aber die neue Kopie konnte ihren Namen nicht übernehmen ({error}); sie liegt auf dem Host als {file}.",
    ),
    (
        "The host does not say how large the file is.",
        "Der Host nennt die Größe der Datei nicht.",
    ),
    (
        "The host sent more than the size it stated ({size}); the download was stopped.",
        "Der Host hat mehr als die angegebene Größe ({size}) geschickt; der Download wurde abgebrochen.",
    ),
    (
        "Cancelled: the incomplete file was removed from the host.",
        "Abgebrochen: Die unvollständige Datei wurde vom Host entfernt.",
    ),
];
