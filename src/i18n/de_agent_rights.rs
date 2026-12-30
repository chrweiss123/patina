// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent 2.2: rights, reach, progress, autonomous mode).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Allow list", "Cancel",
//! "Put into input", "Skip", "Run…", "Stopped", "Stopped.", "Pane: {pane}", "All panes",
//! "1 pane", "{count} panes", "Rights" (de_plugin_ui).

pub const ENTRIES: &[(&str, &str)] = &[
    // Context menu
    ("AI assistance for this pane", "KI-Assistenz für dieses Pane"),
    // Rights
    // Autonomous mode
    // Reach
    // Progress
    (
        "Not sent: the text holds letters beyond ASCII, and the shell does not take pasted text as it is (no bracketed paste), so it might read them as editing keys.",
        "Nicht gesendet: Der Text enthält Zeichen außerhalb von ASCII, und die Shell nimmt eingefügten Text nicht unverändert an (kein Bracketed Paste), sie könnte sie also als Bearbeitungstasten lesen.",
    ),
    // Prompt injection
];
