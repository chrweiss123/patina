// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host cockpit). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Check", "Connect",
//! "Hosts", "Loading hosts…", "Read again", "Save", "1 host" and "{count} hosts".

pub const ENTRIES: &[(&str, &str)] = &[
    ("Show or hide the host cockpit", "Host-Cockpit ein- oder ausblenden"),
    ("Search hosts and #tags", "Hosts und #Tags suchen"),
    (
        "↑↓ choose · Enter connect · F2 tags · F3 check · Esc terminal",
        "↑↓ wählen · Enter verbinden · F2 Tags · F3 prüfen · Esc Terminal",
    ),
    (
        "No hosts. Add host lists in Settings → Hosts & Broadcast, or hosts to ~/.ssh/config.",
        "Keine Hosts. Lege Hostlisten unter Einstellungen → Hosts & Broadcast an oder trage Hosts in ~/.ssh/config ein.",
    ),
    ("No host matches the search.", "Kein Host passt zur Suche."),
    (
        "Only the first {count} hosts are shown; search to find the others.",
        "Nur die ersten {count} Hosts werden gezeigt; suche, um die anderen zu finden.",
    ),
    ("checking…", "wird geprüft …"),
    ("reachable · {ms} ms", "erreichbar · {ms} ms"),
    ("unreachable", "nicht erreichbar"),
    ("not checked", "nicht geprüft"),
    ("Tags…", "Tags …"),
    ("Tags, separated by spaces", "Tags, durch Leerzeichen getrennt"),
    (
        "{file}: 1 line could not be read.",
        "{file}: 1 Zeile konnte nicht gelesen werden.",
    ),
    (
        "{file}: {count} lines could not be read.",
        "{file}: {count} Zeilen konnten nicht gelesen werden.",
    ),
    (
        "{file} has lines Patina cannot read; correct or remove them first.",
        "{file} enthält Zeilen, die Patina nicht lesen kann; korrigiere oder entferne sie zuerst.",
    ),
    (
        "At most {count} hosts can have tags.",
        "Höchstens {count} Hosts können Tags haben.",
    ),
    (
        "Teleport hosts are reached through the proxy only.",
        "Teleport-Hosts sind nur über den Proxy erreichbar.",
    ),
    ("Not a valid host name.", "Kein gültiger Hostname."),
    (
        "ssh reaches this host through a jump host or a proxy.",
        "ssh erreicht diesen Host über einen Jump-Host oder einen Proxy.",
    ),
    ("The name has no address.", "Der Name hat keine Adresse."),
];
