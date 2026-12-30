// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: the IOC card and its plugin lookup). Key = English text
//! exactly as passed to `tr()`. Names that read the same in German (IPv4, IPv6, Domain, URL,
//! MD5, SHA-1, SHA-256, SHA-512, CSV, JSON) have no entry.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu and palette
    ("Find IOCs", "IOCs suchen"),
    ("Find IOCs in output", "IOCs in der Ausgabe suchen"),
    (
        "Command block: find IOCs in output",
        "Befehlsblock: IOCs in der Ausgabe suchen",
    ),
    // Kinds, formats and verdicts
    ("E-mail", "E-Mail"),
    ("Plain list", "Einfache Liste"),
    ("Malicious", "Bösartig"),
    ("Suspicious", "Verdächtig"),
    ("Harmless", "Harmlos"),
    ("1 value", "1 Wert"),
    ("{count} values", "{count} Werte"),
    // The card
    ("Indicators of compromise", "Indicators of Compromise"),
    ("Scrollback", "Verlauf"),
    ("Command output", "Befehlsausgabe"),
    ("Looking for IOCs…", "Suche nach IOCs …"),
    (
        "No IP addresses, domains, URLs, e-mail addresses or hashes found.",
        "Keine IP-Adressen, Domains, URLs, E-Mail-Adressen oder Hashes gefunden.",
    ),
    ("All ({count})", "Alle ({count})"),
    ("Defanged", "Entschärft"),
    ("{ticked} ticked", "{ticked} angehakt"),
    ("Tick all shown", "Alle gezeigten anhaken"),
    ("Untick all", "Alle Haken entfernen"),
    (
        "The first {drawn} of {count} values are shown; copies and saves cover all of them.",
        "Die ersten {drawn} von {count} Werten werden gezeigt; Kopieren und Speichern umfassen alle.",
    ),
    (
        "The text was too long or held too many values; only a part was searched.",
        "Der Text war zu lang oder enthielt zu viele Werte; nur ein Teil wurde durchsucht.",
    ),
    ("Look up with {plugin}", "Mit {plugin} nachschlagen"),
    ("Asking the plugin…", "Frage das Plugin …"),
    (
        "Tick at most 50 values for a lookup.",
        "Hake für eine Abfrage höchstens 50 Werte an.",
    ),
    (
        "Only the ticked values go to the plugin.",
        "Nur die angehakten Werte gehen an das Plugin.",
    ),
    ("File (~/iocs.csv)", "Datei (~/iocs.csv)"),
    ("Copied {values}.", "{values} kopiert."),
    ("Saved as {file}.", "Gespeichert als {file}."),
    ("{plugin} answered for {values}.", "{plugin} hat zu {values} geantwortet."),
    ("Open {host}", "{host} öffnen"),
    // The plugin right
    (
        "Look up indicators of compromise you choose",
        "Von dir gewählte Indicators of Compromise nachschlagen",
    ),
    ("IOC lookup", "IOC-Abfrage"),
    (
        "Only the values you tick in the IOC card, only when you click; the plugin answers with a verdict, a short text and a link per value.",
        "Nur die Werte, die du in der IOC-Karte anhakst, und nur auf deinen Klick; das Plugin antwortet je Wert mit einer Einschätzung, einem kurzen Text und einem Link.",
    ),
    (
        "A ticked value is a secret; it is not sent to a plugin.",
        "Ein angehakter Wert ist ein Geheimnis; er wird nicht an ein Plugin gesendet.",
    ),
    // Why a plugin's answer was refused
    (
        "the enrichment is not in the format of the plugin API",
        "die Anreicherung entspricht nicht dem Format der Plugin-API",
    ),
    (
        "the enrichment names more values than were sent",
        "die Anreicherung nennt mehr Werte als gesendet wurden",
    ),
    (
        "the enrichment names a value that was not sent",
        "die Anreicherung nennt einen Wert, der nicht gesendet wurde",
    ),
    (
        "the enrichment has an unknown verdict",
        "die Anreicherung hat eine unbekannte Einschätzung",
    ),
    (
        "the enrichment has a link that is not allowed",
        "die Anreicherung hat einen Link, der nicht erlaubt ist",
    ),
];
