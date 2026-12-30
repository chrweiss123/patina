// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 4: context menu entries, host cards, pane badges and
//! shortcuts of plugins). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The rights
    ("Plugin entries", "Plugin-Einträge"),
    (
        "Entries of plugins beside the meter; they show also while the meter is off.",
        "Einträge von Plugins neben der Leistungsanzeige; sie erscheinen auch, wenn die Leistungsanzeige aus ist.",
    ),
    // Menu entries and shortcuts
    ("{plugin}: {entry}", "{plugin}: {entry}"),
    (
        "Taken by “{holder}”: this command has no shortcut.",
        "Belegt durch „{holder}“: Dieser Befehl hat kein Tastenkürzel.",
    ),
    (
        "Already used by a plugin command.",
        "Bereits von einem Plugin-Befehl belegt.",
    ),
    (
        "Invalid shortcut for \"{id}\"; using the default.",
        "Ungültiges Tastenkürzel für „{id}“; der Standard wird verwendet.",
    ),
    // Answers that break the rules
];
