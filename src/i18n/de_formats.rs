// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (file format versions and migration backups, see `formats.rs`). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "{file} now uses the file format of this Patina version; the previous file was kept as {path}.",
        "{file} verwendet jetzt das Dateiformat dieser Patina-Version; die bisherige Datei wurde als {path} aufbewahrt.",
    ),
    (
        "{file} is from a newer Patina (format {version}); what this version does not know is ignored.",
        "{file} stammt von einem neueren Patina (Format {version}); was diese Version nicht kennt, wird ignoriert.",
    ),
    // A plugin file could not be rewritten.
    (
        "the backups of the older file format are all taken; delete old .format-*.bak files",
        "die Sicherungen des älteren Dateiformats sind alle belegt; lösche alte .format-*.bak-Dateien",
    ),
    // A plugin file of a format this version does not know could not be backed up.
    (
        "the file has a format this Patina version does not know, and {path} already holds an earlier backup; move the backup away",
        "die Datei hat ein Format, das diese Patina-Version nicht kennt, und {path} enthält bereits eine frühere Sicherung; verschiebe die Sicherung",
    ),
    // A reason in the notice about a colour scheme file.
    (
        "is from a newer Patina (format {version})",
        "stammt von einem neueren Patina (Format {version})",
    ),
    // patina --check-config
    (
        "No config folder: neither XDG_CONFIG_HOME nor HOME is set.",
        "Kein Konfigurationsordner: weder XDG_CONFIG_HOME noch HOME ist gesetzt.",
    ),
    ("Config folder: {path}", "Konfigurationsordner: {path}"),
    ("No problems found.", "Keine Fehler gefunden."),
    (
        "Plugin “{plugin}”: the setting “{key}” is not valid and uses its default.",
        "Plugin „{plugin}“: Die Einstellung „{key}“ ist ungültig und hat ihren Standardwert.",
    ),
    (
        "serial.toml: some lines could not be read and would be lost on the next save.",
        "serial.toml: Einige Zeilen konnten nicht gelesen werden und gingen beim nächsten Speichern verloren.",
    ),
    (
        "Plugin “{plugin}”: its stored data cannot be used: {why}",
        "Plugin „{plugin}“: Seine gespeicherten Daten sind nicht verwendbar: {why}",
    ),
    (
        "Plugin “{plugin}”: its stored data is from a newer Patina (format {version}) and is not used.",
        "Plugin „{plugin}“: Seine gespeicherten Daten stammen von einem neueren Patina (Format {version}) und werden nicht verwendet.",
    ),
];
