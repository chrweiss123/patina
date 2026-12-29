// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (clickable links: more schemes, the link keys, the context menu).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Open link", "Link öffnen"),
    ("Copy link", "Link kopieren"),
    ("Only on a link", "Nur auf einem Link"),
    ("Open links with", "Links öffnen mit"),
    ("Ctrl+click", "Strg+Klick"),
    ("Ctrl+Shift+click", "Strg+Umschalt+Klick"),
    ("Ctrl+Shift+click to open", "Strg+Umschalt+Klick zum Öffnen"),
    (
        "Web, mail, file and program links in the terminal. Off: a click only selects; the context menu still offers \u{201c}Open link\u{201d}.",
        "Web-, Mail-, Datei- und Programmlinks im Terminal. Aus: Ein Klick markiert nur; das Kontextmenü bietet weiter \u{201e}Link öffnen\u{201c}.",
    ),
    ("Local file, asks first", "Lokale Datei, fragt vorher"),
    ("Other program, asks first", "Anderes Programm, fragt vorher"),
    (
        "Programs and launchers are not opened from file links.",
        "Programme und Starter werden aus Datei-Links nicht geöffnet.",
    ),
    ("File links only open in local panes.", "Datei-Links öffnen sich nur in lokalen Panes."),
    (
        "This link opens a file on this computer with its default program. Open anyway?",
        "Dieser Link öffnet eine Datei auf diesem Computer mit ihrem Standardprogramm. Trotzdem öffnen?",
    ),
    (
        "This {scheme}: link is handed to the program set up for it. Open anyway?",
        "Dieser {scheme}:-Link wird an das dafür eingerichtete Programm übergeben. Trotzdem öffnen?",
    ),
];
