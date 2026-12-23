// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (several windows). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("New window", "Neues Fenster"),
    ("Move to new window", "In neues Fenster verschieben"),
    ("Move to window {number}", "In Fenster {number} verschieben"),
    ("Move tab to new window", "Tab in neues Fenster verschieben"),
    (
        "The tab left its host group.",
        "Der Tab gehört nicht mehr zu seiner Gruppe.",
    ),
    (
        "There are already {count} windows.",
        "Es sind schon {count} Fenster offen.",
    ),
    ("{count} windows", "{count} Fenster"),
    (
        "window numbers out of order",
        "Fensternummern nicht der Reihe nach",
    ),
    (
        "Save all windows as layout…",
        "Alle Fenster als Layout speichern…",
    ),
    ("Windows", "Fenster"),
];
