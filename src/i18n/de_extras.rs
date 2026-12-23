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
];
