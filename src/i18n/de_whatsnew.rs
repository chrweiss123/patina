// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations ("What's new" card). Key = English text exactly as passed to `tr()`.
//! The release notes themselves (CHANGELOG.md) are English only.

pub const ENTRIES: &[(&str, &str)] = &[
    ("What's new", "Neuigkeiten"),
    (
        "What's new in Patina {version}",
        "Neuigkeiten in Patina {version}",
    ),
    (
        "The release notes are in English.",
        "Die Hinweise zu den Versionen sind auf Englisch.",
    ),
    ("scroll", "scrollen"),
    ("Highlights", "Das Wichtigste"),
    ("Added", "Hinzugefügt"),
    ("Changed", "Geändert"),
    ("Deprecated", "Veraltet"),
    ("Removed", "Entfernt"),
    ("Fixed", "Behoben"),
    ("Security", "Sicherheit"),
    ("Known limitations", "Bekannte Einschränkungen"),
];
