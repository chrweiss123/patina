// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (command blocks and shell integration). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Previous prompt", "Vorheriger Prompt"),
    ("Next prompt", "Nächster Prompt"),
    ("Copy command", "Befehl kopieren"),
    ("Copy output", "Ausgabe kopieren"),
    ("Select output", "Ausgabe auswählen"),
    (
        "The output is larger than 10 MB; only the first 10 MB were copied.",
        "Die Ausgabe ist größer als 10 MB; nur die ersten 10 MB wurden kopiert.",
    ),
    ("Shell", "Shell"),
    ("Shell integration", "Shell-Integration"),
    (
        "Marks prompts and commands in new bash, zsh and fish panes (separators, exit marker, duration; jump with Ctrl+Shift+Up/Down). Only plain local shells are set up; applies to new panes.",
        "Markiert Prompts und Befehle in neuen bash-, zsh- und fish-Panes (Trennlinien, Exit-Markierung, Dauer; Sprung mit Strg+Umschalt+Hoch/Runter). Nur einfache lokale Shells werden eingerichtet; gilt für neue Panes.",
    ),
    ("Notifications", "Benachrichtigungen"),
    ("Notify when long commands finish", "Bei langen Befehlen benachrichtigen"),
    (
        "Shows a desktop notification when a command ends while its pane is out of sight or the window is in the background. Sent: program name, exit code and duration, nothing else. Needs the shell integration and notify-send.",
        "Zeigt eine Desktop-Benachrichtigung, wenn ein Befehl endet, während sein Pane verdeckt oder das Fenster im Hintergrund ist. Gesendet werden nur Programmname, Exit-Code und Dauer. Braucht die Shell-Integration und notify-send.",
    ),
    ("Only for commands that ran at least", "Nur für Befehle, die mindestens so lange liefen"),
    ("Command finished", "Befehl beendet"),
    ("Command failed (exit {code})", "Befehl fehlgeschlagen (Exit {code})"),
];
