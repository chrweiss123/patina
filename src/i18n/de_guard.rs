// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (live hosts and the confirmation before dangerous
//! commands). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Run “{command}” on 1 live host?", "„{command}“ auf 1 Live-Host ausführen?"),
    ("Run “{command}” on {count} live hosts?", "„{command}“ auf {count} Live-Hosts ausführen?"),
    ("and {count} more", "und {count} weitere"),
    ("Matches the rule “{rule}”.", "Passt auf die Regel „{rule}“."),
    (
        "The line was edited in ways Patina cannot follow; the shell may see more.",
        "Die Zeile wurde so bearbeitet, dass Patina ihr nicht folgen kann; die Shell sieht womöglich mehr.",
    ),
    ("Enter cancels, Ctrl+Enter confirms.", "Enter bricht ab, Strg+Enter bestätigt."),
    ("Run", "Ausführen"),
    ("LIVE", "LIVE"),
];
