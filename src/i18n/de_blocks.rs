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
        "Marks prompts and commands in new bash, zsh and fish panes (separators, red mark for failed commands, header with time, duration and exit code; jump with Ctrl+Shift+Up/Down, to failed commands with Shift+Alt+Up/Down). Only plain local shells are set up; applies to new panes.",
        "Markiert Prompts und Befehle in neuen bash-, zsh- und fish-Panes (Trennlinien, rote Markierung für fehlgeschlagene Befehle, Kopfzeile mit Zeit, Dauer und Exit-Code; Sprung mit Strg+Umschalt+Hoch/Runter, zu fehlgeschlagenen Befehlen mit Umschalt+Alt+Hoch/Runter). Nur einfache lokale Shells werden eingerichtet; gilt für neue Panes.",
    ),
    ("Notifications", "Benachrichtigungen"),
    ("Notify when long commands finish", "Bei langen Befehlen benachrichtigen"),
    ("Only for commands that ran at least", "Nur für Befehle, die mindestens so lange liefen"),
    ("Command finished", "Befehl beendet"),
    ("Command failed (exit {code})", "Befehl fehlgeschlagen (Exit {code})"),
    // Paket 12: block header, failed jumps
    ("Previous failed command", "Vorheriger fehlgeschlagener Befehl"),
    ("Next failed command", "Nächster fehlgeschlagener Befehl"),
    ("exit {code}", "Exit {code}"),
    ("estimated", "geschätzt"),
    // Paket 12: block actions
    ("Save output to a file", "Ausgabe in Datei speichern"),
    ("Run again", "Erneut ausführen"),
    ("Clear the command line first.", "Leere zuerst die Befehlszeile."),
];
