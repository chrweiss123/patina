// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (presentation mode). Key = English text exactly as passed to `tr()`.
//! The category names are in de_evidence.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Presentation mode", "Präsentationsmodus"),
    ("Presentation mode on or off", "Präsentationsmodus ein oder aus"),
    (
        "Presentation mode (right click: what is masked)",
        "Präsentationsmodus (Rechtsklick: was maskiert wird)",
    ),
    (
        "Presentation mode is on: addresses, names and secrets are masked on the screen and in copies. Right click: what is masked",
        "Präsentationsmodus ist an: Adressen, Namen und Geheimnisse werden auf dem Bildschirm und beim Kopieren maskiert. Rechtsklick: was maskiert wird",
    ),
    ("Mask", "Maskieren"),
    (
        "Presentation mode settings…",
        "Einstellungen des Präsentationsmodus …",
    ),
    (
        "Presentation mode is on: the screen and copies are masked.",
        "Präsentationsmodus ist an: Bildschirm und Kopien sind maskiert.",
    ),
    ("Presentation mode is off.", "Präsentationsmodus ist aus."),
    (
        "Copied masked: presentation mode is on.",
        "Maskiert kopiert: Der Präsentationsmodus ist an.",
    ),
    (
        "1 own pattern cannot be used and is skipped.",
        "1 eigenes Muster ist nicht verwendbar und wird übersprungen.",
    ),
    (
        "{count} own patterns cannot be used and are skipped.",
        "{count} eigene Muster sind nicht verwendbar und werden übersprungen.",
    ),
    (
        "Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar.",
        "Maskiert Adressen, Namen und Geheimnisse auf dem Bildschirm und beim Kopieren, zum Teilen des Bildschirms. Schalten mit dem Augen-Knopf in der Titelleiste.",
    ),
    (
        "Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar or {key}.",
        "Maskiert Adressen, Namen und Geheimnisse auf dem Bildschirm und beim Kopieren, zum Teilen des Bildschirms. Schalten mit dem Augen-Knopf in der Titelleiste oder {key}.",
    ),
    (
        "Own patterns are those of the evidence log (above). Programs in the panes still see the real text.",
        "Eigene Muster sind die des Nachweis-Protokolls (oben). Programme in den Panes sehen weiter den echten Text.",
    ),
];
