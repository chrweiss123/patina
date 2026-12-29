// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (coding agents in panes, see `agents_app.rs`). Key = English text exactly
//! as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Coding agent", "Coding-Agent"),
    ("Coding agent: {program}", "Coding-Agent: {program}"),
    ("working", "arbeitet"),
    ("waiting for input", "wartet auf Eingabe"),
    ("since {duration}", "seit {duration}"),
    (
        "{program} waits for input in {pane}",
        "{program} wartet auf Eingabe in {pane}",
    ),
    ("{program} waits for input", "{program} wartet auf Eingabe"),
    (
        "Another program runs in this pane; nothing was typed.",
        "In diesem Pane läuft ein anderes Programm; es wurde nichts eingegeben.",
    ),
    ("Run {command}", "{command} ausführen"),
    ("Not now", "Jetzt nicht"),
    (
        "{program} ran here before Patina closed. Resume it?",
        "{program} lief hier, bevor Patina geschlossen wurde. Fortsetzen?",
    ),
    ("Watch coding agents", "Coding-Agents beobachten"),
    (
        "Marks the tab and shows a notice when a coding agent (claude, codex, aider, …) in a pane waits for your input, and after a restart offers to resume it. Your desktop notifications setting applies.",
        "Markiert den Tab und zeigt einen Hinweis, wenn ein Coding-Agent (claude, codex, aider …) in einem Pane auf deine Eingabe wartet, und bietet nach einem Neustart an, ihn fortzusetzen. Deine Einstellung für Desktop-Benachrichtigungen gilt.",
    ),
];
