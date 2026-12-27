// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (snippets). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu, palette, shortcut
    ("Snippets…", "Snippets …"),
    ("Snippet", "Snippet"),
    ("Snippets", "Snippets"),
    // Names and texts
    ("New snippet", "Neues Snippet"),
    ("Another snippet already has this name.", "Ein anderes Snippet hat schon diesen Namen."),
    ("The text must not be empty.", "Der Text darf nicht leer sein."),
    ("The text is too long (at most 8 KB).", "Der Text ist zu lang (höchstens 8 KB)."),
    ("Too many different placeholders (at most 12).", "Zu viele verschiedene Platzhalter (höchstens 12)."),
    (
        "The snippets file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Snippet-Datei wurde auf der Platte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    // Problems in the file
    ("name missing, empty or too long", "Name fehlt, ist leer oder zu lang"),
    ("name used twice", "Name doppelt vergeben"),
    (
        "text missing, empty, too long or with control characters",
        "Text fehlt, ist leer, zu lang oder enthält Steuerzeichen",
    ),
    ("too many placeholders", "zu viele Platzhalter"),
    ("a value of the wrong kind", "ein Wert der falschen Art"),
    (
        "The snippets file has lines that were not understood; they are ignored ({count}).",
        "Die Snippet-Datei enthält Zeilen, die nicht verstanden wurden; sie werden ignoriert ({count}).",
    ),
    (
        "The snippets file has unknown sections or settings; they are ignored ({count}).",
        "Die Snippet-Datei enthält unbekannte Abschnitte oder Einstellungen; sie werden ignoriert ({count}).",
    ),
    (
        "Snippets ignored because of problems in the snippets file: {count} ({reasons}).",
        "Snippets wegen Problemen in der Snippet-Datei ignoriert: {count} ({reasons}).",
    ),
    (
        "There are more than {count} snippets; the rest is ignored.",
        "Es gibt mehr als {count} Snippets; der Rest wird ignoriert.",
    ),
    ("The snippets file could not be read: {error}", "Die Snippet-Datei konnte nicht gelesen werden: {error}"),
    ("The snippets file is too large and was ignored.", "Die Snippet-Datei ist zu groß und wurde ignoriert."),
    (
        "The snippets file is not valid UTF-8 text and was ignored.",
        "Die Snippet-Datei ist kein gültiger UTF-8-Text und wurde ignoriert.",
    ),
    (
        "The snippets file could not be understood; the snippets stay as they are.",
        "Die Snippet-Datei konnte nicht verstanden werden; die Snippets bleiben unverändert.",
    ),
    (
        "The snippets file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Snippet-Datei enthielt Inhalt, den Patina nicht übernehmen konnte; die bisherige Fassung wurde als {path} gesichert.",
    ),
    (
        "The snippets file is full: 1 snippet was not saved. Delete some large snippets.",
        "Die Snippet-Datei ist voll: 1 Snippet wurde nicht gespeichert. Lösche einige große Snippets.",
    ),
    (
        "The snippets file is full: {count} snippets were not saved. Delete some large snippets.",
        "Die Snippet-Datei ist voll: {count} Snippets wurden nicht gespeichert. Lösche einige große Snippets.",
    ),
    ("Snippets could not be saved: {error}", "Snippets konnten nicht gespeichert werden: {error}"),
    (
        "Snippets were not saved: the snippets file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Snippets wurden nicht gespeichert: Die Snippet-Datei enthält Inhalt, den Patina nicht übernehmen kann, und {path} enthält schon eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    // The card
    (
        "Fill in the values; they replace the {{…}} placeholders.",
        "Trage die Werte ein; sie ersetzen die Platzhalter {{…}}.",
    ),
    ("Preview", "Vorschau"),
    ("Enter is sent after the text.", "Nach dem Text wird die Eingabetaste gesendet."),
    (
        "The text has several lines; ↵ marks a line break.",
        "Der Text hat mehrere Zeilen; ↵ markiert einen Zeilenumbruch.",
    ),
    ("Enter inserts, Esc cancels.", "Eingabe fügt ein, Esc bricht ab."),
    ("Insert", "Einfügen"),
    ("Insert and run", "Einfügen und ausführen"),
    (
        "Line breaks and control characters were removed.",
        "Zeilenumbrüche und Steuerzeichen wurden entfernt.",
    ),
    // The settings page
    ("No snippets yet. “New snippet” adds one.", "Noch keine Snippets. „Neues Snippet“ legt eines an."),
    ("Delete this snippet?", "Dieses Snippet löschen?"),
    ("Move up", "Nach oben"),
    ("Move down", "Nach unten"),
    (
        "Snippets are inserted from the command palette (Ctrl+Shift+P) or the context menu; they go through the same checks as pasted text.",
        "Snippets werden über die Befehlspalette (Strg+Umschalt+P) oder das Kontextmenü eingefügt; sie durchlaufen dieselben Prüfungen wie eingefügter Text.",
    ),
    (
        "Do not put secrets (passwords, tokens) into snippets — they are stored in plain text in snippets.toml.",
        "Keine Geheimnisse (Passwörter, Token) in Snippets eintragen — sie liegen als Klartext in snippets.toml.",
    ),
    ("Shown in the palette. Must be different from the other names.", "Wird in der Palette angezeigt. Muss sich von den anderen Namen unterscheiden."),
    ("e.g. Disk usage", "z. B. Speicherplatz"),
    ("Description", "Beschreibung"),
    ("Optional. Shown under the name in the palette.", "Optional. Wird in der Palette unter dem Namen angezeigt."),
    ("optional", "optional"),
    ("Text", "Text"),
    (
        "Use {{name}} for a value that is asked for before inserting. The text may have several lines.",
        "Mit {{name}} wird vor dem Einfügen nach einem Wert gefragt. Der Text darf mehrere Zeilen haben.",
    ),
    ("The text is applied once it is valid.", "Der Text wird übernommen, sobald er gültig ist."),
    ("No placeholders.", "Keine Platzhalter."),
    ("Placeholders: {names}", "Platzhalter: {names}"),
    ("Send Enter", "Eingabetaste senden"),
    (
        "Press Enter after the text, so the command runs at once. Live hosts still ask first for dangerous commands.",
        "Nach dem Text die Eingabetaste drücken, sodass der Befehl sofort läuft. Live-Hosts fragen bei gefährlichen Befehlen weiterhin zuerst.",
    ),
    ("Snippet “{name}”", "Snippet „{name}“"),
    ("Close the search bar or the name field first.", "Schließe zuerst die Suchleiste oder das Namensfeld."),
    // Where a snippet is offered (its scope)
    ("Show hidden snippets ({count})", "Ausgeblendete Snippets anzeigen ({count})"),
    ("Hide snippets for other panes", "Snippets für andere Panes ausblenden"),
    ("Snippets for other hosts, dimmed", "Snippets für andere Hosts, gedimmt"),
    ("Only for {scope}", "Nur für {scope}"),
    ("Only for {scope} · does not fit {panes}", "Nur für {scope} · passt nicht zu {panes}"),
    ("list {name}", "Liste {name}"),
    ("profile {name}", "Profil {name}"),
    ("local panes", "lokale Panes"),
    ("local", "lokal"),
    (
        "“{name}” is meant for other panes. Insert anyway?",
        "„{name}“ ist für andere Panes gedacht. Trotzdem einfügen?",
    ),
    (
        "“{name}” does not fit {count} of the {total} panes. Insert anyway?",
        "„{name}“ passt zu {count} der {total} Panes nicht. Trotzdem einfügen?",
    ),
    ("The snippet is for {scope}.", "Das Snippet ist für {scope}."),
    ("Insert anyway", "Trotzdem einfügen"),
    ("Show in", "Anzeigen in"),
    (
        "Leave everything empty to offer the snippet everywhere. A pane fits if it matches any of these.",
        "Lass alles leer, damit das Snippet überall angeboten wird. Ein Pane passt, wenn es auf eins davon zutrifft.",
    ),
    ("Host names", "Hostnamen"),
    (
        "Patterns with * and ?, separated by commas, e.g. web-*, db?.example.com",
        "Muster mit * und ?, durch Kommas getrennt, z. B. web-*, db?.example.com",
    ),
    ("Host lists or groups", "Hostlisten oder Gruppen"),
    (
        "Names separated by commas: panes whose host is in the list, and tabs of a group with this name.",
        "Namen durch Kommas getrennt: Panes, deren Host in der Liste steht, und Tabs einer Gruppe mit diesem Namen.",
    ),
    ("Profile names separated by commas.", "Profilnamen durch Kommas getrennt."),
    ("Local panes", "Lokale Panes"),
    (
        "Panes without a remote host (no ssh/tsh connection; the prompt shows this computer).",
        "Panes ohne entfernten Host (keine ssh/tsh-Verbindung; der Prompt zeigt diesen Rechner).",
    ),
    ("Matches the current pane ({pane}): yes", "Passt auf das aktuelle Pane ({pane}): ja"),
    ("Matches the current pane ({pane}): no", "Passt auf das aktuelle Pane ({pane}): nein"),
    ("Offered in every pane.", "Wird in jedem Pane angeboten."),
    ("Unknown names: {names}", "Unbekannte Namen: {names}"),
    (
        "No saved host list with these names (a group may still fit): {names}",
        "Keine gespeicherte Hostliste mit diesen Namen (eine Gruppe kann trotzdem passen): {names}",
    ),
    (
        "A host pattern must not contain spaces or control characters.",
        "Ein Hostmuster darf keine Leerzeichen oder Steuerzeichen enthalten.",
    ),
    ("At most 32 entries.", "Höchstens 32 Einträge."),
    ("A name is empty or too long.", "Ein Name ist leer oder zu lang."),
    ("scope with invalid or too many entries", "Geltungsbereich mit ungültigen oder zu vielen Einträgen"),
    (
        "The snippet was not inserted: its pane no longer has the focus.",
        "Das Snippet wurde nicht eingefügt: sein Pane hat nicht mehr den Fokus.",
    ),
];
