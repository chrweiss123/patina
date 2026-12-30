// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SOC tools: IOC marks in the output). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Copy IOC", "IOC kopieren"),
    ("Copy IOC defanged", "IOC entschärft kopieren"),
    ("Only on a marked IOC", "Nur auf einem markierten IOC"),
    ("Mark IOCs in the output", "IOCs in der Ausgabe markieren"),
    (
        "A dotted line under the IP addresses, domains, URLs, e-mail addresses and hashes that \"Find IOCs\" takes, in the visible output of every pane. It never changes the colours of the text, so it goes together with log highlighting. A right click on a marked value copies it, also defanged.",
        "Eine gepunktete Linie unter den IP-Adressen, Domains, URLs, E-Mail-Adressen und Hashes, die „IOCs suchen“ erkennt, in der sichtbaren Ausgabe jedes Panes. Sie ändert nie die Farben des Textes und passt deshalb zur Log-Hervorhebung. Ein Rechtsklick auf einen markierten Wert kopiert ihn, auch entschärft.",
    ),
];
