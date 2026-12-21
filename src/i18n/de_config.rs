// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (config). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Close", "Schließen"),
    ("Settings could not be saved: {error}", "Die Einstellungen konnten nicht gespeichert werden: {error}"),
    ("The config file could not be read: {error}", "Die Konfigurationsdatei konnte nicht gelesen werden: {error}"),
    ("The config file is too large and was ignored.", "Die Konfigurationsdatei ist zu groß und wurde ignoriert."),
    (
        "The config file is not valid UTF-8 text and was ignored.",
        "Die Konfigurationsdatei ist kein gültiger UTF-8-Text und wurde ignoriert.",
    ),
    (
        "The config file could not be understood; the settings stay as they are.",
        "Die Konfigurationsdatei ist unverständlich; die Einstellungen bleiben unverändert.",
    ),
    (
        "Config file, line {line}: not understood and ignored.",
        "Konfigurationsdatei, Zeile {line}: nicht verständlich, wird ignoriert.",
    ),
    ("Unknown section [{name}] ignored.", "Unbekannter Abschnitt [{name}] wird ignoriert."),
    (
        "Setting '{name}' has an invalid value and was ignored.",
        "Die Einstellung „{name}“ hat einen ungültigen Wert und wird ignoriert.",
    ),
    (
        "Setting '{name}' is out of range and was limited to {value}.",
        "Die Einstellung „{name}“ liegt außerhalb des Bereichs und wurde auf {value} begrenzt.",
    ),
    (
        "Setting '{name}' appears more than once; the later one is ignored.",
        "Die Einstellung „{name}“ kommt mehrfach vor; die spätere wird ignoriert.",
    ),
    ("Unknown setting '{name}' ignored.", "Unbekannte Einstellung „{name}“ wird ignoriert."),
    (
        "The config file is from a newer Patina (schema {version}); unknown settings are ignored.",
        "Die Konfigurationsdatei stammt von einem neueren Patina (Schema {version}); unbekannte Einstellungen werden ignoriert.",
    ),
    (
        "Too many shortcuts in the config file; the rest is ignored.",
        "Zu viele Tastenkürzel in der Konfigurationsdatei; der Rest wird ignoriert.",
    ),
];
