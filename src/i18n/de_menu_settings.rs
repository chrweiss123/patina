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
    ("Not in SSH tunnel consoles", "Nicht in Konsolen von SSH-Tunneln"),
    (
        "Only while a program runs and evidence logs are allowed",
        "Nur während ein Programm läuft und Nachweis-Protokolle erlaubt sind",
    ),
    // Settings → Extras → Context menu
    ("Context menu", "Kontextmenü"),
    (
        "Untick an entry to hide it from the context menu. Hidden entries stay in the command palette and keep their shortcuts. Entries for things that are not set up (SSH tunnels, rules, snippets, plugin commands) are left out automatically.",
        "Ohne Häkchen erscheint ein Eintrag nicht im Kontextmenü. Ausgeblendete Einträge bleiben in der Befehlspalette und behalten ihre Tastenkürzel. Einträge für nicht Eingerichtetes (SSH-Tunnel, Regeln, Snippets, Plugin-Befehle) werden automatisch weggelassen.",
    ),
    ("Pane menu", "Menü im Pane"),
    ("Command block menu", "Menü eines Befehlsblocks"),
    (
        "Always shown, so the menu leads back to the settings.",
        "Immer sichtbar, damit das Menü zurück zu den Einstellungen führt.",
    ),
    ("Show all again", "Alle wieder anzeigen"),
    // "Advanced" blocks of the settings pages
    ("Advanced", "Erweitert"),
    ("· {n} changed", "· {n} geändert"),
    // Searching the settings
    ("Search settings", "Einstellungen durchsuchen"),
    ("Search results", "Suchergebnisse"),
    (
        "No settings match “{query}”.",
        "Keine Einstellung passt zu „{query}“.",
    ),
    ("In each profile", "In jedem Profil"),
    ("In each snippet", "In jedem Snippet"),
    ("In each tunnel", "In jedem Tunnel"),
    ("In the settings", "In den Einstellungen"),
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
