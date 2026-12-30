// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the IOC card and its plugin lookup). Key = English text
//! exactly as passed to `tr()`. Names that read the same in German (IPv4, IPv6, Domain, URL,
//! MD5, SHA-1, SHA-256, SHA-512, CSV, JSON) have no entry.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu and palette
    ("Find IOCs", "IOCs suchen"),
    ("Find IOCs in output", "IOCs in der Ausgabe suchen"),
    (
        "Command block: find IOCs in output",
        "Befehlsblock: IOCs in der Ausgabe suchen",
    ),
    // Kinds, formats and verdicts
    ("E-mail", "E-Mail"),
    ("Plain list", "Einfache Liste"),
    ("1 value", "1 Wert"),
    ("{count} values", "{count} Werte"),
    // The card
    ("Indicators of compromise", "Indicators of Compromise"),
    ("Scrollback", "Verlauf"),
    ("Command output", "Befehlsausgabe"),
    ("Looking for IOCs…", "Suche nach IOCs …"),
    (
        "No IP addresses, domains, URLs, e-mail addresses or hashes found.",
        "Keine IP-Adressen, Domains, URLs, E-Mail-Adressen oder Hashes gefunden.",
    ),
    ("All ({count})", "Alle ({count})"),
    ("Defanged", "Entschärft"),
    ("{ticked} ticked", "{ticked} angehakt"),
    ("Tick all shown", "Alle gezeigten anhaken"),
    ("Untick all", "Alle Haken entfernen"),
    (
        "The first {drawn} of {count} values are shown; copies and saves cover all of them.",
        "Die ersten {drawn} von {count} Werten werden gezeigt; Kopieren und Speichern umfassen alle.",
    ),
    (
        "The text was too long or held too many values; only a part was searched.",
        "Der Text war zu lang oder enthielt zu viele Werte; nur ein Teil wurde durchsucht.",
    ),
    ("File (~/iocs.csv)", "Datei (~/iocs.csv)"),
    ("Copied {values}.", "{values} kopiert."),
    ("Saved as {file}.", "Gespeichert als {file}."),
    // The plugin right
    (
        "Look up indicators of compromise you choose",
        "Von dir gewählte Indicators of Compromise nachschlagen",
    ),
    // Why a plugin's answer was refused
];
