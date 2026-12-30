// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent: panel, step log, read-only check, folder, approval).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Stop", "Start", "Send",
//! "Run…", "Cancelled.", "Pane: {pane}", "Folder: {path}", "Open AI settings" and the notices
//! about providers and models (de_ai).

pub const ENTRIES: &[(&str, &str)] = &[
    // Panel, palette, policy
    // Step log
    ("Stopped.", "Gestoppt."),
    ("The pane is gone.", "Das Pane ist nicht mehr da."),
    // The approval dialog
    (
        "The AI agent wants to run this command:",
        "Der KI-Agent möchte diesen Befehl ausführen:",
    ),
    (
        "Proposed by the AI model: check it before you run it. Patina found it read-only.",
        "Vom KI-Modell vorgeschlagen: prüfe ihn, bevor du ihn ausführst. Patina hält ihn für nur lesend.",
    ),
    // The read-only check
    ("The command is empty.", "Der Befehl ist leer."),
    // The folder
];
