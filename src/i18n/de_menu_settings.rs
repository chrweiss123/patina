// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the context menu's entries, hiding them, the "Advanced" sections and
//! the search of the settings). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Context menu: entries and when they are left out
    ("Plugin commands…", "Plugin-Befehle …"),
    (
        "Exclude from or include in broadcast",
        "Vom Broadcast ausnehmen oder wieder aufnehmen",
    ),
    (
        "Start or stop recording",
        "Aufzeichnung starten oder beenden",
    ),
    ("Only with snippets", "Nur wenn Snippets vorhanden sind"),
    (
        "Only when “Copy as Markdown” is on (Extras)",
        "Nur wenn „Als Markdown kopieren“ an ist (Extras)",
    ),
    ("Only during a broadcast", "Nur während eines Broadcasts"),
    (
        "Only with SSH tunnels set up",
        "Nur mit eingerichteten SSH-Tunneln",
    ),
    (
        "Only while a plugin offers commands",
        "Nur wenn ein Plugin Befehle anbietet",
    ),
    (
        "Only when “Copy without prompts” is on (Extras)",
        "Nur wenn „Ohne Prompt kopieren“ an ist (Extras)",
    ),
    ("Only with rules", "Nur wenn Regeln vorhanden sind"),
    // Palette entries for what only the menu offered
    (
        "Exclude this pane from broadcast",
        "Dieses Pane vom Broadcast ausnehmen",
    ),
    (
        "Include this pane in broadcast",
        "Dieses Pane wieder in den Broadcast aufnehmen",
    ),
    (
        "Command block: copy command and output",
        "Befehlsblock: Befehl und Ausgabe kopieren",
    ),
];
