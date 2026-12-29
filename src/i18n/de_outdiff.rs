// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations ("Compare outputs": two command outputs side by side). Key = English
//! text exactly as passed to `tr()`. "Selection", "Same output", "{count} changed", "Close" and
//! "close" are translated in other catalogs already.

pub const ENTRIES: &[(&str, &str)] = &[
    // Equal sides when only a part was compared (cap, cut lines, an output read in part)
    ("Same in the compared part", "Gleich im verglichenen Teil"),
    (
        "The compared parts are the same.",
        "Die verglichenen Teile sind gleich.",
    ),
    (
        "Nothing to copy: the compared parts are the same.",
        "Nichts zu kopieren: Die verglichenen Teile sind gleich.",
    ),
    ("Mark for comparison", "Zum Vergleich markieren"),
    ("Compare with marked output", "Mit markierter Ausgabe vergleichen"),
    (
        "Only when another output is marked",
        "Nur wenn eine andere Ausgabe markiert ist",
    ),
    (
        "Command block: mark for comparison",
        "Befehlsblock: zum Vergleich markieren",
    ),
    (
        "Command block: compare with marked output",
        "Befehlsblock: mit markierter Ausgabe vergleichen",
    ),
    (
        "Output marked for comparison. Choose “Compare with marked output” on another command block.",
        "Ausgabe zum Vergleich markiert. Wähle „Mit markierter Ausgabe vergleichen“ an einem anderen Befehlsblock.",
    ),
    (
        "Nothing is marked for comparison yet: choose “Mark for comparison” on a command block first.",
        "Noch nichts zum Vergleich markiert: wähle zuerst „Zum Vergleich markieren“ an einem Befehlsblock.",
    ),
    (
        "This is the output marked for comparison; choose another one to compare it with.",
        "Das ist die zum Vergleich markierte Ausgabe; wähle eine andere, um sie damit zu vergleichen.",
    ),
    ("Mark selection for comparison", "Auswahl zum Vergleich markieren"),
    (
        "Compare selection with marked output",
        "Auswahl mit markierter Ausgabe vergleichen",
    ),
    ("Selection marked for comparison.", "Auswahl zum Vergleich markiert."),
    ("Compare outputs", "Ausgaben vergleichen"),
    ("Marked", "Markiert"),
    ("Compared with", "Verglichen mit"),
    ("Ignore whitespace", "Leerraum ignorieren"),
    (
        "Ignore host names, numbers and dates",
        "Hostnamen, Zahlen und Datumsangaben ignorieren",
    ),
    ("Only differences", "Nur Unterschiede"),
    ("Both outputs are empty.", "Beide Ausgaben sind leer."),
    ("The outputs are the same.", "Die Ausgaben sind gleich."),
    ("Copy as unified diff", "Als Unified Diff kopieren"),
    ("Copied as unified diff.", "Als Unified Diff kopiert."),
    (
        "Nothing to copy: the outputs are the same.",
        "Nichts zu kopieren: die Ausgaben sind gleich.",
    ),
    ("{count} added", "{count} hinzugefügt"),
    ("{count} removed", "{count} entfernt"),
    (
        "Too large: compared the first {count} lines.",
        "Zu groß: die ersten {count} Zeilen wurden verglichen.",
    ),
    (
        "Only the first {mb} MB of an output were read.",
        "Von einer Ausgabe wurden nur die ersten {mb} MB gelesen.",
    ),
    (
        "Lines longer than {count} characters were cut.",
        "Zeilen mit mehr als {count} Zeichen wurden gekürzt.",
    ),
    (
        "The outputs differ too much for an exact alignment; the differing part is paired line by line.",
        "Die Ausgaben unterscheiden sich zu stark für eine genaue Zuordnung; der abweichende Teil wird Zeile für Zeile gegenübergestellt.",
    ),
    (
        "The first {drawn} of {count} rows are shown; the copy covers all of them.",
        "Die ersten {drawn} von {count} Zeilen werden angezeigt; die Kopie enthält alle.",
    ),
    ("⋯ 1 unchanged line", "⋯ 1 unveränderte Zeile"),
    ("⋯ {count} unchanged lines", "⋯ {count} unveränderte Zeilen"),
];
