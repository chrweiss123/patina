// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (config). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "The config file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Konfigurationsdatei wurde auf der Platte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    ("Settings could not be saved: {error}", "Die Einstellungen konnten nicht gespeichert werden: {error}"),
    (
        "The config file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Konfigurationsdatei enthielt Inhalte, die Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    (
        "Settings were not saved: the config file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Die Einstellungen wurden nicht gespeichert: Die Konfigurationsdatei enthält Inhalte, die Patina nicht übernehmen kann, und {path} enthält bereits eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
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
        "Setting '{name}' has more than {count} entries; only the first {count} are used.",
        "Die Einstellung „{name}“ hat mehr als {count} Einträge; nur die ersten {count} werden verwendet.",
    ),
    (
        "Setting '{name}': own patterns that cannot be used are skipped ({count}); see Settings → Terminal → Evidence log.",
        "Einstellung '{name}': nicht verwendbare eigene Muster werden übersprungen ({count}); siehe Einstellungen → Terminal → Nachweis-Protokoll.",
    ),
    (
        "Too many shortcuts in the config file; the rest is ignored.",
        "Zu viele Tastenkürzel in der Konfigurationsdatei; der Rest wird ignoriert.",
    ),
];
