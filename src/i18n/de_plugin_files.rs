// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins, API 3: the save and open dialog). Key = English text exactly
//! as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // File requests of answers (plugin/file.rs)
    (
        "the file request is not in the format of the plugin API",
        "die Dateianfrage entspricht nicht dem Format der Plugin-API",
    ),
    (
        "the state of a file request is larger than 64 KiB",
        "der Zustand einer Dateianfrage ist größer als 64 KiB",
    ),
    (
        "the name of the file to save is not a plain file name",
        "der Name der zu speichernden Datei ist kein einfacher Dateiname",
    ),
    (
        "the content of the file is not valid base64",
        "der Inhalt der Datei ist kein gültiges Base64",
    ),
    (
        "a file to save has either text or base64",
        "eine zu speichernde Datei hat entweder text oder base64",
    ),
    (
        "the file to save is larger than 64 MiB",
        "die zu speichernde Datei ist größer als 64 MiB",
    ),
    (
        "a file request either saves or opens",
        "eine Dateianfrage speichert oder öffnet, nicht beides",
    ),
    (
        "the extensions of a file to open are not short letters and digits",
        "die Endungen einer zu öffnenden Datei sind keine kurzen Buchstaben und Ziffern",
    ),
    (
        "only the answer to a command may ask for a file",
        "nur die Antwort auf einen Befehl darf nach einer Datei fragen",
    ),
    (
        "the answer to a cancelled file dialog may not ask for a file again",
        "die Antwort auf einen abgebrochenen Dateidialog darf nicht erneut nach einer Datei fragen",
    ),
    (
        "The plugin accepts only these files: {types}",
        "Das Plugin nimmt nur diese Dateien an: {types}",
    ),
    ("{file} is not a file.", "{file} ist keine Datei."),
    (
        "{file} is larger than the plugin accepts ({size}).",
        "{file} ist größer, als das Plugin annimmt ({size}).",
    ),
    (
        "{file} is not a text file (UTF-8).",
        "{file} ist keine Textdatei (UTF-8).",
    ),
    ("any file", "jede Datei"),
    // The dialog (plugin_app/file.rs)
    (
        "The file is too large for this plugin.",
        "Die Datei ist zu groß für dieses Plugin.",
    ),
    (
        "Plugin “{plugin}” wants to save a file",
        "Plugin „{plugin}“ möchte eine Datei speichern",
    ),
    (
        "Plugin “{plugin}” asks you to open a file",
        "Plugin „{plugin}“ bittet dich, eine Datei zu öffnen",
    ),
    (
        "{name} ({size}). Only the file you confirm here is written; an existing file is never replaced.",
        "{name} ({size}). Nur die Datei, die du hier bestätigst, wird geschrieben; eine vorhandene Datei wird nie ersetzt.",
    ),
    (
        "{types}, at most {size}. The plugin gets only this file's name and content, never its folder.",
        "{types}, höchstens {size}. Das Plugin bekommt nur Namen und Inhalt dieser Datei, nie ihren Ordner.",
    ),
    ("Path of the file", "Pfad der Datei"),
    (
        "Presentation mode hides the path; switch it off to change it.",
        "Der Präsentationsmodus verbirgt den Pfad; schalte ihn aus, um ihn zu ändern.",
    ),
    ("Saving…", "Speichere …"),
    ("Enter saves, Esc cancels.", "Enter speichert, Esc bricht ab."),
    ("Enter opens, Esc cancels.", "Enter öffnet, Esc bricht ab."),
    (
        "Plugin “{plugin}” was replaced while its file dialog was open: nothing was handed over to it.",
        "Plugin „{plugin}“ wurde ersetzt, während sein Dateidialog offen war: Ihm wurde nichts übergeben.",
    ),
];
