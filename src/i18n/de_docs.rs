// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (documentation from command blocks: the card, saving, the wiki upload).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menus, palette, AI panel
    (
        "Create documentation from blocks…",
        "Dokumentation aus Blöcken erstellen …",
    ),
    // Choosing the blocks
    ("Runbook", "Runbook"),
    ("{count} bytes", "{count} Bytes"),
    // Waiting
    // The result
    ("Saved as {path}.", "Gespeichert als {path}."),
    (
        "The file could not be written: {error}",
        "Die Datei konnte nicht geschrieben werden: {error}",
    ),
    // The wiki upload
];
