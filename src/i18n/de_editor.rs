// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the input editor: the field under the terminal, its suggestions, the
//! input history and its settings). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Switching it on and off
    ("Toggle input editor", "Eingabe-Editor ein/aus"),
    ("Turn on the input editor", "Eingabe-Editor einschalten"),
    ("Turn off the input editor", "Eingabe-Editor ausschalten"),
    (
        "Turn the input editor on or off",
        "Eingabe-Editor ein- oder ausschalten",
    ),
    // Settings
    ("Input editor", "Eingabe-Editor"),
    (
        "Use the input editor in new panes",
        "Eingabe-Editor in neuen Panes verwenden",
    ),
    (
        "A text field under the terminal for the command line: mouse, selection, several lines (Shift+Enter), suggestions. Active only while the shell waits at a recognised prompt, never in full-screen programs or at password prompts. {key} switches it per pane.",
        "Ein Textfeld unter dem Terminal für die Befehlszeile: Maus, Auswahl, mehrere Zeilen (Umschalt+Eingabe), Vorschläge. Nur aktiv, solange die Shell an einem erkannten Prompt wartet, nie in Vollbildprogrammen oder bei Passwortabfragen. {key} schaltet ihn je Pane um.",
    ),
    ("Show suggestions while typing", "Vorschläge beim Tippen zeigen"),
    (
        "The newest matching command of this host, or a snippet, appears grey after the cursor; Tab or → takes it. Ctrl+R lists all suggestions.",
        "Der neueste passende Befehl dieses Hosts oder ein Snippet erscheint grau hinter dem Cursor; Tab oder → übernimmt ihn. Strg+R listet alle Vorschläge.",
    ),
    ("Input history", "Eingabeverlauf"),
    ("Kept on disk", "Auf der Festplatte"),
    ("This session only", "Nur diese Sitzung"),
    (
        "Commands sent with the editor, per host, for ↑/↓ and suggestions. On disk in input-history.json in Patina's state folder, readable only by you. Never kept: input at password prompts and lines that start with a space.",
        "Mit dem Editor gesendete Befehle je Host, für ↑/↓ und Vorschläge. Auf der Festplatte in input-history.json im Statusordner von Patina, nur für dich lesbar. Nie gespeichert: Eingaben bei Passwortabfragen und Zeilen, die mit einem Leerzeichen beginnen.",
    ),
    ("Commands kept per host", "Befehle je Host"),
    ("Delete the history of a host", "Verlauf eines Hosts löschen"),
    ("This computer", "Dieser Rechner"),
    ("{host} · {count} commands", "{host} · {count} Befehle"),
    ("{host} · 1 command", "{host} · 1 Befehl"),
    ("Delete all", "Alle löschen"),
    (
        "Delete the input history of {host}?",
        "Eingabeverlauf von {host} löschen?",
    ),
    (
        "Delete the whole input history?",
        "Gesamten Eingabeverlauf löschen?",
    ),
    ("No input history yet.", "Noch kein Eingabeverlauf."),
    (
        "A history file from before is still on disk.",
        "Eine Verlaufsdatei von früher liegt noch auf der Festplatte.",
    ),
    (
        "The system policy keeps the input history off the disk.",
        "Die Systemrichtlinie hält den Eingabeverlauf von der Festplatte fern.",
    ),
    (
        "The system policy switched the input history off.",
        "Die Systemrichtlinie hat den Eingabeverlauf ausgeschaltet.",
    ),
    ("Only for this session", "Nur für diese Sitzung"),
    // The field and its states
    (
        "Command – Enter sends, Shift+Enter new line",
        "Befehl – Eingabe sendet, Umschalt+Eingabe neue Zeile",
    ),
    (
        "Waiting for the shell prompt – keys go to the program.",
        "Wartet auf den Prompt der Shell – Tasten gehen an das Programm.",
    ),
    (
        "Password prompt – keys go straight to the program and are not kept.",
        "Passwortabfrage – Tasten gehen direkt an das Programm und werden nicht gespeichert.",
    ),
    (
        "Normal input – Esc returns to the editor.",
        "Normale Eingabe – Esc kehrt zum Editor zurück.",
    ),
    (
        "The shell's command line has text – keys go to the shell until it is sent or cleared.",
        "Die Befehlszeile der Shell enthält Text – Tasten gehen an die Shell, bis er gesendet oder gelöscht ist.",
    ),
    // Hints in the bar
    ("Live: asks before “{rule}”", "Live: fragt vor „{rule}“"),
    (
        "Sending this runs “{rule}” on the live host {host}; Patina asks first.",
        "Beim Senden läuft „{rule}“ auf dem Live-Host {host}; Patina fragt vorher.",
    ),
    (
        "Sending this runs “{rule}” on {count} live hosts; Patina asks first.",
        "Beim Senden läuft „{rule}“ auf {count} Live-Hosts; Patina fragt vorher.",
    ),
    ("Unclosed quote", "Offenes Anführungszeichen"),
    ("Unclosed bracket", "Offene Klammer"),
    // Suggestions
    ("No matching suggestion.", "Kein passender Vorschlag."),
    (
        "Enter or Tab takes it, Esc closes.",
        "Eingabe oder Tab übernimmt, Esc schließt.",
    ),
    // Several panes
    ("Send 1 line to {panes} panes?", "1 Zeile an {panes} Panes senden?"),
    (
        "Send {lines} lines to {panes} panes?",
        "{lines} Zeilen an {panes} Panes senden?",
    ),
    // The keys in the shortcut overview
    ("In the input editor", "Im Eingabe-Editor"),
    ("Send the command", "Befehl senden"),
    ("New line", "Neue Zeile"),
    (
        "Take the suggestion; without one: complete in the shell",
        "Vorschlag übernehmen; ohne Vorschlag: in der Shell vervollständigen",
    ),
    ("Take the suggestion", "Vorschlag übernehmen"),
    ("List of suggestions", "Liste der Vorschläge"),
    (
        "Previous or next command of this host",
        "Vorheriger oder nächster Befehl dieses Hosts",
    ),
    (
        "Clear the editor (empty: to the program)",
        "Editor leeren (leer: an das Programm)",
    ),
    ("Normal input for a moment", "Kurz normale Eingabe"),
    // Palette and notices
    (
        "Delete the input history of this host",
        "Eingabeverlauf dieses Hosts löschen",
    ),
    (
        "The input history could not be read; it starts empty: {error}",
        "Der Eingabeverlauf konnte nicht gelesen werden; er beginnt leer: {error}",
    ),
    (
        "The input history could not be saved: {error}",
        "Der Eingabeverlauf konnte nicht gespeichert werden: {error}",
    ),
    (
        "The input history file could not be deleted: {error}",
        "Die Datei des Eingabeverlaufs konnte nicht gelöscht werden: {error}",
    ),
];
