// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (host sources). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("SSH config", "SSH-Konfiguration"),
    (
        "{count} hosts were skipped because their names are not valid.",
        "{count} Hosts wurden übersprungen, weil ihre Namen ungültig sind.",
    ),
    (
        "1 host was skipped because its name is not valid.",
        "1 Host wurde übersprungen, weil sein Name ungültig ist.",
    ),
    ("History", "Verlauf"),
    ("Host lists", "Hostlisten"),
    (
        "The source failed unexpectedly.",
        "Die Quelle ist unerwartet fehlgeschlagen.",
    ),
    (
        "Could not read {file}: {error}",
        "{file} konnte nicht gelesen werden: {error}",
    ),
    (
        "Could not save {file}: {error}",
        "{file} konnte nicht gespeichert werden: {error}",
    ),
    ("the file is too large", "die Datei ist zu groß"),
    (
        "the file is not valid UTF-8",
        "die Datei ist kein gültiges UTF-8",
    ),
    ("not a regular file", "keine normale Datei"),
    (
        "The host lists file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Datei mit den Hostlisten enthielt Inhalte, die Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    (
        "The host lists were not saved: the file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Die Hostlisten wurden nicht gespeichert: Die Datei enthält Inhalte, die Patina nicht übernehmen kann, und {path} enthält bereits eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    ("Invalid host name: {host}", "Ungültiger Hostname: {host}"),
    (
        "Invalid user name: {user}",
        "Ungültiger Benutzername: {user}",
    ),
    (
        "The list name must be 1 to 64 characters long, without spaces or commas.",
        "Der Listenname muss 1 bis 64 Zeichen lang sein, ohne Leerzeichen und Kommas.",
    ),
    ("e.g. dns-live", "z. B. dns-live"),
    // The inventory (inventory_app.rs)
    (
        "{file} cannot be read ({reason}); it is left as it is and nothing is saved to it.",
        "{file} kann nicht gelesen werden ({reason}); die Datei bleibt, wie sie ist, und es wird nichts darin gespeichert.",
    ),
    (
        "inventory.json: 1 entry could not be used and was left out.",
        "inventory.json: 1 Eintrag war nicht brauchbar und wurde weggelassen.",
    ),
    (
        "inventory.json: {count} entries could not be used and were left out.",
        "inventory.json: {count} Einträge waren nicht brauchbar und wurden weggelassen.",
    ),
    (
        "{count} hosts of “{module}” were left out: a host of that name exists already.",
        "{count} Hosts von „{module}“ wurden weggelassen: Einen Host dieses Namens gibt es schon.",
    ),
    (
        "The host “{key}” was not taken into the inventory: its key is taken or it is not valid.",
        "Der Host „{key}“ kam nicht ins Inventar: Sein Schlüssel ist vergeben oder ungültig.",
    ),
    (
        "The inventory had entries Patina could not keep; the previous version was saved as {path}.",
        "Das Inventar enthielt Einträge, die Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    ("This is not a usable host.", "Das ist kein brauchbarer Host."),
    ("A host with this name exists.", "Einen Host mit diesem Namen gibt es schon."),
    ("There are too many hosts.", "Es gibt zu viele Hosts."),
    ("This host is not one you typed in.", "Dieser Host ist keiner, den du eingegeben hast."),
    ("This host is not known.", "Dieser Host ist nicht bekannt."),
    (
        "A tag or group has no spaces or commas and at most 64 characters.",
        "Ein Tag oder eine Gruppe hat keine Leerzeichen oder Kommas und höchstens 64 Zeichen.",
    ),
    (
        "A list can hold at most 10000 hosts.",
        "Eine Liste kann höchstens 10000 Hosts enthalten.",
    ),
    ("line {line}: {problem}", "Zeile {line}: {problem}"),
    (
        "unexpected text after the value",
        "unerwarteter Text nach dem Wert",
    ),
    (
        "expected \"=\" after the key",
        "„=“ nach dem Schlüssel erwartet",
    ),
    ("unexpected value type", "unerwarteter Werttyp"),
    ("invalid table header", "ungültige Tabellenüberschrift"),
    ("expected a key", "Schlüssel erwartet"),
    ("expected a value", "Wert erwartet"),
    (
        "expected a string in the list",
        "Zeichenkette in der Liste erwartet",
    ),
    ("expected \",\" or \"]\"", "„,“ oder „]“ erwartet"),
    ("unterminated string", "nicht abgeschlossene Zeichenkette"),
    ("invalid escape sequence", "ungültige Escape-Sequenz"),
    ("unknown version {version}", "unbekannte Version {version}"),
    (
        "Could not start tsh: {error}",
        "tsh konnte nicht gestartet werden: {error}",
    ),
    (
        "\"tsh ls\" did not answer in time.",
        "„tsh ls“ hat nicht rechtzeitig geantwortet.",
    ),
    ("\"tsh ls\" failed.", "„tsh ls“ ist fehlgeschlagen."),
    (
        "\"tsh ls\" returned invalid output.",
        "„tsh ls“ hat eine ungültige Ausgabe geliefert.",
    ),
    (
        "Add host",
        "Host hinzufügen",
    ),
    (
        "Remove this host?",
        "Diesen Host entfernen?",
    ),
    (
        "Rescan ssh config",
        "SSH-Konfiguration neu einlesen",
    ),
    (
        "Separated by spaces.",
        "Durch Leerzeichen getrennt.",
    ),
    (
        "Separated by spaces. The tag live marks a live host.",
        "Durch Leerzeichen getrennt. Das Tag live kennzeichnet einen Live-Host.",
    ),
    (
        "Tags",
        "Tags",
    ),
    (
        "The host name or address ssh connects to; empty: the name.",
        "Der Hostname oder die Adresse, mit der ssh sich verbindet; leer: der Name.",
    ),
    (
        "The port is a number from 1 to 65535.",
        "Der Port ist eine Zahl von 1 bis 65535.",
    ),
    (
        "e.g. berlin",
        "z. B. berlin",
    ),
    (
        "e.g. prod dns",
        "z. B. prod dns",
    ),
    (
        "e.g. web01",
        "z. B. web01",
    ),
    (
        "e.g. web01.example.org",
        "z. B. web01.example.org",
    ),
    (
        "port {port}",
        "Port {port}",
    ),
    (
        "ssh config",
        "SSH-Konfiguration",
    ),
    (
        "ssh config: 1 file, {hosts} hosts",
        "SSH-Konfiguration: 1 Datei, {hosts} Hosts",
    ),
    (
        "ssh config: {count} files, {hosts} hosts",
        "SSH-Konfiguration: {count} Dateien, {hosts} Hosts",
    ),
    (
        "typed in",
        "eingetragen",
    ),
    (
        "{count} more hosts: narrow the search.",
        "{count} weitere Hosts: Suche eingrenzen.",
    ),
    (
        "{count} more problems.",
        "{count} weitere Probleme.",
    ),
];
