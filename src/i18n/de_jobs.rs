// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (job overview). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Job overview", "Jobübersicht"),
    ("1 second", "1 Sekunde"),
    ("{count} seconds", "{count} Sekunden"),
    (
        "No command has been running for {duration} or longer.",
        "Kein Befehl läuft seit {duration} oder länger.",
    ),
    (
        "One command running for {duration} or longer",
        "Ein Befehl läuft seit {duration} oder länger",
    ),
    (
        "{count} commands running for {duration} or longer",
        "{count} Befehle laufen seit {duration} oder länger",
    ),
    ("unknown command", "unbekannter Befehl"),
];
