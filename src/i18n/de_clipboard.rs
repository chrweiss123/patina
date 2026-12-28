// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (clipboard history: the list, its notices, the setting and the policy
//! row). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Clipboard history", "Zwischenablage-Verlauf"),
    ("Clipboard history…", "Zwischenablage-Verlauf …"),
    ("Clear clipboard history", "Zwischenablage-Verlauf leeren"),
    ("Clipboard history cleared.", "Zwischenablage-Verlauf geleert."),
    (
        "The clipboard history is empty.",
        "Der Zwischenablage-Verlauf ist leer.",
    ),
    (
        "The clipboard history is off (Settings → Terminal).",
        "Der Zwischenablage-Verlauf ist aus (Einstellungen → Terminal).",
    ),
    (
        "The system policy turns the clipboard history off.",
        "Die Systemrichtlinie schaltet den Zwischenablage-Verlauf ab.",
    ),
    ("1 line", "1 Zeile"),
    ("{count} lines", "{count} Zeilen"),
    ("{count} min", "{count} Min."),
    (
        "Patina's own copies, kept only in memory for this long. Copies with a password or key are never kept.",
        "Kopien aus Patina, nur im Arbeitsspeicher und so lange aufbewahrt. Kopien mit Passwort oder Schlüssel werden nie aufgenommen.",
    ),
];
