// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (0.10 polish: broadcast counts, notices). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("{n} of {total} panes", "{n} von {total} Panes"),
    ("{n} of 1 pane", "{n} von 1 Pane"),
    ("Send to {panes}", "An {panes} senden"),
    ("Broadcast to {panes}", "Broadcast an {panes}"),
    ("Broadcast · {n}", "Broadcast · {n}"),
    (
        "Answer the open question first.",
        "Beantworte zuerst die offene Frage.",
    ),
    // F3
    (
        "The request for the plugin is too large.",
        "Die Anfrage an das Plugin ist zu groß.",
    ),
];
