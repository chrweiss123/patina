// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 5: the settings page of a plugin, the settings footer,
//! colours and buttons of cards, `open_panel` from commands). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The head and foot of a plugin's settings page
    ("Open sidebar", "Seitenleiste öffnen"),
    ("Switch off", "Ausschalten"),
    ("Switch on", "Einschalten"),
    ("network: {host}", "Netzwerk: {host}"),
    ("Changed values are marked", "Geänderte Werte sind markiert"),
    ("Reset all", "Alle zurücksetzen"),
    ("Changed from the default", "Vom Standard abweichend"),
    // Answers that break the rules of API 5
    (
        "only an answer the user started may open a sidebar",
        "nur eine Antwort, die du ausgelöst hast, darf eine Seitenleiste öffnen",
    ),
    (
        "the answer opens a sidebar the manifest does not declare",
        "die Antwort öffnet eine Seitenleiste, die das Manifest nicht nennt",
    ),
    (
        "a card has at most 4 buttons",
        "eine Karte hat höchstens 4 Knöpfe",
    ),
    (
        "a button of a card has no valid id of its own",
        "ein Knopf einer Karte hat keine gültige eigene ID",
    ),
    (
        "a button of a card without a label",
        "ein Knopf einer Karte ohne Beschriftung",
    ),
];
