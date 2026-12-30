// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host info: notes and documentation links per host). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Host info", "Host-Infos"),
    ("Host info is not available here.", "Host-Infos sind hier nicht verfügbar."),
    ("Warning", "Warnung"),
    ("Hidden in presentation mode.", "Im Präsentationsmodus verborgen."),
    (
        "inventory.json: 1 host info entry could not be used and was left out.",
        "inventory.json: 1 Hosthinweis war nicht brauchbar und wurde weggelassen.",
    ),
    (
        "inventory.json: {count} host info entries could not be used and were left out.",
        "inventory.json: {count} Hosthinweise waren nicht brauchbar und wurden weggelassen.",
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
