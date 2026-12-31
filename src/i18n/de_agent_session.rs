// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent 3.1: documentation from sessions, session end).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel", "Save", "Edit",
//! "Discard", "Done" (check `de_*` before adding).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Keep the conversation of an ended session", "Verlauf einer beendeten Sitzung behalten"),
    ("Never", "Nie"),
    ("Ask", "Nachfragen"),
    ("Always, into the case file", "Immer, in die Fallakte"),
    (
        "A session ends when the last pane it reaches closes or Patina quits. Never: the conversation is dropped. Ask: you decide whether it goes into the open case file. Always: it goes there at once (as a redacted transcript, only while a case file is open). Only the log stays in every case.",
        "Eine Sitzung endet, wenn das letzte Pane ihrer Reichweite schließt oder Patina beendet wird. Nie: Der Verlauf wird verworfen. Nachfragen: Sie entscheiden, ob er in die offene Fallakte kommt. Immer: Er kommt sofort dorthin (als geschwärztes Protokoll, nur solange eine Fallakte offen ist). Nur das Protokoll bleibt in jedem Fall.",
    ),
];
