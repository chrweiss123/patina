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
    ("1 window", "1 Fenster"),
    (
        "window numbers out of order",
        "Fensternummern nicht der Reihe nach",
    ),
    (
        "Save all windows as layout…",
        "Alle Fenster als Layout speichern …",
    ),
    ("Windows", "Fenster"),
    (
        "There are already {count} panes, the most possible here.",
        "Es sind schon {count} Panes offen, mehr sind hier nicht möglich.",
    ),
    (
        "A new shell could not be started ({reason}).",
        "Eine neue Shell konnte nicht gestartet werden ({reason}).",
    ),
    (
        "Not every pane of the last session could start; the session file was copied to {path} first.",
        "Nicht alle Panes der letzten Sitzung konnten starten; die Sitzungsdatei wurde vorher nach {path} kopiert.",
    ),
    (
        "Not every pane of the last session could start, and the session file could not be copied to {path}. It is not changed while Patina runs.",
        "Nicht alle Panes der letzten Sitzung konnten starten, und die Sitzungsdatei konnte nicht nach {path} kopiert werden. Sie wird nicht geändert, solange Patina läuft.",
    ),
];
