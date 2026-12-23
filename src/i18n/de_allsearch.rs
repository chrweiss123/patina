// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (search in all panes). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Search in all panes", "In allen Panes suchen"),
    ("Search in all panes…", "In allen Panes suchen …"),
    (
        "Type at least {count} characters",
        "Gib mindestens {count} Zeichen ein",
    ),
    ("Searching…", "Suche läuft …"),
    ("One match", "Ein Treffer"),
    (
        "{count} matches in one pane",
        "{count} Treffer in einem Pane",
    ),
    (
        "{count} matches in {panes} panes",
        "{count} Treffer in {panes} Panes",
    ),
    ("more are not listed", "weitere sind nicht aufgeführt"),
    ("go to", "springen"),
    ("Dropdown", "Dropdown"),
    ("Window {number}", "Fenster {number}"),
    (
        "The pane of this match is closed.",
        "Das Pane dieses Treffers ist geschlossen.",
    ),
    (
        "The match is in another Patina window.",
        "Der Treffer ist in einem anderen Patina-Fenster.",
    ),
];
