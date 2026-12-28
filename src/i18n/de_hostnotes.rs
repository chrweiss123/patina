// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host info: notes and documentation links per host). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Host info", "Host-Infos"),
    ("Host info is not available here.", "Host-Infos sind hier nicht verfügbar."),
    ("Warning", "Warnung"),
    ("Hidden in presentation mode.", "Im Präsentationsmodus verborgen."),
    (
        "host-info.toml: 1 entry or line could not be read and was left out.",
        "host-info.toml: 1 Eintrag oder 1 Zeile konnte nicht gelesen werden und wurde ausgelassen.",
    ),
    (
        "host-info.toml: {count} entries or lines could not be read and were left out.",
        "host-info.toml: {count} Einträge oder Zeilen konnten nicht gelesen werden und wurden ausgelassen.",
    ),
    (
        "host-info.toml had comments Patina could not keep; the previous version was saved as {path}.",
        "host-info.toml enthielt Kommentare, die Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    ("Open documentation", "Doku öffnen"),
    (
        "Only when the host info of the pane has links",
        "Nur wenn die Host-Infos des Panes Links haben",
    ),
    (
        "Opens the documentation links of the host",
        "Öffnet die Doku-Links des Hosts",
    ),
];
