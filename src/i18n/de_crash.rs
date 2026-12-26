// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (crash report hint and log level). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Patina closed unexpectedly last time. Crash report: {path}",
        "Patina wurde beim letzten Mal unerwartet beendet. Absturzbericht: {path}",
    ),
    ("Copy path", "Pfad kopieren"),
    ("Log level", "Log-Stufe"),
    ("Error", "Fehler"),
    ("Warn", "Warnung"),
    ("Info", "Info"),
    ("Debug", "Debug"),
    ("Trace", "Trace"),
    (
        "PATINA_LOG is set ({level}): the log uses that level, whatever is chosen here.",
        "PATINA_LOG ist gesetzt ({level}): Das Log nutzt diese Stufe, egal was hier gewählt ist.",
    ),
    (
        "What patina.log in Patina's state folder records. Applies at once, no restart needed. Never contains terminal contents or typed text.",
        "Wie ausführlich patina.log im Statusordner von Patina schreibt. Gilt sofort, ohne Neustart. Enthält nie Terminalinhalte oder Eingaben.",
    ),
    (
        "Patina was not closed properly last time. Restore the tabs and panes of that session? Host panes come back disconnected.",
        "Patina wurde beim letzten Mal nicht regulär beendet. Tabs und Panes dieser Sitzung wiederherstellen? Host-Panes kommen getrennt zurück.",
    ),
    (
        "The last session could not be restored: none of its panes started.",
        "Die letzte Sitzung konnte nicht wiederhergestellt werden: Keines ihrer Panes ist gestartet.",
    ),
];
