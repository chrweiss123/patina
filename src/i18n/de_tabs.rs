// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (tab menu, renaming, pinning, protecting tabs). Key = English text
//! exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Cancel" (de_broadcast).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Rename tab", "Tab umbenennen"),
    ("Close tab", "Tab schließen"),
    ("Pin tab", "Tab anheften"),
    ("Unpin tab", "Tab lösen"),
    ("Protect tab", "Tab schützen"),
    ("Unprotect tab", "Tab freigeben"),
    ("Duplicate tab", "Tab duplizieren"),
    ("Close other tabs", "Andere Tabs schließen"),
    ("Close tabs to the right", "Tabs rechts davon schließen"),
    ("Colour", "Farbe"),
    ("Tab name", "Tab-Name"),
    ("Verdigris", "Grünspan"),
    ("Copper", "Kupfer"),
    ("Blue", "Blau"),
    ("Red", "Rot"),
    ("Tab colour: {name}", "Tab-Farbe: {name}"),
    ("Tab colour: none", "Tab-Farbe: keine"),
    (
        "The tab “{name}” is protected. Close it anyway?",
        "Der Tab „{name}“ ist geschützt. Trotzdem schließen?",
    ),
    (
        "One of these tabs is protected. Close them anyway?",
        "Einer dieser Tabs ist geschützt. Trotzdem schließen?",
    ),
    (
        "{n} of these tabs are protected. Close them anyway?",
        "{n} dieser Tabs sind geschützt. Trotzdem schließen?",
    ),
    (
        "A protected tab is open. Close the window anyway?",
        "Ein geschützter Tab ist offen. Fenster trotzdem schließen?",
    ),
    (
        "{n} protected tabs are open. Close the window anyway?",
        "{n} geschützte Tabs sind offen. Fenster trotzdem schließen?",
    ),
    (
        "The shell in the protected tab “{name}” ended. Close the tab?",
        "Die Shell im geschützten Tab „{name}“ wurde beendet. Tab schließen?",
    ),
    ("Keep tab", "Tab behalten"),
    ("Close window", "Fenster schließen"),
    ("Close tabs", "Tabs schließen"),
    (
        "Keeping the tab starts a new shell in it.",
        "Wenn du den Tab behältst, startet darin eine neue Shell.",
    ),
    (
        "The shells in {n} protected tabs ended. Close the tabs?",
        "Die Shells in {n} geschützten Tabs wurden beendet. Tabs schließen?",
    ),
    ("Keep tabs", "Tabs behalten"),
    (
        "Keeping the tabs starts a new shell in each of them.",
        "Wenn du die Tabs behältst, startet in jedem eine neue Shell.",
    ),
];
