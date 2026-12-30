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
