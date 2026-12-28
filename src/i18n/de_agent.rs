// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent: panel, step log, read-only check, folder, approval).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Stop", "Start", "Send",
//! "Run…", "Cancelled.", "Pane: {pane}", "Folder: {path}", "Open AI settings" and the notices
//! about providers and models (de_ai).

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "The files of the chosen folder are unclassified and count as the highest level.",
        "Die Dateien des gewählten Ordners sind nicht eingestuft und zählen als höchste Stufe.",
    ),
    // Panel, palette, policy
    ("AI agent", "KI-Agent"),
    ("AI agent mode", "KI-Agentenmodus"),
    ("AI chat", "KI-Chat"),
    ("New run", "Neuer Durchlauf"),
    (
        "The system policy does not allow the AI agent mode.",
        "Die Systemrichtlinie erlaubt den KI-Agentenmodus nicht.",
    ),
    (
        "Stop cancels the request · Esc terminal",
        "Stoppen bricht die Anfrage ab · Esc Terminal",
    ),
    ("Enter start · Esc terminal", "Enter startet · Esc Terminal"),
    (
        "Give the agent a task. It may read the files of the folder you choose and propose read-only commands; each command runs only after you approve it.",
        "Gib dem Agenten eine Aufgabe. Er darf die Dateien des gewählten Ordners lesen und nur lesende Befehle vorschlagen; jeder Befehl läuft erst, wenn du ihn freigibst.",
    ),
    (
        "Folder the agent may read (optional)",
        "Ordner, den der Agent lesen darf (optional)",
    ),
    (
        "Task, e.g. analyse the log files in this folder",
        "Aufgabe, z. B. analysiere die Logdateien in diesem Ordner",
    ),
    ("Message to the agent…", "Nachricht an den Agenten …"),
    ("ssh host: read-only", "ssh-Host: nur lesen"),
    // Step log
    ("Listed the folder: 1 file.", "Ordner gelistet: 1 Datei."),
    (
        "Listed the folder: {count} files.",
        "Ordner gelistet: {count} Dateien.",
    ),
    ("The listing is cut.", "Die Liste ist gekürzt."),
    (
        "Read {path}: {sent} of {size} bytes sent.",
        "{path} gelesen: {sent} von {size} Bytes gesendet.",
    ),
    ("Not read {path}: {why}", "{path} nicht gelesen: {why}"),
    ("Sent 1 byte to {provider}.", "1 Byte an {provider} gesendet."),
    (
        "Sent {count} bytes to {provider}.",
        "{count} Bytes an {provider} gesendet.",
    ),
    ("Not offered: {why}", "Nicht angeboten: {why}"),
    ("Skip", "Überspringen"),
    ("Waiting for your approval…", "Wartet auf deine Freigabe …"),
    ("Declined.", "Abgelehnt."),
    ("Skipped.", "Übersprungen."),
    ("Ran in {pane}.", "In {pane} ausgeführt."),
    (
        "Ran in {pane} (exit code {exit}, {bytes} bytes of output).",
        "In {pane} ausgeführt (Exit-Code {exit}, {bytes} Bytes Ausgabe).",
    ),
    ("Send output to the agent", "Ausgabe an den Agenten senden"),
    ("Output sent ({bytes} bytes).", "Ausgabe gesendet ({bytes} Bytes)."),
    ("Stopped.", "Gestoppt."),
    (
        "Stopped. A command that already runs in the pane was not stopped; stop it there.",
        "Gestoppt. Ein Befehl, der im Pane schon läuft, wurde nicht gestoppt; stoppe ihn dort.",
    ),
    ("The pane is gone.", "Das Pane ist nicht mehr da."),
    (
        "Not allowed; nothing was sent.",
        "Nicht erlaubt; es wurde nichts gesendet.",
    ),
    (
        "Wait for the agent's answer first.",
        "Warte zuerst auf die Antwort des Agenten.",
    ),
    ("No folder was chosen.", "Es wurde kein Ordner gewählt."),
    (
        "The agent reached its limit of {count} requests; start a new run.",
        "Der Agent hat seine Grenze von {count} Anfragen erreicht; starte einen neuen Durchlauf.",
    ),
    (
        "The agent reached its limit of {count} files.",
        "Der Agent hat seine Grenze von {count} Dateien erreicht.",
    ),
    (
        "The agent reached its limit of bytes sent from files.",
        "Der Agent hat seine Grenze für aus Dateien gesendete Bytes erreicht.",
    ),
    (
        "The conversation is too long; start a new run.",
        "Das Gespräch ist zu lang; starte einen neuen Durchlauf.",
    ),
    // The approval dialog
    (
        "The AI agent wants to run this command:",
        "Der KI-Agent möchte diesen Befehl ausführen:",
    ),
    (
        "Proposed by the AI model: check it before you run it. Patina found it read-only.",
        "Vom KI-Modell vorgeschlagen: prüfe ihn, bevor du ihn ausführst. Patina hält ihn für nur lesend.",
    ),
    // The read-only check
    ("The command is empty.", "Der Befehl ist leer."),
    (
        "The command is too long to be checked.",
        "Der Befehl ist zu lang für die Prüfung.",
    ),
    (
        "The command has several lines; only one line can be checked.",
        "Der Befehl hat mehrere Zeilen; nur eine Zeile kann geprüft werden.",
    ),
    (
        "The command holds hidden or control characters.",
        "Der Befehl enthält versteckte oder Steuerzeichen.",
    ),
    (
        "The command has an unclosed quote.",
        "Der Befehl hat ein nicht geschlossenes Anführungszeichen.",
    ),
    (
        "Redirections (< and >) are not allowed: they can write files.",
        "Umleitungen (< und >) sind nicht erlaubt: sie können Dateien schreiben.",
    ),
    (
        "A word that starts with ^ is not allowed: some shells (fish) read it as a redirection.",
        "Ein Wort, das mit ^ beginnt, ist nicht erlaubt: manche Shells (fish) lesen es als Umleitung.",
    ),
    (
        "Command substitution, variables and history expansion ($, `, !) are not allowed.",
        "Befehlsersetzung, Variablen und History-Expansion ($, `, !) sind nicht erlaubt.",
    ),
    (
        "Background jobs, subshells and groups (&, parentheses, braces) are not allowed.",
        "Hintergrundjobs, Subshells und Gruppen (&, Klammern, geschweifte Klammern) sind nicht erlaubt.",
    ),
    ("Backslashes are not allowed.", "Backslashes sind nicht erlaubt."),
    ("Comments (#) are not allowed.", "Kommentare (#) sind nicht erlaubt."),
    (
        "Setting variables before a command is not allowed.",
        "Variablen vor einem Befehl zu setzen ist nicht erlaubt.",
    ),
    (
        "“{program}” is a path; only the bare names of read-only programs are allowed.",
        "„{program}“ ist ein Pfad; erlaubt sind nur die bloßen Namen lesender Programme.",
    ),
    (
        "Commands with sudo, su or doas never run.",
        "Befehle mit sudo, su oder doas laufen nie.",
    ),
    (
        "“{program}” is not on the list of read-only programs.",
        "„{program}“ steht nicht auf der Liste der lesenden Programme.",
    ),
    (
        "“{option}” is not allowed for {program}: it may change something.",
        "„{option}“ ist für {program} nicht erlaubt: es kann etwas ändern.",
    ),
    (
        "{program} needs --no-pager (a pager can run commands).",
        "{program} braucht --no-pager (ein Pager kann Befehle ausführen).",
    ),
    (
        "systemctl only with status, is-active, is-enabled, is-failed, list-units, list-unit-files, list-timers or show.",
        "systemctl nur mit status, is-active, is-enabled, is-failed, list-units, list-unit-files, list-timers oder show.",
    ),
    (
        "ip only to show addresses, routes, rules, links and neighbours.",
        "ip nur zum Anzeigen von Adressen, Routen, Regeln, Links und Nachbarn.",
    ),
    (
        "Paths that may lead to a device (/dev) are not allowed: opening some devices changes the system.",
        "Pfade, die zu einem Gerät führen können (/dev), sind nicht erlaubt: Manche Geräte verändern das System schon beim Öffnen.",
    ),
    // The folder
    ("This folder does not exist.", "Diesen Ordner gibt es nicht."),
    (
        "The whole file system cannot be the agent's folder.",
        "Das ganze Dateisystem kann nicht der Ordner des Agenten sein.",
    ),
    (
        "Only paths inside the folder, without “..” and hidden names, can be read.",
        "Lesbar sind nur Pfade im Ordner, ohne „..“ und versteckte Namen.",
    ),
    (
        "There is no such file in the folder.",
        "Diese Datei gibt es im Ordner nicht.",
    ),
    ("Not a regular file.", "Keine normale Datei."),
    (
        "A binary file is not sent.",
        "Eine Binärdatei wird nicht gesendet.",
    ),
    ("Could not be read: {error}", "Konnte nicht gelesen werden: {error}"),
];
