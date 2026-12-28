// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (watch mode: its form, its runs, the bar of a pane, menu and palette).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu and palette
    ("Watch command…", "Befehl beobachten …"),
    ("Stop watch", "Beobachten beenden"),
    ("Show watch", "Beobachtung anzeigen"),
    (
        "Watch command or stop the watch",
        "Befehl beobachten oder Beobachten beenden",
    ),
    ("Only while a program runs", "Nur solange ein Programm läuft"),
    (
        "Runs a command again and again and highlights what changed",
        "Führt einen Befehl immer wieder aus und hebt Änderungen hervor",
    ),
    // The form
    ("Watch command", "Befehl beobachten"),
    (
        "Runs a command again and again in this pane and highlights what changed.",
        "Führt einen Befehl in diesem Pane immer wieder aus und hebt hervor, was sich geändert hat.",
    ),
    ("e.g. df -h", "z. B. df -h"),
    ("Every (seconds)", "Alle (Sekunden)"),
    ("From 1 to 3600 seconds.", "Von 1 bis 3600 Sekunden."),
    (
        "Stop when a run fails (exit code other than 0)",
        "Beenden, wenn ein Lauf fehlschlägt (Exit-Code ungleich 0)",
    ),
    (
        "This pane is on the live host {host}. The command runs there every {seconds} s until you stop the watch.",
        "Dieses Pane ist auf dem Live-Host {host}. Der Befehl läuft dort alle {seconds} s, bis du das Beobachten beendest.",
    ),
    (
        "It matches the rule “{rule}” of the live host guard.",
        "Er passt zur Regel „{rule}“ des Live-Host-Schutzes.",
    ),
    ("Run it on the live host", "Auf dem Live-Host ausführen"),
    (
        "Each run goes into this pane's shell like a typed command; nothing goes to other panes.",
        "Jeder Lauf geht wie ein getippter Befehl in die Shell dieses Panes; nichts geht an andere Panes.",
    ),
    ("Start watch", "Beobachten starten"),
    ("Type the command to watch.", "Gib den Befehl ein, der beobachtet werden soll."),
    (
        "Only a single-line command can be watched.",
        "Nur ein einzeiliger Befehl kann beobachtet werden.",
    ),
    ("The command is too long.", "Der Befehl ist zu lang."),
    (
        "Watch mode needs the shell integration in this pane: without its command marks Patina cannot tell where a run ends.",
        "Das Beobachten braucht die Shell-Integration in diesem Pane: Ohne ihre Befehlsmarken kann Patina nicht erkennen, wo ein Lauf endet.",
    ),
    (
        "The interval is a whole number of seconds from 1 to 3600.",
        "Das Intervall ist eine ganze Zahl von Sekunden von 1 bis 3600.",
    ),
    (
        "Confirm that the command may run on the live host.",
        "Bestätige, dass der Befehl auf dem Live-Host laufen darf.",
    ),
    // The runs
    ("The watch is gone.", "Die Beobachtung gibt es nicht mehr."),
    ("Watching", "Beobachtet"),
    ("Every {seconds} s · {status}", "Alle {seconds} s · {status}"),
    ("No run has ended yet.", "Noch kein Lauf ist zu Ende."),
    ("exit code unknown", "Exit-Code unbekannt"),
    (
        "Run {number} · {time} · {exit} · {position} of {count} kept",
        "Lauf {number} · {time} · {exit} · {position} von {count} behalten",
    ),
    (
        "The first run kept: nothing to compare with.",
        "Der erste behaltene Lauf: nichts zum Vergleichen.",
    ),
    (
        "No change since the run before.",
        "Keine Änderung seit dem vorigen Lauf.",
    ),
    (
        "1 line changed since the run before",
        "1 Zeile seit dem vorigen Lauf geändert",
    ),
    (
        "{count} lines changed since the run before",
        "{count} Zeilen seit dem vorigen Lauf geändert",
    ),
    ("1 line gone", "1 Zeile weggefallen"),
    ("{count} lines gone", "{count} Zeilen weggefallen"),
    ("(no output)", "(keine Ausgabe)"),
    (
        "{count} more lines are not shown.",
        "{count} weitere Zeilen werden nicht angezeigt.",
    ),
    (
        "The output was cut off at 256 KiB.",
        "Die Ausgabe wurde bei 256 KiB abgeschnitten.",
    ),
    ("Older", "Älter"),
    ("Newer", "Neuer"),
    ("Newest", "Neuester"),
    (
        "Left and Right step through the runs; Esc closes.",
        "Links und Rechts blättern durch die Läufe; Esc schließt.",
    ),
    // State and the bar of a pane
    ("stopped", "beendet"),
    (
        "stopped: a run ended with exit code {code}",
        "beendet: ein Lauf endete mit Exit-Code {code}",
    ),
    (
        "stopped: the pane is on a live host now",
        "beendet: das Pane ist jetzt auf einem Live-Host",
    ),
    (
        "stopped: the program in the pane ended",
        "beendet: das Programm im Pane ist zu Ende",
    ),
    ("run {number} is running", "Lauf {number} läuft"),
    (
        "waiting for the shell to take a command",
        "wartet, bis die Shell einen Befehl annimmt",
    ),
    ("next run in 1 s", "nächster Lauf in 1 s"),
    ("next run in {count} s", "nächster Lauf in {count} s"),
    ("Show", "Anzeigen"),
    (
        "{command} · every {seconds} s · {status}",
        "{command} · alle {seconds} s · {status}",
    ),
];
