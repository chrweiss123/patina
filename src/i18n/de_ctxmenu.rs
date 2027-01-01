// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the context menu's sections, groups, host entries and "Customize
//! menu…"). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Search for the selection", "Nach der Auswahl suchen"),
    ("Open SSH pane", "SSH-Pane öffnen"),
    ("Connect to host…", "Mit Host verbinden …"),
    ("Host note…", "Host-Notiz …"),
    ("Customize menu…", "Menü anpassen …"),
    ("Copy as", "Kopieren als"),
    ("Tools", "Werkzeuge"),
    ("At the top", "Oben"),
    ("Only for a detected host", "Nur für einen erkannten Host"),
    ("Invalid jump host", "Ungültiger Jump-Host"),
    (
        "The identity file is missing or not yours",
        "Die Identitätsdatei fehlt oder gehört jemand anderem",
    ),
    (
        "Some options of the typed ssh command were not taken over.",
        "Einige Optionen des getippten ssh-Befehls wurden nicht übernommen.",
    ),
    (
        "No pane was opened: a jump host or the identity file of the typed ssh command is not usable.",
        "Es wurde kein Pane geöffnet: Ein Jump-Host oder die Identitätsdatei des getippten ssh-Befehls ist nicht nutzbar.",
    ),
];
