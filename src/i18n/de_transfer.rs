// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (export and import of the settings). Key = English text exactly as
//! passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Snippets" (de_snippets),
//! "Layouts" (de_layouts).

pub const ENTRIES: &[(&str, &str)] = &[
    // The areas.
    ("Settings & shortcuts", "Einstellungen & Kürzel"),
    ("Host lists & notes", "Hostlisten & Notizen"),
    ("Own color schemes", "Eigene Farbschemata"),
    ("Plugins and their rights", "Plugins und ihre Rechte"),
    // Reading the export file.
    (
        "This is not a Patina export file.",
        "Das ist keine Exportdatei von Patina.",
    ),
    (
        "This file was made by a newer Patina (format {n}); update Patina to import it.",
        "Diese Datei stammt von einem neueren Patina (Format {n}); aktualisiere Patina, um sie zu importieren.",
    ),
    ("The export file is too large.", "Die Exportdatei ist zu groß."),
    (
        "The export file contains “{name}”, which is not allowed.",
        "Die Exportdatei enthält „{name}“, das ist nicht erlaubt.",
    ),
    (
        "The export file contains “{name}” twice.",
        "Die Exportdatei enthält „{name}“ doppelt.",
    ),
    (
        "The export file is damaged ({what}).",
        "Die Exportdatei ist beschädigt ({what}).",
    ),
    (
        "“{name}” in the export file is not text.",
        "„{name}“ in der Exportdatei ist kein Text.",
    ),
    ("its description is not valid", "ihre Beschreibung ist ungültig"),
    (
        "the list of areas does not match the content",
        "die Liste der Bereiche passt nicht zum Inhalt",
    ),
    ("plugin rights without the plugin", "Plugin-Rechte ohne das Plugin"),
    ("too many color schemes", "zu viele Farbschemata"),
    ("too many plugins", "zu viele Plugins"),
    ("a name is used twice", "ein Name kommt doppelt vor"),
    ("a name is not valid", "ein Name ist ungültig"),
    ("a header is broken", "ein Kopfeintrag ist kaputt"),
    // Reading the areas.
    (
        "The color scheme file {file} cannot be used and is left out.",
        "Die Farbschema-Datei {file} ist nicht brauchbar und wird ausgelassen.",
    ),
    (
        "The plugin {name} cannot be imported: {error}",
        "Das Plugin {name} kann nicht importiert werden: {error}",
    ),
    (
        "The plugin's name does not match its file name.",
        "Der Name des Plugins passt nicht zu seinem Dateinamen.",
    ),
    // Merging.
    (
        "{count} snippets do not fit and are left out.",
        "{count} Snippets passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "{count} layouts do not fit and are left out.",
        "{count} Layouts passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "{count} profiles do not fit and are left out.",
        "{count} Profile passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "“{name}” is marked “Only on this device” here; the list of that name in the file is left out.",
        "„{name}“ ist hier als „Nur auf diesem Gerät“ markiert; die gleichnamige Liste aus der Datei wird ausgelassen.",
    ),
    // The preview.
    (
        "{added} new · {changed} changed · {removed} removed · {unchanged} unchanged",
        "{added} neu · {changed} geändert · {removed} entfernt · {unchanged} unverändert",
    ),
    (
        "Profile environment variables are not exported; local ones are kept.",
        "Umgebungsvariablen der Profile werden nicht exportiert; die hiesigen bleiben erhalten.",
    ),
    (
        "{count} lists marked “Only on this device” stay as they are.",
        "{count} als „Nur auf diesem Gerät“ markierte Listen bleiben, wie sie sind.",
    ),
    (
        "Each plugin opens the install review; you decide about its rights again.",
        "Jedes Plugin öffnet die Installationsprüfung; du entscheidest erneut über seine Rechte.",
    ),
    ("version {version}", "Version {version}"),
    ("update {old} → {new}", "Update {old} → {new}"),
    (
        "differs from the installed one",
        "weicht vom installierten ab",
    ),
    ("Signed", "Signiert"),
    ("allowed there: {rights}", "dort erlaubt: {rights}"),
];
