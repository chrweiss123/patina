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
    // A reason in the notice about a colour scheme file.
    (
        "is from a newer Patina (format {version})",
        "stammt von einem neueren Patina (Format {version})",
    ),
];
