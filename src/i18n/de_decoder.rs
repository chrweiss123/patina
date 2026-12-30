// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the decoder card). Key = English text exactly as passed to
//! `tr()`. Names that read the same in German (Base64, Hex, Gzip, Zlib, JWT, ROT13,
//! Quoted-printable) have no entry.

pub const ENTRIES: &[(&str, &str)] = &[
    // Decoder names
    ("Base64 (URL-safe)", "Base64 (URL-sicher)"),
    ("URL encoding", "URL-Kodierung"),
    ("Deflate (raw)", "Deflate (roh)"),
    ("HTML entities", "HTML-Entitäten"),
    ("Unicode escapes", "Unicode-Escapes"),
    ("Unix timestamp", "Unix-Zeitstempel"),
    // Why a step failed
    ("Nothing to decode.", "Nichts zu dekodieren."),
    (
        "The text is larger than 1 MiB; select less.",
        "Der Text ist größer als 1 MiB; markiere weniger.",
    ),
    (
        "The result would be larger than 4 MiB; decoding stopped there (a zip bomb?).",
        "Das Ergebnis wäre größer als 4 MiB; das Dekodieren hat dort aufgehört (eine Zip-Bombe?).",
    ),
    (
        "At most 8 steps can be chained.",
        "Höchstens 8 Schritte lassen sich verketten.",
    ),
    (
        "The text has characters this encoding does not use.",
        "Der Text enthält Zeichen, die diese Kodierung nicht verwendet.",
    ),
    (
        "The length does not fit this encoding (cut off?).",
        "Die Länge passt nicht zu dieser Kodierung (abgeschnitten?).",
    ),
    (
        "Nothing in the text is encoded this way.",
        "Nichts im Text ist so kodiert.",
    ),
    (
        "Not valid compressed data of this kind.",
        "Keine gültigen komprimierten Daten dieser Art.",
    ),
    (
        "Not a JWT (three parts with a JSON header and payload).",
        "Kein JWT (drei Teile mit JSON-Header und -Payload).",
    ),
    (
        "An encrypted JWT (JWE): its content cannot be read without the key.",
        "Ein verschlüsseltes JWT (JWE): Ohne den Schlüssel lässt sich sein Inhalt nicht lesen.",
    ),
    (
        "Not a Unix time in seconds, milliseconds or microseconds.",
        "Keine Unix-Zeit in Sekunden, Millisekunden oder Mikrosekunden.",
    ),
    // The card
    ("text", "Text"),
    ("binary", "binär"),
    // Context menu and palette
    ("Decode selection", "Auswahl dekodieren"),
    ("Only with a selection", "Nur mit einer Auswahl"),
];
