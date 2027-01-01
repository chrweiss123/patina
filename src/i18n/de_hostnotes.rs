// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host info: notes and documentation links per host). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Host info", "Host-Infos"),
    (
        "Host info is not available here.",
        "Host-Infos sind hier nicht verfügbar.",
    ),
    ("Warning", "Warnung"),
    (
        "Hidden in presentation mode.",
        "Im Präsentationsmodus verborgen.",
    ),
    (
        "inventory.json: 1 host info entry could not be used and was left out.",
        "inventory.json: 1 Hosthinweis war nicht brauchbar und wurde weggelassen.",
    ),
    (
        "inventory.json: {count} host info entries could not be used and were left out.",
        "inventory.json: {count} Hosthinweise waren nicht brauchbar und wurden weggelassen.",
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
    // The editor of a host's note.
    (
        "The note has changes that are not saved yet. What should happen to them?",
        "Die Notiz hat Änderungen, die noch nicht gespeichert sind. Was soll damit geschehen?",
    ),
    ("Keep editing", "Weiter bearbeiten"),
    (
        "Write in Markdown: **bold**, - lists, `code`, [links](https://example.org)",
        "In Markdown schreiben: **fett**, - Listen, `Code`, [Links](https://example.org)",
    ),
    ("{count} / {max}", "{count} / {max}"),
    (
        "Shown on the host's card. Ctrl+S saves, Esc closes.",
        "Erscheint auf der Karte des Hosts. Strg+S speichert, Esc schließt.",
    ),
    (
        "The note is longer than {max} characters.",
        "Die Notiz ist länger als {max} Zeichen.",
    ),
    (
        "The host info could not be read: fix inventory.json first.",
        "Die Host-Infos ließen sich nicht lesen: erst inventory.json in Ordnung bringen.",
    ),
    (
        "inventory.json has host info entries Patina cannot use: fix them first, the file is not rewritten.",
        "inventory.json hat Host-Info-Einträge, die Patina nicht nutzen kann: erst in Ordnung bringen, die Datei wird nicht neu geschrieben.",
    ),
    (
        "A note needs a single host name.",
        "Eine Notiz braucht einen einzelnen Hostnamen.",
    ),
    ("Host note saved.", "Host-Notiz gespeichert."),
    (
        "The note could not be saved: {error}",
        "Die Notiz konnte nicht gespeichert werden: {error}",
    ),
    (
        "The host info has the most entries it can hold.",
        "Die Host-Infos haben die größtmögliche Zahl an Einträgen.",
    ),
    (
        "The note is not a usable entry of the host info.",
        "Die Notiz ist kein brauchbarer Eintrag der Host-Infos.",
    ),
];
