// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (group actions, failed connections, host notes). Key = English text
//! exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel" (de_broadcast),
//! "Close" (de_core), "close" (de_palette).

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
    // The overview of failed connections.
    ("Failed connections…", "Fehlgeschlagene Verbindungen …"),
    ("Failed connections", "Fehlgeschlagene Verbindungen"),
    (
        "Failed connections – {group}",
        "Fehlgeschlagene Verbindungen – {group}",
    ),
    ("Show all groups", "Alle Gruppen zeigen"),
    (
        "Kept while Patina runs, never saved.",
        "Bleibt, solange Patina läuft, und wird nie gespeichert.",
    ),
    (
        "No failed connections.",
        "Keine fehlgeschlagenen Verbindungen.",
    ),
    ("exit code {code}", "Exit-Code {code}"),
    ("ended by a signal", "durch ein Signal beendet"),
    ("could not start: {error}", "konnte nicht starten: {error}"),
    ("Go to pane", "Zum Pane"),
    ("Connected again", "Wieder verbunden"),
    ("Pane closed", "Pane geschlossen"),
    ("Reconnect all ended", "Alle beendeten neu verbinden"),
    ("Clear the list", "Liste leeren"),
];
