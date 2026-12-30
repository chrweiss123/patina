// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI assistant's classification levels and redaction: settings, the
//! pane's level, the indicator, the gate's refusals, the policy). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The file
    // The gate
    // The chat and the indicator
    ("AI level for this pane…", "KI-Stufe dieses Panes …"),
    (
        "Only with AI classification levels on",
        "Nur mit eingeschalteten KI-Einstufungen",
    ),
    // Settings
    ("Classification levels", "Einstufungen"),
    ("Use classification levels", "Einstufungen verwenden"),
    ("Redaction", "Schwärzen"),
    ("Redact before sending", "Vor dem Senden schwärzen"),
    (
        "not allowed by the system policy",
        "von der Systemrichtlinie nicht erlaubt",
    ),
    // The policy's summary
    ("Always on", "Immer an"),
    ("AI classification levels", "KI-Einstufungen"),
    ("AI level names", "Namen der KI-Stufen"),
    ("AI redaction", "KI-Schwärzen"),
    ("AI redaction covers", "KI-Schwärzen umfasst"),
];
