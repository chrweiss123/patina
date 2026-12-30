// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins, stage 2: network requests, API tokens). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Fetch answers (plugin API 2)
    // Servers (review and details)
    // Activity
    // Tokens (review, details, notices)
    ("Locked", "Gesperrt"),
    ("Unlock", "Entsperren"),
    (
        "No system keyring (Secret Service) found. Patina does not save the token anywhere else.",
        "Kein System-Schlüsselbund (Secret Service) gefunden. Patina speichert den Token nirgendwo sonst.",
    ),
    ("The keyring is locked.", "Der Schlüsselbund ist gesperrt."),
    ("The keyring failed: {error}", "Fehler im Schlüsselbund: {error}"),
    (
        "The keyring's question was cancelled.",
        "Die Abfrage des Schlüsselbunds wurde abgebrochen.",
    ),
    (
        "The saved token is not valid.",
        "Der gespeicherte Token ist ungültig.",
    ),
    (
        "The keyring has no default collection.",
        "Der Schlüsselbund hat keine Standard-Sammlung.",
    ),
    // Data channels between plugins.
    // Review fixes
    (
        "Plugin: {plugin} · reads the screen and can send it to its servers",
        "Plugin: {plugin} · liest den Bildschirm und kann ihn an seine Server senden",
    ),
    (
        "Plugin: {plugin} · reads the screen, sends text and can send it to its servers",
        "Plugin: {plugin} · liest den Bildschirm, sendet Text und kann ihn an seine Server senden",
    ),
    // Bughunt fixes
];
