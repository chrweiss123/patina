// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the broadcast menu, choosing panes for a broadcast, broadcast across
//! windows). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Broadcast menu", "Broadcast-Menü"),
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
    ("Broadcast: choose panes…", "Broadcast: Panes auswählen …"),
    ("Broadcast: copy host names", "Broadcast: Hostnamen kopieren"),
    ("All panes", "Alle Panes"),
    ("All", "Alle"),
    ("None", "Keine"),
    ("Invert", "Umkehren"),
    ("Apply", "Übernehmen"),
    // Click mode
    ("Broadcast: click panes…", "Broadcast: Panes anklicken …"),
    // Across tabs and windows
    // Saved selections
    (
        "1 host of “{name}” is not open.",
        "1 Host aus „{name}“ ist nicht offen.",
    ),
    (
        "{count} hosts of “{name}” are not open.",
        "{count} Hosts aus „{name}“ sind nicht offen.",
    ),
    ("Broadcast selection: {name}", "Broadcast-Auswahl: {name}"),
    (
        "1 saved broadcast selection could not be read.",
        "1 gespeicherte Broadcast-Auswahl konnte nicht gelesen werden.",
    ),
    (
        "{count} saved broadcast selections could not be read.",
        "{count} gespeicherte Broadcast-Auswahlen konnten nicht gelesen werden.",
    ),
    (
        "the selections would make the file larger than 1 MiB",
        "die Auswahlen würden die Datei größer als 1 MiB machen",
    ),
    (
        "Separated by commas or spaces",
        "Durch Kommas oder Leerzeichen getrennt",
    ),
    ("Patterns", "Muster"),
    (
        "{count} panes without a host name are left out.",
        "{count} Panes ohne Hostnamen werden nicht gespeichert.",
    ),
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
    // Stage 6: comparing outputs.
    ("Comparing… {done}/{total}", "Vergleiche … {done}/{total}"),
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
        "the file was changed on disk and has been read again; repeat your change",
        "die Datei wurde auf der Platte geändert und neu eingelesen; wiederhole deine Änderung",
    ),
];
