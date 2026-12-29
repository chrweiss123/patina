// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the timeline of all panes). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Timeline of all panes…", "Zeitleiste aller Panes …"),
    ("Timeline", "Zeitleiste"),
    ("Logged command", "Protokollierter Befehl"),
    ("Log note", "Protokollhinweis"),
    ("Host or user", "Host oder Benutzer"),
    ("in the case file", "in der Fallakte"),
    ("Events: {count}", "Ereignisse: {count}"),
    ("logged", "protokolliert"),
    ("in case", "in der Akte"),
    ("Filter by text…", "Nach Text filtern …"),
    ("all panes", "alle Panes"),
    ("all hosts", "alle Hosts"),
    ("Reading the evidence logs…", "Nachweis-Protokolle werden gelesen …"),
    (
        "No commands yet: blocks appear with the shell integration or a user@host prompt, logs while an evidence log runs.",
        "Noch keine Befehle: Blöcke erscheinen mit der Shell-Integration oder einem user@host-Prompt, Protokolle, solange ein Nachweis-Protokoll läuft.",
    ),
    ("Nothing matches the filter.", "Nichts passt zum Filter."),
    ("Tick all shown", "Alle angezeigten ankreuzen"),
    ("Untick all", "Alle Kreuze entfernen"),
    ("Export as", "Exportieren als"),
    ("File (absolute or ~/…)", "Datei (absolut oder ~/ …)"),
    ("row", "Zeile"),
    ("tick", "ankreuzen"),
    ("go to the block", "zum Block springen"),
    ("1 event", "1 Ereignis"),
    ("{count} events", "{count} Ereignisse"),
    ("1 shown", "1 angezeigt"),
    ("{count} shown", "{count} angezeigt"),
    ("1 ticked", "1 angekreuzt"),
    ("{count} ticked", "{count} angekreuzt"),
    (
        "1 older row is not listed (the export has it).",
        "1 ältere Zeile ist nicht aufgeführt (der Export enthält sie).",
    ),
    (
        "{count} older rows are not listed (the export has them).",
        "{count} ältere Zeilen sind nicht aufgeführt (der Export enthält sie).",
    ),
    (
        "This row is only in the evidence log; the card \"Evidence logs\" shows it.",
        "Diese Zeile steht nur im Nachweis-Protokoll; die Karte „Nachweis-Protokolle“ zeigt sie.",
    ),
    (
        "The pane of this row is closed.",
        "Das Pane dieser Zeile ist geschlossen.",
    ),
    (
        "The block has left the scrollback.",
        "Der Block ist nicht mehr im Verlauf.",
    ),
    (
        "Open or create a case first (palette: \"Open case…\").",
        "Öffne oder lege zuerst einen Fall an (Palette: „Fall öffnen …“).",
    ),
    (
        "The case has these rows already.",
        "Der Fall enthält diese Zeilen schon.",
    ),
    (
        "A file of this name exists already; choose another name.",
        "Eine Datei mit diesem Namen gibt es schon; wähle einen anderen Namen.",
    ),
    (
        "1 row goes into the case file.",
        "1 Zeile kommt in die Fallakte.",
    ),
    (
        "{count} rows go into the case file.",
        "{count} Zeilen kommen in die Fallakte.",
    ),
    ("Type the path of the file.", "Gib den Pfad der Datei ein."),
    (
        "The path must start with / or ~/.",
        "Der Pfad muss mit / oder ~/ beginnen.",
    ),
    ("The path cannot be used.", "Dieser Pfad geht nicht."),
    (
        "The file name must end in the extension of the format.",
        "Der Dateiname muss mit der Endung des Formats enden.",
    ),
];
