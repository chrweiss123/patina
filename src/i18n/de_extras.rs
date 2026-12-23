// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the "Extras" page and its features: copying and pasting, hosts and
//! groups). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Extras", "Extras"),
    ("Copy and paste", "Kopieren und Einfügen"),
    ("Hosts and groups", "Hosts und Gruppen"),
    // Copy and paste
    ("Copy as Markdown", "Als Markdown kopieren"),
    (
        "Adds “Copy as Markdown” to the menus and the palette: the selection or a command block as a Markdown code block.",
        "Ergänzt „Als Markdown kopieren“ in den Menüs und der Palette: die Markierung oder ein Befehlsblock als Markdown-Codeblock.",
    ),
    ("Copy selection as Markdown", "Markierung als Markdown kopieren"),
    ("Copy without prompts", "Ohne Prompt kopieren"),
    (
        "Copying across command blocks leaves out the prompts and the spaces at line ends; adds “Copy command and output” to the block menu. Needs the shell integration.",
        "Beim Kopieren über Befehlsblöcke fallen Prompts und Leerzeichen am Zeilenende weg; das Blockmenü bekommt „Befehl und Ausgabe kopieren“. Braucht die Shell-Integration.",
    ),
    ("Copy command and output", "Befehl und Ausgabe kopieren"),
    ("Clean up pasted text", "Eingefügten Text bereinigen"),
    (
        "Typographic quotes, dashes, special spaces and invisible characters become plain ones before pasting; a short hint says how many.",
        "Typografische Anführungszeichen, Gedankenstriche, besondere Leerzeichen und unsichtbare Zeichen werden vor dem Einfügen zu normalen Zeichen; ein kurzer Hinweis nennt die Anzahl.",
    ),
    ("1 character replaced while pasting", "1 Zeichen beim Einfügen ersetzt"),
    ("{n} characters replaced while pasting", "{n} Zeichen beim Einfügen ersetzt"),
    ("PuTTY mode", "PuTTY-Modus"),
    (
        "Selecting copies to the clipboard at once, a right click pastes, Shift+right click opens the menu. Includes copy on select.",
        "Markieren kopiert sofort in die Zwischenablage, Rechtsklick fügt ein, Umschalt+Rechtsklick öffnet das Menü. Schließt „Beim Markieren kopieren“ ein.",
    ),
    // Hosts and groups
    ("Copy host names of a group", "Hostnamen einer Gruppe kopieren"),
    (
        "Adds “Copy host names” to the menu of a group's tabs: one per line, without the panes left out of the broadcast.",
        "Ergänzt „Hostnamen kopieren“ im Menü der Tabs einer Gruppe: einer pro Zeile, ohne die vom Broadcast ausgenommenen Panes.",
    ),
    ("Copy host names", "Hostnamen kopieren"),
    ("Host names copied: {n}", "{n} Hostnamen kopiert"),
    ("Host name copied", "1 Hostname kopiert"),
    ("No host names to copy", "Keine Hostnamen zum Kopieren"),
    ("Ctrl+click on host names", "Strg+Klick auf Hostnamen"),
    (
        "Ctrl+click on a host name or IP address in the output opens the quick connect with it filled in; it never connects by itself. Links come first.",
        "Strg+Klick auf einen Hostnamen oder eine IP-Adresse in der Ausgabe öffnet die Schnellwahl damit ausgefüllt; verbunden wird nie von selbst. Links haben Vorrang.",
    ),
    ("Ctrl+click: quick connect", "Strg+Klick: Schnellwahl"),
    ("Word boundaries for double click", "Wortgrenzen beim Doppelklick"),
    ("Standard", "Standard"),
    ("Custom", "Eigene"),
    (
        "A double click selects a word up to spaces, quotes, brackets, : and |.",
        "Ein Doppelklick markiert ein Wort bis zu Leerzeichen, Anführungszeichen, Klammern, : und |.",
    ),
    (
        "Selects host names with - and . completely; stops at @, :, / and =.",
        "Markiert Hostnamen mit - und . vollständig; hält an @, :, / und =.",
    ),
    (
        "A double click selects up to the characters below.",
        "Ein Doppelklick markiert bis zu den Zeichen darunter.",
    ),
    ("Characters that end a word", "Zeichen, die ein Wort beenden"),
    (
        "Space and tab always end a word.",
        "Leerzeichen und Tab beenden ein Wort immer.",
    ),
    ("At most {count} visible characters.", "Höchstens {count} sichtbare Zeichen."),
    ("Name tabs after the ssh host", "Tabs nach dem ssh-Host benennen"),
    (
        "A tab without a name of its own shows the host its pane is connected to (checked every few seconds).",
        "Ein Tab ohne eigenen Namen zeigt den Host, mit dem sein Pane verbunden ist (alle paar Sekunden geprüft).",
    ),
    // Stage 13: display and control.
    ("Display and control", "Anzeige und Bedienung"),
    ("Dim inactive panes", "Inaktive Panes abdunkeln"),
    (
        "In a tab with several panes, the text of the panes without the focus is dimmed.",
        "In einem Tab mit mehreren Panes wird der Text der Panes ohne Fokus abgedunkelt.",
    ),
    ("Strength", "Stärke"),
    ("Start time at command blocks", "Startzeit an Befehlsblöcken"),
    (
        "Shows when each command started at the right end of its prompt line, in the time zone below (the same as the performance meter's clock). Needs the shell integration.",
        "Zeigt am rechten Ende der Promptzeile, wann jeder Befehl gestartet ist, in der Zeitzone darunter (wie die Uhr der Leistungsanzeige). Braucht die Shell-Integration.",
    ),
    ("Time zone", "Zeitzone"),
    ("UTC", "UTC"),
    ("Progress in the tab", "Fortschritt im Tab"),
    (
        "Programs that report their progress (OSC 9;4) show it as a thin bar in their tab.",
        "Programme, die ihren Fortschritt melden (OSC 9;4), zeigen ihn als dünnen Balken in ihrem Tab.",
    ),
    ("Visual bell", "Visuelle Glocke"),
    (
        "The bell makes the pane light up briefly (at most once a second) and marks its tab while it is in the background. No sound.",
        "Die Glocke lässt das Pane kurz aufleuchten (höchstens einmal pro Sekunde) und markiert seinen Tab, solange er im Hintergrund ist. Kein Ton.",
    ),
    ("Bell", "Glocke"),
    ("Focus follows the mouse", "Fokus folgt der Maus"),
    (
        "The pane under the pointer gets the keyboard focus after a short pause.",
        "Das Pane unter dem Mauszeiger bekommt nach einer kurzen Pause den Tastaturfokus.",
    ),
    ("Zoom panes with Ctrl+mouse wheel", "Panes mit Strg+Mausrad zoomen"),
    (
        "Changes the text size of the pane under the pointer only; “Reset pane zoom” in the palette goes back.",
        "Ändert nur die Schriftgröße des Panes unter dem Mauszeiger; „Pane-Zoom zurücksetzen“ in der Palette stellt sie zurück.",
    ),
    ("Reset pane zoom", "Pane-Zoom zurücksetzen"),
    ("Pane zoom: {size} pt", "Pane-Zoom: {size} pt"),
    (
        "Ask before closing running programs",
        "Vor dem Schließen laufender Programme fragen",
    ),
    (
        "Closing a pane, tab or window asks first when a program other than the shell still runs there.",
        "Das Schließen von Pane, Tab oder Fenster fragt nach, wenn dort noch ein anderes Programm als die Shell läuft.",
    ),
    (
        "“{program}” is still running in this pane. Close it anyway?",
        "In diesem Pane läuft noch „{program}“. Trotzdem schließen?",
    ),
    (
        "Programs are still running in the tab “{name}”. Close it anyway?",
        "Im Tab „{name}“ laufen noch Programme. Trotzdem schließen?",
    ),
    (
        "Programs are still running in {n} tabs. Close them anyway?",
        "In {n} Tabs laufen noch Programme. Trotzdem schließen?",
    ),
    (
        "Programs are still running in one of these tabs. Close them anyway?",
        "In einem dieser Tabs laufen noch Programme. Trotzdem schließen?",
    ),
    ("{names} and {count} more", "{names} und {count} weitere"),
    (
        "Programs are still running in this window. Close it anyway?",
        "In diesem Fenster laufen noch Programme. Trotzdem schließen?",
    ),
    ("Still running: {programs}", "Läuft noch: {programs}"),
    ("a program", "ein Programm"),
];
