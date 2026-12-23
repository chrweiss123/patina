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
];
