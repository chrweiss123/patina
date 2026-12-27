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
];
