// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the broadcast menu, choosing panes for a broadcast, broadcast across
//! windows). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Broadcast menu", "Broadcast-Menü"),
    ("To all panes in this tab", "An alle Panes im Tab"),
    ("To all panes of the group", "An alle Panes der Gruppe"),
    (
        "Broadcast to {n} of {total} panes",
        "Broadcast an {n} von {total} Panes",
    ),
    ("Window {n} · {tab}", "Fenster {n} · {tab}"),
    ("Dropdown · {tab}", "Dropdown · {tab}"),
    ("Stop broadcast", "Broadcast beenden"),
    (
        "Broadcast to all panes in this tab",
        "Broadcast an alle Panes im Tab",
    ),
    (
        "Broadcast to all panes of the group",
        "Broadcast an alle Panes der Gruppe",
    ),
    // Choosing panes
    ("Choose panes…", "Panes auswählen …"),
    ("Add more panes…", "Weitere hinzufügen …"),
    ("Broadcast: choose panes…", "Broadcast: Panes auswählen …"),
    ("Broadcast: copy host names", "Broadcast: Hostnamen kopieren"),
    (
        "Choose panes for broadcast",
        "Panes für Broadcast auswählen",
    ),
    (
        "Filter by host or pane name, e.g. *-live-*, dns-*",
        "Nach Host oder Pane-Name filtern, z. B. *-live-*, dns-*",
    ),
    (
        "Some patterns are ignored (at most 32, no control characters).",
        "Einige Muster werden ignoriert (höchstens 32, keine Steuerzeichen).",
    ),
    ("All panes", "Alle Panes"),
    ("Only live", "Nur Live"),
    ("Without live", "Ohne Live"),
    ("All", "Alle"),
    ("None", "Keine"),
    ("Invert", "Umkehren"),
    ("No pane matches the filter.", "Kein Pane passt zum Filter."),
    ("{n} of {total} selected", "{n} von {total} ausgewählt"),
    ("Start broadcast", "Broadcast starten"),
    ("Apply", "Übernehmen"),
    // Click mode
    ("Click panes in the window…", "Panes im Fenster anklicken …"),
    ("Click panes…", "Panes anklicken …"),
    ("Broadcast: click panes…", "Broadcast: Panes anklicken …"),
    ("Click in window", "Im Fenster anklicken"),
    ("Selected", "Ausgewählt"),
    ("Click to select", "Zum Auswählen klicken"),
    (
        "Click panes to choose them for broadcast",
        "Klicke Panes an, um sie für den Broadcast auszuwählen",
    ),
    (
        "Enter applies · Esc cancels",
        "Enter übernimmt · Esc bricht ab",
    ),
    // Across tabs and windows
    ("{count} live", "{count} Live"),
    (
        "A question about these panes is open in another window.",
        "In einem anderen Fenster ist eine Frage zu diesen Panes offen.",
    ),
    // Saved selections
    ("Save selection…", "Auswahl speichern …"),
    ("Saved selections", "Gespeicherte Auswahlen"),
    ("{count} more in the palette", "{count} weitere in der Palette"),
    ("Manage selections…", "Auswahlen verwalten …"),
    ("No open pane", "Kein offenes Pane"),
    ("1 open pane", "1 offenes Pane"),
    ("{count} open panes", "{count} offene Panes"),
    (
        "No open pane matches “{name}”.",
        "Kein offenes Pane passt zu „{name}“.",
    ),
    (
        "1 host of “{name}” is not open.",
        "1 Host aus „{name}“ ist nicht offen.",
    ),
    (
        "{count} hosts of “{name}” are not open.",
        "{count} Hosts aus „{name}“ sind nicht offen.",
    ),
    ("Saved “{name}”.", "„{name}“ gespeichert."),
    ("Broadcast selection: {name}", "Broadcast-Auswahl: {name}"),
    ("1 pattern", "1 Muster"),
    ("{count} patterns", "{count} Muster"),
    ("A selection needs a name.", "Eine Auswahl braucht einen Namen."),
    (
        "A selection can hold at most {count} hosts.",
        "Eine Auswahl kann höchstens {count} Hosts enthalten.",
    ),
    (
        "Check the patterns: at most 32, without control characters.",
        "Prüfe die Muster: höchstens 32, ohne Steuerzeichen.",
    ),
    ("Add a host or a pattern.", "Gib einen Host oder ein Muster an."),
    (
        "1 saved broadcast selection could not be read.",
        "1 gespeicherte Broadcast-Auswahl konnte nicht gelesen werden.",
    ),
    (
        "{count} saved broadcast selections could not be read.",
        "{count} gespeicherte Broadcast-Auswahlen konnten nicht gelesen werden.",
    ),
    (
        "Could not read the broadcast selections: {reason}",
        "Die Broadcast-Auswahlen konnten nicht gelesen werden: {reason}",
    ),
    (
        "Could not save the broadcast selections: {reason}",
        "Die Broadcast-Auswahlen konnten nicht gespeichert werden: {reason}",
    ),
    (
        "the file cannot be read ({reason}); correct or remove it first",
        "die Datei ist nicht lesbar ({reason}); korrigiere oder entferne sie zuerst",
    ),
    ("at most {count} selections", "höchstens {count} Auswahlen"),
    (
        "the selections would make the file larger than 1 MiB",
        "die Auswahlen würden die Datei größer als 1 MiB machen",
    ),
    ("Save broadcast selection", "Broadcast-Auswahl speichern"),
    (
        "Saved as host names and patterns, not as panes: it applies to the panes open at that time.",
        "Gespeichert als Hostnamen und Muster, nicht als Panes: Es zählt, welche Panes beim Anwenden offen sind.",
    ),
    (
        "Separated by commas or spaces",
        "Durch Kommas oder Leerzeichen getrennt",
    ),
    ("Patterns", "Muster"),
    (
        "1 pane without a host name is left out.",
        "1 Pane ohne Hostnamen wird nicht gespeichert.",
    ),
    (
        "{count} panes without a host name are left out.",
        "{count} Panes ohne Hostnamen werden nicht gespeichert.",
    ),
    ("Replace selection", "Auswahl ersetzen"),
    (
        "A selection named “{name}” already exists.",
        "Eine Auswahl namens „{name}“ gibt es schon.",
    ),
    (
        "No saved selections yet. Save one from the broadcast menu.",
        "Noch keine gespeicherten Auswahlen. Speichere eine über das Broadcast-Menü.",
    ),
    ("Add selection", "Auswahl hinzufügen"),
    ("Saved broadcast selections", "Gespeicherte Broadcast-Auswahlen"),
    ("Delete this selection?", "Diese Auswahl löschen?"),
    (
        "Globs on host and pane names, e.g. *-live-*, dns-*",
        "Globs auf Host- und Pane-Namen, z. B. *-live-*, dns-*",
    ),
    // Stage 5: the broadcast history.
    ("Recent commands", "Letzte Befehle"),
    ("{time} · {count} hosts", "{time} · {count} Hosts"),
    ("{time} · 1 host", "{time} · 1 Host"),
    ("Broadcast history: {command}", "Broadcast-Verlauf: {command}"),
    ("Broadcast input line", "Broadcast-Eingabezeile"),
    (
        "Keep the broadcast history after a restart",
        "Broadcast-Verlauf nach einem Neustart behalten",
    ),
    (
        "Only the commands of the input line with time and hosts, never their output. Stored in a file only you can read.",
        "Nur die Befehle der Eingabezeile mit Zeit und Hosts, nie ihre Ausgabe. In einer Datei, die nur du lesen kannst.",
    ),
    ("Clear broadcast history", "Broadcast-Verlauf löschen"),
    (
        "The broadcast history could not be read; it starts empty: {error}",
        "Der Broadcast-Verlauf konnte nicht gelesen werden; er beginnt leer: {error}",
    ),
    (
        "The broadcast history could not be saved: {error}",
        "Der Broadcast-Verlauf konnte nicht gespeichert werden: {error}",
    ),
    (
        "The broadcast history file could not be deleted: {error}",
        "Die Datei des Broadcast-Verlaufs konnte nicht gelöscht werden: {error}",
    ),
    (
        "The broadcast history file could not be read; it stays as it is until the next command replaces it: {error}",
        "Die Datei des Broadcast-Verlaufs konnte nicht gelesen werden; sie bleibt, wie sie ist, bis der nächste Befehl sie ersetzt: {error}",
    ),
    // Stage 6: comparing outputs.
    ("Comparing… {done}/{total}", "Vergleiche … {done}/{total}"),
    ("{count} groups", "{count} Gruppen"),
    ("Same output", "Gleiche Ausgabe"),
    ("Result of “{command}”", "Ergebnis von „{command}“"),
    (
        "{time} · {panes} panes · 1 group",
        "{time} · {panes} Panes · 1 Gruppe",
    ),
    (
        "{time} · {panes} panes · {groups} groups",
        "{time} · {panes} Panes · {groups} Gruppen",
    ),
    ("Reference", "Referenz"),
    ("differs from line {line} on", "weicht ab Zeile {line} ab"),
    ("Ignore numbers", "Zahlen ignorieren"),
    ("Ignore IP addresses", "IP-Adressen ignorieren"),
    (
        "Output cut: only its start is compared",
        "Ausgabe gekürzt: nur der Anfang wird verglichen",
    ),
    ("No answer", "Keine Antwort"),
    ("Full-screen program", "Vollbildprogramm"),
    ("Collecting… {done}/{total}", "Sammle … {done}/{total}"),
    ("Stop and compare", "Jetzt vergleichen"),
    ("The comparison failed.", "Der Vergleich ist fehlgeschlagen."),
    (
        "Same output on all {count} panes.",
        "Gleiche Ausgabe auf allen {count} Panes.",
    ),
    (
        "Same start of output on all {count} panes.",
        "Gleicher Anfang der Ausgabe auf allen {count} Panes.",
    ),
    ("Differs · {group}", "Weicht ab · {group}"),
    ("Still running", "Läuft noch"),
    ("Full-screen", "Vollbild"),
    ("Clear marks", "Markierungen entfernen"),
    ("This pane is closed.", "Dieses Pane ist geschlossen."),
    ("Show last result", "Letztes Ergebnis zeigen"),
    ("Broadcast: show last result", "Broadcast: letztes Ergebnis zeigen"),
    ("No output", "Keine Ausgabe"),
    (
        "Compare outputs after input line commands",
        "Ausgaben nach Befehlen der Eingabezeile vergleichen",
    ),
    (
        "Collects each pane's output until it is quiet for 1.5 s (at most 30 s), only in memory, and groups equal outputs. Never runs anything.",
        "Sammelt die Ausgabe jedes Panes, bis 1,5 s Ruhe ist (höchstens 30 s), nur im Speicher, und gruppiert gleiche Ausgaben. Führt nie etwas aus.",
    ),
    // Stage 7: the result as a report.
    ("Broadcast result", "Broadcast-Ergebnis"),
    ("Command: {command}", "Befehl: {command}"),
    ("Time: {time}", "Zeit: {time}"),
    ("Panes: {panes}", "Panes: {panes}"),
    ("Groups: {groups}", "Gruppen: {groups}"),
    ("Hosts: {hosts}", "Hosts: {hosts}"),
    ("… 1 more line", "… 1 weitere Zeile"),
    ("… {count} more lines", "… {count} weitere Zeilen"),
    ("Copy as text", "Als Text kopieren"),
    ("Host names only", "Nur Hostnamen"),
    ("Result copied.", "Ergebnis kopiert."),
    // Bughunt: the live host question and the saved selections.
    (
        "The broadcast changed while the question was open; nothing was sent.",
        "Der Broadcast hat sich geändert, während die Frage offen war; nichts wurde gesendet.",
    ),
    (
        "Before the selections are saved again, the file is copied to {path}.",
        "Bevor die Auswahlen wieder gespeichert werden, wird die Datei nach {path} kopiert.",
    ),
    (
        "The broadcast selections file had entries Patina could not read; the previous version was saved as {path}.",
        "Die Datei der Broadcast-Auswahlen hatte Einträge, die Patina nicht lesen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    (
        "the file has entries Patina could not read, and {path} already holds an earlier backup; correct the file or move the backup away",
        "die Datei hat Einträge, die Patina nicht lesen konnte, und {path} enthält schon eine frühere Sicherung; korrigiere die Datei oder verschiebe die Sicherung",
    ),
    (
        "the file was changed on disk and has been read again; repeat your change",
        "die Datei wurde auf der Platte geändert und neu eingelesen; wiederhole deine Änderung",
    ),
];
