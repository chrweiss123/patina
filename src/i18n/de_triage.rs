// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: triage sets). Key = English text exactly as passed to
//! `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Not started: the pane is on {host} now, not on the host the card showed. Open the card again.",
        "Nicht gestartet: Das Pane ist jetzt auf {host}, nicht auf dem Host, den die Karte gezeigt hat. Öffne die Karte erneut.",
    ),
    (
        "The pane is on {host} now: the set stopped.",
        "Das Pane ist jetzt auf {host}: Das Set wurde angehalten.",
    ),
    ("Run a triage set…", "Triage-Set ausführen …"),
    ("the command is empty", "der Befehl ist leer"),
    ("the command is too long", "der Befehl ist zu lang"),
    (
        "the command holds characters other than printable ASCII",
        "der Befehl enthält andere Zeichen als druckbares ASCII",
    ),
    (
        "the shell character {char} is not allowed",
        "das Shell-Zeichen {char} ist nicht erlaubt",
    ),
    (
        "a variable assignment in front of the command is not allowed",
        "eine Variablenzuweisung vor dem Befehl ist nicht erlaubt",
    ),
    (
        "a file pattern (* ? [) is only allowed in a path that starts with / or ~/",
        "ein Dateimuster (* ? [) ist nur in einem Pfad erlaubt, der mit / oder ~/ beginnt",
    ),
    (
        "sudo is not allowed here (or has options)",
        "sudo ist hier nicht erlaubt (oder hat Optionen)",
    ),
    (
        "{program} is not one of the read-only programs a triage set may run",
        "{program} gehört nicht zu den nur lesenden Programmen, die ein Triage-Set ausführen darf",
    ),
    (
        "{program} needs -n (without it every address is looked up in the DNS)",
        "{program} braucht -n (ohne wird jede Adresse im DNS nachgeschlagen)",
    ),
    (
        "{program} needs --no-pager (a pager would wait for a key)",
        "{program} braucht --no-pager (ein Pager würde auf eine Taste warten)",
    ),
    (
        "{program}: an argument is missing or the arguments are not allowed",
        "{program}: Ein Argument fehlt oder die Argumente sind nicht erlaubt",
    ),
    (
        "{program}: the argument {word} is not allowed in a triage set",
        "{program}: Das Argument {word} ist in einem Triage-Set nicht erlaubt",
    ),
    (
        "the contents of {path} may not be read (device files, .., /proc links and log buffers are refused)",
        "der Inhalt von {path} darf nicht gelesen werden (Gerätedateien, .., /proc-Verweise und Protokollpuffer werden abgelehnt)",
    ),
    (
        "the live host guard calls it dangerous ({rule})",
        "der Live-Host-Schutz hält ihn für gefährlich ({rule})",
    ),
    ("the file cannot be read", "die Datei lässt sich nicht lesen"),
    ("it is no regular file", "es ist keine normale Datei"),
    ("the file is larger than 32 KB", "die Datei ist größer als 32 KB"),
    ("the file is not UTF-8 text", "die Datei ist kein UTF-8-Text"),
    ("unknown key {key}", "unbekannter Schlüssel {key}"),
    (
        "{key} has the wrong type or range",
        "{key} hat den falschen Typ oder Bereich",
    ),
    ("{key} is given twice", "{key} steht doppelt da"),
    ("the set has no name", "das Set hat keinen Namen"),
    ("the set has no commands", "das Set hat keine Befehle"),
    (
        "the set has more than 100 commands",
        "das Set hat mehr als 100 Befehle",
    ),
    (
        "a set with this name exists already",
        "ein Set mit diesem Namen gibt es schon",
    ),
    ("command {number}: {reason}", "Befehl {number}: {reason}"),
    (
        "Triage set {file} was not loaded: {reasons}",
        "Triage-Set {file} wurde nicht geladen: {reasons}",
    ),
    ("built-in", "eingebaut"),
    ("own", "eigenes"),
    ("sudo", "sudo"),
    ("Triage sets", "Triage-Sets"),
    (
        "Read-only command sets. Each command runs only after you have seen the whole set and chosen Run.",
        "Nur lesende Befehls-Sets. Jeder Befehl läuft erst, wenn du das ganze Set gesehen und Ausführen gewählt hast.",
    ),
    ("running…", "läuft …"),
    ("cut", "gekürzt"),
    ("timed out", "Zeit überschritten"),
    ("not run", "nicht ausgeführt"),
    ("Run \"{name}\"?", "„{name}“ ausführen?"),
    ("The pane is on a live host.", "Das Pane ist auf einem Live-Host."),
    (
        "The output goes into the pane's running evidence log.",
        "Die Ausgabe kommt in das laufende Nachweis-Protokoll des Panes.",
    ),
    (
        "An evidence log is started for the pane; the output goes into it.",
        "Für das Pane wird ein Nachweis-Protokoll gestartet; die Ausgabe kommt hinein.",
    ),
    (
        "The system policy allows no evidence log: the output is not logged.",
        "Die Systemrichtlinie erlaubt kein Nachweis-Protokoll: Die Ausgabe wird nicht protokolliert.",
    ),
    (
        "This set runs commands with sudo.",
        "Dieses Set führt Befehle mit sudo aus.",
    ),
    (
        "Each command with its output goes into the case file \"{case}\".",
        "Jeder Befehl kommt mit seiner Ausgabe in die Fallakte „{case}“.",
    ),
    (
        "No case file is open: the output only goes into the evidence log.",
        "Keine Fallakte ist offen: Die Ausgabe kommt nur ins Nachweis-Protokoll.",
    ),
    (
        "Each command may take {seconds} s; it is stopped (Ctrl+C) after that and the set ends.",
        "Jeder Befehl darf {seconds} s dauern; danach wird er gestoppt (Strg+C) und das Set endet.",
    ),
    (
        "Ctrl+Enter runs, Esc goes back.",
        "Strg+Enter führt aus, Esc geht zurück.",
    ),
    ("Commands", "Befehle"),
    ("Running \"{name}\"", "„{name}“ läuft"),
    ("\"{name}\" ended", "„{name}“ beendet"),
    (
        "{done} of {total} commands ran",
        "{done} von {total} Befehlen ausgeführt",
    ),
    ("stop", "stoppen"),
    (
        "1 read-only command, one after the other",
        "1 nur lesender Befehl, einer nach dem anderen",
    ),
    (
        "{count} read-only commands, one after the other",
        "{count} nur lesende Befehle, einer nach dem anderen",
    ),
    ("1 entry for the case file", "1 Eintrag für die Fallakte"),
    (
        "{count} entries for the case file",
        "{count} Einträge für die Fallakte",
    ),
    (
        "Not started: command {number}: {reason}",
        "Nicht gestartet: Befehl {number}: {reason}",
    ),
    (
        "Not started: the prompt is not empty. Clear the line (Ctrl+U) and open the card again.",
        "Nicht gestartet: Der Prompt ist nicht leer. Leere die Zeile (Strg+U) und öffne die Karte erneut.",
    ),
    (
        "Not started: the pane is gone.",
        "Nicht gestartet: Das Pane ist weg.",
    ),
    (
        "Not started: Patina sees no prompt in this pane, so it cannot tell when a command ends (shell integration or a user@host prompt is needed).",
        "Nicht gestartet: Patina sieht in diesem Pane keinen Prompt und kann daher nicht erkennen, wann ein Befehl endet (nötig ist die Shell-Integration oder ein user@host-Prompt).",
    ),
    (
        "No prompt came back after the last command.",
        "Nach dem letzten Befehl kam kein Prompt zurück.",
    ),
    (
        "Command {number} was refused: {reason}",
        "Befehl {number} wurde abgelehnt: {reason}",
    ),
    (
        "The command could not be sent (a question is open).",
        "Der Befehl konnte nicht gesendet werden (eine Frage ist offen).",
    ),
    (
        "Command {number} took longer than {seconds} s and was stopped.",
        "Befehl {number} dauerte länger als {seconds} s und wurde gestoppt.",
    ),
];
