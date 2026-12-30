// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the timeline of all panes). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Timeline", "Zeitleiste"),
    ("Logged command", "Protokollierter Befehl"),
    ("Log note", "Protokollhinweis"),
    ("Host or user", "Host oder Benutzer"),
    ("in the case file", "in der Fallakte"),
    ("Events: {count}", "Ereignisse: {count}"),
    ("logged", "protokolliert"),
    ("row", "Zeile"),
    ("tick", "ankreuzen"),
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
