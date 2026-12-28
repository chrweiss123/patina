// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent: links in its folder, Stop ending the running command).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Links are not followed in the agent's folder.",
        "Links werden im Ordner des Agenten nicht verfolgt.",
    ),
    (
        "Stopped: the running command was ended.",
        "Gestoppt: Der laufende Befehl wurde beendet.",
    ),
    (
        "Stopped: Ctrl+C was sent to the running command.",
        "Gestoppt: An den laufenden Befehl wurde Strg+C gesendet.",
    ),
    (
        "Stopped. The shell in this pane does not mark its commands, so the agent's command may still be running; end it in the pane if it does.",
        "Gestoppt. Die Shell in diesem Pane markiert ihre Befehle nicht, daher läuft der Befehl des Agenten womöglich noch; beende ihn bei Bedarf im Pane.",
    ),
];
