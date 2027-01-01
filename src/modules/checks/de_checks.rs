// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (connection checks: badge, card, suggested issue, settings section).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The badge
    (
        "Checks: needs a shared connection",
        "Prüfungen: braucht eine geteilte Verbindung",
    ),
    ("Checks …", "Prüfungen …"),
    ("Checks: not supported", "Prüfungen: nicht unterstützt"),
    ("Checks OK", "Prüfungen OK"),
    ("Checks: 1 bad", "Prüfungen: 1 schlecht"),
    ("Checks: {count} bad", "Prüfungen: {count} schlecht"),
    ("Checks: 1 warning", "Prüfungen: 1 Warnung"),
    ("Checks: {count} warnings", "Prüfungen: {count} Warnungen"),
    ("Checks: unknown", "Prüfungen: unbekannt"),
    (
        "Connection checks: click for details",
        "Verbindungsprüfungen: klicke für Details",
    ),
    // The card
    ("Connection checks", "Verbindungsprüfungen"),
    ("OK", "OK"),
    ("Bad", "Schlecht"),
    ("Unknown", "Unbekannt"),
    (
        "Connection checks run only over Patina's shared ssh connection of this host, never with a login of their own. Switch on \"Share one connection per host\" (Settings → Hosts & Broadcast) and connect again; with your own ControlMaster settings in ~/.ssh/config Patina leaves the connection alone and does not check.",
        "Verbindungsprüfungen laufen nur über Patinas geteilte ssh-Verbindung zu diesem Host, nie mit einer eigenen Anmeldung. Schalte „Eine Verbindung pro Host teilen“ ein (Einstellungen → Hosts & Broadcast) und verbinde neu; mit eigenen ControlMaster-Einstellungen in ~/.ssh/config lässt Patina die Verbindung in Ruhe und prüft nicht.",
    ),
    ("The first check runs …", "Die erste Prüfung läuft …"),
    ("Checking …", "Prüfe …"),
    ("Run now", "Jetzt prüfen"),
    (
        "Read-only commands over the shared connection.",
        "Nur lesende Befehle über die geteilte Verbindung.",
    ),
    ("Checked at {time}", "Geprüft um {time}"),
    ("{device} · checked at {time}", "{device} · geprüft um {time}"),
    (
        "1 command gave no answer in time or too much output.",
        "1 Befehl hat nicht rechtzeitig oder mit zu viel Ausgabe geantwortet.",
    ),
    (
        "{count} commands gave no answer in time or too much output.",
        "{count} Befehle haben nicht rechtzeitig oder mit zu viel Ausgabe geantwortet.",
    ),
    (
        "Not run, not a read-only command of the profile: {command}",
        "Nicht ausgeführt, kein nur lesender Befehl des Profils: {command}",
    ),
    (
        "Not run, the live protection calls it dangerous ({rule}): {command}",
        "Nicht ausgeführt, der Live-Schutz hält ihn für gefährlich ({rule}): {command}",
    ),
    (
        "Connection checks work with ssh hosts only.",
        "Verbindungsprüfungen gehen nur mit ssh-Hosts.",
    ),
    (
        "Connection check profiles: {warning}",
        "Profile der Verbindungsprüfungen: {warning}",
    ),
    // The unsupported device and its suggested issue
    ("Not supported yet: {reason}", "Noch nicht unterstützt: {reason}"),
    ("Suggest support …", "Unterstützung vorschlagen …"),
    (
        "Review the suggested issue. It holds no host name, address or user; Patina sends nothing itself, the browser opens GitHub with this text only after your click.",
        "Prüfe das vorgeschlagene Issue. Es enthält keinen Hostnamen, keine Adresse und keinen Benutzer; Patina sendet selbst nichts, der Browser öffnet GitHub mit diesem Text erst nach deinem Klick.",
    ),
    ("Open issue in browser", "Issue im Browser öffnen"),
    // The settings section
    (
        "Read-only commands (failed services, load, full disks, last reboot, pending updates) run over the pane's shared ssh connection, never with a login of their own, and show as a badge in the pane header. Off unless you name hosts or lists here.",
        "Nur lesende Befehle (fehlgeschlagene Dienste, Last, volle Platten, letzter Neustart, ausstehende Updates) laufen über die geteilte ssh-Verbindung des Panes, nie mit einer eigenen Anmeldung, und zeigen sich als Plakette in der Pane-Kopfzeile. Aus, solange du hier keine Hosts oder Listen nennst.",
    ),
    ("Check these hosts", "Diese Hosts prüfen"),
    (
        "Host name patterns or tag:name, group:name, separated by commas, e.g. web-*. Empty: none.",
        "Hostnamen-Muster oder tag:name, group:name, durch Kommas getrennt, z. B. web-*. Leer: keine.",
    ),
    ("e.g. web-*, db01", "z. B. web-*, db01"),
    (
        "Check these host lists and groups",
        "Diese Hostlisten und Gruppen prüfen",
    ),
    (
        "Names separated by commas. Empty: none.",
        "Namen, durch Kommas getrennt. Leer: keine.",
    ),
    ("e.g. ops-day", "z. B. ops-day"),
    ("Check every", "Prüfen alle"),
    (
        "Pending updates are read from the package cache only (e.g. apt list --upgradable, dnf -C): a check never refreshes it, installs or changes anything.",
        "Ausstehende Updates werden nur aus dem Paket-Cache gelesen (z. B. apt list --upgradable, dnf -C): eine Prüfung aktualisiert ihn nie, installiert oder ändert nichts.",
    ),
    (
        "At most {count} characters, without control characters.",
        "Höchstens {count} Zeichen, ohne Steuerzeichen.",
    ),
    // Checks without a result, and a device that was not recognised
    ("Not run (see the note below).", "Nicht ausgeführt (siehe Hinweis unten)."),
    ("No answer in time.", "Keine Antwort in der Zeit."),
    ("No answer.", "Keine Antwort."),
    ("No result.", "Kein Ergebnis."),
    (
        "The device was not recognised: a probe command was not run or gave no answer, so no check ran.",
        "Das Gerät wurde nicht erkannt: ein Erkennungsbefehl lief nicht oder bekam keine Antwort, darum lief keine Prüfung.",
    ),
    (
        "Own check profiles could not be read; only the built-in ones are used.",
        "Eigene Prüfprofile konnten nicht gelesen werden; nur die eingebauten werden benutzt.",
    ),
    // System state when connecting
    (
        "System state when connecting",
        "Systemzustand beim Verbinden",
    ),
    (
        "Read the system state of Linux hosts",
        "Systemzustand von Linux-Hosts lesen",
    ),
    (
        "One read-only command over the open ssh connection when a pane connects; the result shows on the host card. Without a shared connection the host card offers a button instead.",
        "Ein Lesebefehl über die offene ssh-Verbindung, wenn ein Pane verbindet; das Ergebnis steht auf der Host-Karte. Ohne geteilte Verbindung bietet die Host-Karte stattdessen eine Schaltfläche an.",
    ),
    (
        "For host patterns",
        "Für Host-Muster",
    ),
    (
        "For all systems",
        "Für alle Systeme",
    ),
    (
        "For these hosts",
        "Für diese Hosts",
    ),
    (
        "What to look at",
        "Was angesehen wird",
    ),
    (
        "Failed services",
        "Fehlgeschlagene Dienste",
    ),
    (
        "Full file systems",
        "Volle Dateisysteme",
    ),
    (
        "System load",
        "Systemlast",
    ),
    (
        "Reboot needed",
        "Neustart nötig",
    ),
    (
        "Flag file systems above",
        "Dateisysteme markieren ab",
    ),
    (
        "Percent used.",
        "Prozent belegt.",
    ),
    (
        "Host name patterns or tag:name, group:name, separated by commas, e.g. web-*.",
        "Host-Namensmuster oder tag:name, group:name, durch Kommas getrennt, z. B. web-*.",
    ),
    (
        "Read the system state of a host over ssh",
        "Systemzustand eines Hosts über ssh lesen",
    ),
    (
        "Services: not available (systemd is not running)",
        "Dienste: nicht verfügbar (systemd läuft nicht)",
    ),
    (
        "Services: none failed",
        "Dienste: keiner fehlgeschlagen",
    ),
    (
        "{list} and {count} more",
        "{list} und {count} weitere",
    ),
    (
        "1 service failed",
        "1 Dienst fehlgeschlagen",
    ),
    (
        "{count} services failed",
        "{count} Dienste fehlgeschlagen",
    ),
    (
        "Failed services: {list}",
        "Fehlgeschlagene Dienste: {list}",
    ),
    (
        "File systems: all below {threshold} % (fullest: {fullest})",
        "Dateisysteme: alle unter {threshold} % (am vollsten: {fullest})",
    ),
    (
        "File systems: not available",
        "Dateisysteme: nicht verfügbar",
    ),
    (
        "+{count} more",
        "+{count} weitere",
    ),
    (
        "File systems above {threshold} %: {list}",
        "Dateisysteme über {threshold} %: {list}",
    ),
    (
        "Load: not available",
        "Last: nicht verfügbar",
    ),
    (
        "Load: {values} (number of cores unknown)",
        "Last: {values} (Kernzahl unbekannt)",
    ),
    (
        "1 core",
        "1 Kern",
    ),
    (
        "{count} cores",
        "{count} Kerne",
    ),
    (
        "load {load} on {cores}",
        "Last {load} auf {cores}",
    ),
    (
        "Load: {values} on {cores}, above 1 per core",
        "Last: {values} auf {cores}, über 1 je Kern",
    ),
    (
        "Load: {values} on {cores}",
        "Last: {values} auf {cores}",
    ),
    (
        "Uptime: not available",
        "Laufzeit: nicht verfügbar",
    ),
    (
        "Up for {time}",
        "Läuft seit {time}",
    ),
    (
        "{days} d {hours} h",
        "{days} d {hours} h",
    ),
    (
        "{hours} h {minutes} min",
        "{hours} h {minutes} Min.",
    ),
    (
        "reboot needed",
        "Neustart nötig",
    ),
    (
        "A reboot is needed (updates are waiting for it)",
        "Ein Neustart ist nötig (Aktualisierungen warten darauf)",
    ),
    (
        "No reboot needed",
        "Kein Neustart nötig",
    ),
    (
        "Reboot needed: not available",
        "Neustart nötig: nicht verfügbar",
    ),
    (
        "No answer from the host.",
        "Keine Antwort vom Host.",
    ),
    (
        "The host needs more than a key login; connect in a pane first.",
        "Der Host braucht mehr als eine Anmeldung per Schlüssel; verbinde zuerst in einem Pane.",
    ),
    (
        "The host key is not known yet; connect in a pane first.",
        "Der Host-Schlüssel ist noch nicht bekannt; verbinde zuerst in einem Pane.",
    ),
    (
        "No answer within 10 seconds.",
        "Keine Antwort innerhalb von 10 Sekunden.",
    ),
    (
        "The answer was too large to read.",
        "Die Antwort war zu groß zum Lesen.",
    ),
    (
        "The host did not answer the way a Linux system does.",
        "Der Host antwortete nicht so, wie ein Linux-System es tut.",
    ),
    (
        "System state",
        "Systemzustand",
    ),
    (
        "Check state",
        "Zustand prüfen",
    ),
    (
        "System state: all fine",
        "Systemzustand: alles in Ordnung",
    ),
    (
        "Read once over the ssh connection; nothing on the host was changed.",
        "Einmal über die ssh-Verbindung gelesen; auf dem Host wurde nichts geändert.",
    ),
    (
        "System state: not a Linux host ({system})",
        "Systemzustand: kein Linux-Host ({system})",
    ),
];
