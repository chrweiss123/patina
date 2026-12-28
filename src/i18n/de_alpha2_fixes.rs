// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (corrections after 2.0.0-alpha.2: the host cockpit without `ssh -G`,
//! the formula guard of CSV copies, the head hash comparison of case files). Key = English
//! text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "1 entry", "{count} entries"
//! and "Head hash: {hash}".

pub const ENTRIES: &[(&str, &str)] = &[
    // Host cockpit: where ssh connects, read without ssh -G.
    (
        "The ssh configuration nests too deep.",
        "Die ssh-Konfiguration ist zu tief verschachtelt.",
    ),
    ("{file} cannot be read.", "{file} lässt sich nicht lesen."),
    (
        "The ssh configuration has too many files.",
        "Die ssh-Konfiguration hat zu viele Dateien.",
    ),
    (
        "{file} has a line Patina cannot read.",
        "{file} hat eine Zeile, die Patina nicht lesen kann.",
    ),
    (
        "A Match block in {file} may set where ssh connects.",
        "Ein Match-Block in {file} kann festlegen, wohin ssh verbindet.",
    ),
    (
        "ssh canonicalizes host names (CanonicalizeHostname).",
        "ssh vervollständigt Hostnamen (CanonicalizeHostname).",
    ),
    (
        "HostName {value} uses tokens only ssh can expand.",
        "HostName {value} nutzt Platzhalter, die nur ssh auflösen kann.",
    ),
    ("Port {value} is not a number.", "Port {value} ist keine Zahl."),
    (
        "Include {pattern} names files only ssh can find.",
        "Include {pattern} nennt Dateien, die nur ssh finden kann.",
    ),
    ("ssh is not installed.", "ssh ist nicht installiert."),
    ("not checked · needs ssh -G", "nicht geprüft · braucht ssh -G"),
    (
        "{reason} ssh -G would run commands of Match exec lines.",
        "{reason} ssh -G würde Befehle aus Match-exec-Zeilen ausführen.",
    ),
    ("Resolve with ssh -G", "Mit ssh -G auflösen"),
    // Table view: formula guard of the CSV copy.
    (
        "Guard CSV copies against formulas",
        "CSV-Kopien gegen Formeln schützen",
    ),
    (
        "The table view's Copy as CSV puts a ' before cells that start with =, +, -, @, a tab or a carriage return, so a spreadsheet shows them as text instead of running them as formulas. Plain numbers stay as they are.",
        "„Als CSV kopieren“ der Tabellenansicht setzt ein ' vor Zellen, die mit =, +, -, @, Tabulator oder Wagenrücklauf beginnen, damit eine Tabellenkalkulation sie als Text zeigt statt sie als Formel auszuführen. Reine Zahlen bleiben, wie sie sind.",
    ),
    // Case file: lock and head hash comparison.
    (
        "the case file is in use by another Patina; try again",
        "die Fallakte wird von einem anderen Patina benutzt; versuche es noch einmal",
    ),
    ("Copy head hash", "Kopf-Hash kopieren"),
    (
        "Noted head hash (and entry count)",
        "Notierter Kopf-Hash (und Zahl der Einträge)",
    ),
    ("Compare", "Vergleichen"),
    (
        "Paste a head hash (at least 16 hex digits), with the entry count if you noted it.",
        "Füge einen Kopf-Hash ein (mindestens 16 Hex-Ziffern), dazu die Zahl der Einträge, wenn du sie notiert hast.",
    ),
    (
        "Matches: the case file is unchanged since the noted head (1 entry).",
        "Stimmt überein: Die Fallakte ist seit dem notierten Kopf unverändert (1 Eintrag).",
    ),
    (
        "Matches: the case file is unchanged since the noted head ({count} entries).",
        "Stimmt überein: Die Fallakte ist seit dem notierten Kopf unverändert ({count} Einträge).",
    ),
    (
        "The noted entry is unchanged; the file has more entries since.",
        "Der notierte Eintrag ist unverändert; die Datei hat seitdem weitere Einträge.",
    ),
    (
        "The noted {count} entries are unchanged; the file has more entries since.",
        "Die notierten {count} Einträge sind unverändert; die Datei hat seitdem weitere Einträge.",
    ),
    (
        "Does not match: {noted} entries were noted, the file has only {count}.",
        "Stimmt nicht überein: {noted} Einträge waren notiert, die Datei hat nur {count}.",
    ),
    (
        "Does not match: entry {entry} or one before it is not what was noted.",
        "Stimmt nicht überein: Eintrag {entry} oder einer davor ist nicht der notierte Stand.",
    ),
    (
        "Does not match: the noted hash is no entry of this case file.",
        "Stimmt nicht überein: Der notierte Hash gehört zu keinem Eintrag dieser Fallakte.",
    ),
];
