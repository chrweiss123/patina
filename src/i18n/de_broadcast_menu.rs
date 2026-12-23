// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the broadcast menu, choosing panes for a broadcast, broadcast across
//! windows). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Broadcast menu", "Broadcast-Menü"),
    ("To all panes in this tab", "An alle Panes im Tab"),
    ("To all panes of the group", "An alle Panes der Gruppe"),
    (
        "Broadcast to {n} of {total} panes",
        "Broadcast an {n} von {total} Panes",
    ),
    ("Window {n} · {tab}", "Fenster {n} · {tab}"),
    ("Stop broadcast", "Broadcast beenden"),
    (
        "Broadcast to all panes in this tab",
        "Broadcast an alle Panes im Tab",
    ),
    (
        "Broadcast to all panes of the group",
        "Broadcast an alle Panes der Gruppe",
    ),
    // Choosing panes
    ("Choose panes…", "Panes auswählen …"),
    ("Add more panes…", "Weitere hinzufügen …"),
    ("Broadcast: choose panes…", "Broadcast: Panes auswählen …"),
    (
        "Choose panes for broadcast",
        "Panes für Broadcast auswählen",
    ),
    (
        "Filter by host or pane name, e.g. *-live-*, dns-*",
        "Nach Host oder Pane-Name filtern, z. B. *-live-*, dns-*",
    ),
    (
        "Some patterns are ignored (at most 32, no control characters).",
        "Einige Muster werden ignoriert (höchstens 32, keine Steuerzeichen).",
    ),
    ("All panes", "Alle Panes"),
    ("Only live", "Nur Live"),
    ("Without live", "Ohne Live"),
    ("All", "Alle"),
    ("None", "Keine"),
    ("Invert", "Umkehren"),
    ("No pane matches the filter.", "Kein Pane passt zum Filter."),
    ("{n} of {total} selected", "{n} von {total} ausgewählt"),
    ("Start broadcast", "Broadcast starten"),
    ("Apply", "Übernehmen"),
    // Click mode
    ("Click panes in the window…", "Panes im Fenster anklicken …"),
    ("Click panes…", "Panes anklicken …"),
    ("Broadcast: click panes…", "Broadcast: Panes anklicken …"),
    ("Click in window", "Im Fenster anklicken"),
    ("Selected", "Ausgewählt"),
    ("Click to select", "Zum Auswählen klicken"),
    (
        "Click panes to choose them for broadcast",
        "Klicke Panes an, um sie für den Broadcast auszuwählen",
    ),
    (
        "Enter applies · Esc cancels",
        "Enter übernimmt · Esc bricht ab",
    ),
    // Across tabs and windows
    ("{count} live", "{count} Live"),
];
