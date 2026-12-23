// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins, stage 2: network requests, API tokens). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Fetch answers (plugin API 2)
    (
        "an answer that asks for requests may hold nothing else",
        "eine Antwort, die Anfragen verlangt, darf nichts anderes enthalten",
    ),
    (
        "the requests are not in the format of the plugin API",
        "die Anfragen entsprechen nicht dem Format der Plugin-API",
    ),
    (
        "an answer may ask for one or two requests",
        "eine Antwort darf eine oder zwei Anfragen verlangen",
    ),
    (
        "every request needs its own id",
        "jede Anfrage braucht ihre eigene ID",
    ),
    (
        "the state is not text of at most 8 KiB",
        "der Zustand ist kein Text von höchstens 8 KiB",
    ),
    (
        "too many rounds of requests",
        "zu viele Runden von Anfragen",
    ),
    // Activity
    ("with token", "mit Token"),
];
