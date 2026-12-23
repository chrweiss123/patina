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
    // Servers (review and details)
    ("Servers it may contact", "Server, die es kontaktieren darf"),
    (
        "HTTPS only, certificate checked, no redirects to other servers, at most 10 requests a minute. Every request is logged (server, status, size).",
        "Nur HTTPS, Zertifikat geprüft, keine Umleitung auf andere Server, höchstens 10 Anfragen pro Minute. Jede Anfrage wird protokolliert (Server, Status, Größe).",
    ),
    (
        "With screen reading and network access on, this plugin can send what a pane shows to its servers.",
        "Mit Bildschirm-Lesen und Netzwerkzugriff kann dieses Plugin an seine Server schicken, was ein Pane zeigt.",
    ),
    // Activity
    ("with token", "mit Token"),
];
