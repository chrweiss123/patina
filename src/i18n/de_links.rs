// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (links sent by programs). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "This link shows “{text}” but leads to {host}. Open anyway?",
        "Dieser Link zeigt „{text}“, führt aber zu {host}. Trotzdem öffnen?",
    ),
    (
        "This link leads to {host}, a name with non-ASCII characters. Open anyway?",
        "Dieser Link führt zu {host}, einem Namen mit Nicht-ASCII-Zeichen. Trotzdem öffnen?",
    ),
    (
        "This link has a user name in front of the host and leads to {host}. Open anyway?",
        "Dieser Link hat einen Benutzernamen vor dem Host und führt zu {host}. Trotzdem öffnen?",
    ),
    (
        "The text of this link is too long to be checked. It leads to {host}. Open anyway?",
        "Der Text dieses Links ist zu lang, um ihn zu prüfen. Er führt zu {host}. Trotzdem öffnen?",
    ),
    ("The link leads to:", "Der Link führt zu:"),
    (
        "The host name is shown in punycode so that look-alike letters can be told apart.",
        "Der Hostname wird als Punycode gezeigt, damit ähnlich aussehende Buchstaben unterscheidbar sind.",
    ),
    ("Enter cancels.", "Enter bricht ab."),
    ("Open anyway", "Trotzdem öffnen"),
    ("Ctrl+click to open", "Strg+Klick zum Öffnen"),
    ("Link text differs", "Linktext weicht ab"),
    ("Non-ASCII host", "Nicht-ASCII-Host"),
    ("Has a user name", "Mit Benutzername"),
    ("Link text too long", "Linktext zu lang"),
];
