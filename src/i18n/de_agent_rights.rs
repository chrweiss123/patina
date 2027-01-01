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
    // Settings
    ("Where the agent runs read commands", "Wo der Agent Lesebefehle ausführt"),
    ("Beside the pane (invisible)", "Neben dem Pane (unsichtbar)"),
    ("In the pane (visible)", "Im Pane (sichtbar)"),
    (
        "Beside the pane: commands that only read run as a separate process on this computer or over the pane's shared ssh connection, and the pane is not touched. In the pane: every command is typed there, where you see it. Commands that change something are always typed into the pane, after your approval.",
        "Neben dem Pane: Befehle, die nur lesen, laufen als eigener Prozess auf diesem Computer oder über die geteilte ssh-Verbindung des Panes, das Pane bleibt unberührt. Im Pane: Jeder Befehl wird dort eingetippt, wo du ihn siehst. Befehle, die etwas ändern, werden nach deiner Freigabe immer ins Pane getippt.",
    ),
    ("Plugins whose data the agent may read", "Plugins, deren Daten der Agent lesen darf"),
    (
        "A plugin on this list may publish data under a name that starts with ai. for the agent; nothing else of a plugin reaches it.",
        "Ein Plugin auf dieser Liste darf Daten unter einem Namen, der mit ai. beginnt, für den Agenten veröffentlichen; sonst erreicht ihn nichts von einem Plugin.",
    ),
    ("No plugins installed.", "Keine Plugins installiert."),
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
