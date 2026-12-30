// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the IOC menu entries). Key = English text
//! exactly as passed to `tr()`. Names that read the same in German (IPv4, IPv6, Domain, URL,
//! MD5, SHA-1, SHA-256, SHA-512, CSV, JSON) have no entry.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu and palette
    ("Find IOCs", "IOCs suchen"),
    ("Find IOCs in output", "IOCs in der Ausgabe suchen"),
    // Kinds and formats
    ("E-mail", "E-Mail"),
    ("Plain list", "Einfache Liste"),
    (
        "Look up indicators of compromise you choose",
        "Von dir gewählte Indicators of Compromise nachschlagen",
    ),
];
