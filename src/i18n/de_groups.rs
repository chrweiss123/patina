// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (group actions, failed connections, host notes). Key = English text
//! exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel" (de_broadcast).

pub const ENTRIES: &[(&str, &str)] = &[
    // Group actions (tab menu, palette).
    ("Reconnect all", "Alle neu verbinden"),
    (
        "Reconnect ended connections",
        "Beendete Verbindungen neu verbinden",
    ),
    ("Disconnect all", "Alle trennen"),
    // The question before running connections end.
    (
        "Disconnect the running connection?",
        "Die laufende Verbindung trennen?",
    ),
    (
        "Disconnect {n} running connections?",
        "{n} laufende Verbindungen trennen?",
    ),
    (
        "Reconnect the running connection?",
        "Die laufende Verbindung neu aufbauen?",
    ),
    (
        "Reconnect {n} running connections?",
        "{n} laufende Verbindungen neu aufbauen?",
    ),
    ("It is a live host.", "Es ist ein Live-Host."),
    (
        "One of them is a live host.",
        "Einer davon ist ein Live-Host.",
    ),
    ("{n} of them are live hosts.", "{n} davon sind Live-Hosts."),
    (
        "Programs running there are ended.",
        "Dort laufende Programme werden beendet.",
    ),
    ("Disconnect", "Trennen"),
    ("Reconnect", "Neu verbinden"),
];
