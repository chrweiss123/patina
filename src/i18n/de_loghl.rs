// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (log highlighting and its IOC lists). Key = English text exactly as
//! passed to `tr()`.
//!
//! Not listed here because another catalog translates it already: "Copied: {host}"
//! (de_display, the hint after a click copies a text) and "not a regular file" (de_hosts).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Log highlighting", "Log-Hervorhebung"),
    ("Highlight log output", "Log-Ausgaben hervorheben"),
    (
        "Colours IP addresses, hashes, URLs, timestamps and error words in the terminal, and entries of your IOC lists (terminal.ioc_files in config.toml) in a strong style. A click on a coloured text copies it. A profile can switch it on or off for its own panes (log_highlight).",
        "Färbt IP-Adressen, Hashes, URLs, Zeitstempel und Fehlerwörter im Terminal ein, Einträge Ihrer IOC-Listen (terminal.ioc_files in config.toml) besonders kräftig. Ein Klick auf einen gefärbten Text kopiert ihn. Ein Profil kann es für seine eigenen Bereiche ein- oder ausschalten (log_highlight).",
    ),
    (
        "IOC list “{path}”: not an absolute path.",
        "IOC-Liste „{path}“: kein absoluter Pfad.",
    ),
    (
        "IOC list “{path}” was not read: {problem}",
        "IOC-Liste „{path}“ wurde nicht gelesen: {problem}",
    ),
    (
        "IOC list “{path}”: 1 line skipped (too long or no usable entry).",
        "IOC-Liste „{path}“: 1 Zeile übersprungen (zu lang oder kein brauchbarer Eintrag).",
    ),
    (
        "IOC list “{path}”: {count} lines skipped (too long or no usable entry).",
        "IOC-Liste „{path}“: {count} Zeilen übersprungen (zu lang oder kein brauchbarer Eintrag).",
    ),
    (
        "IOC lists hold more than {count} entries; the rest is ignored.",
        "Die IOC-Listen enthalten mehr als {count} Einträge; der Rest wird ignoriert.",
    ),
    (
        "More than {count} IOC lists; the rest is ignored.",
        "Mehr als {count} IOC-Listen; der Rest wird ignoriert.",
    ),
    ("larger than 4 MiB", "größer als 4 MiB"),
];
