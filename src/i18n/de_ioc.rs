// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the IOC card and its plugin lookup). Key = English text
//! exactly as passed to `tr()`. Names that read the same in German (IPv4, IPv6, Domain, URL,
//! MD5, SHA-1, SHA-256, SHA-512, CSV, JSON) have no entry.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu and palette
    ("Find IOCs", "IOCs suchen"),
    ("Find IOCs in output", "IOCs in der Ausgabe suchen"),
    // Kinds, formats and verdicts
    ("E-mail", "E-Mail"),
    ("Plain list", "Einfache Liste"),
    ("Malicious", "Bösartig"),
    ("Suspicious", "Verdächtig"),
    ("Harmless", "Harmlos"),
    // The card
    // The plugin right
    (
        "Look up indicators of compromise you choose",
        "Von dir gewählte Indicators of Compromise nachschlagen",
    ),
    ("IOC lookup", "IOC-Abfrage"),
    (
        "Only the values you tick in the IOC card, only when you click; the plugin answers with a verdict, a short text and a link per value.",
        "Nur die Werte, die du in der IOC-Karte anhakst, und nur auf deinen Klick; das Plugin antwortet je Wert mit einer Einschätzung, einem kurzen Text und einem Link.",
    ),
    // Why a plugin's answer was refused
    (
        "the enrichment is not in the format of the plugin API",
        "die Anreicherung entspricht nicht dem Format der Plugin-API",
    ),
    (
        "the enrichment names more values than were sent",
        "die Anreicherung nennt mehr Werte als gesendet wurden",
    ),
    (
        "the enrichment names a value that was not sent",
        "die Anreicherung nennt einen Wert, der nicht gesendet wurde",
    ),
    (
        "the enrichment has an unknown verdict",
        "die Anreicherung hat eine unbekannte Einschätzung",
    ),
    (
        "the enrichment has a link that is not allowed",
        "die Anreicherung hat einen Link, der nicht erlaubt ist",
    ),
];
