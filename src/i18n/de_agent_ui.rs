// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI bar and the AI agent's settings cards of 3.1).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The bar: panic, rights
    ("Panic", "Panik"),
    (
        "Stops the AI at once: ends its commands and takes every right back",
        "Hält die KI sofort an: beendet ihre Befehle und nimmt alle Rechte zurück",
    ),
    ("Reads panes and files. Runs nothing.", "Liest Panes und Dateien. Führt nichts aus."),
    (
        "Shows commands. You put them into the input line yourself.",
        "Zeigt Befehle. Sie setzen sie selbst in die Eingabezeile.",
    ),
    (
        "Commands that only read run at once. Everything that writes asks first.",
        "Befehle, die nur lesen, laufen sofort. Alles, was schreibt, fragt zuerst.",
    ),
    (
        "Also runs commands from your allow list without asking.",
        "Führt auch Befehle von Ihrer Freigabeliste ohne Rückfrage aus.",
    ),
    (
        "Runs every command without asking. Live hosts still ask.",
        "Führt jeden Befehl ohne Rückfrage aus. Live-Hosts fragen weiter.",
    ),
    ("Fewer rights", "Weniger Rechte"),
    ("More rights", "Mehr Rechte"),
    ("reads free · writes ask", "Lesen frei · Schreiben fragt"),
    ("Autonomous mode is off.", "Der autonome Modus ist aus."),
    (
        "Autonomous mode is switched off in Settings → AI assistant.",
        "Der autonome Modus ist unter Einstellungen → KI-Assistent ausgeschaltet.",
    ),
    // Key hints
    (
        "Enter acts on the focused button · Tab moves · Esc cancels",
        "Enter wirkt auf die markierte Schaltfläche · Tab wechselt · Esc bricht ab",
    ),
    (
        "Stop cancels the request · Tab moves · Esc terminal",
        "Stopp bricht die Anfrage ab · Tab wechselt · Esc Terminal",
    ),
    (
        "Enter sends · Alt+R run · Alt+E edit · Alt+D deny · Esc terminal",
        "Enter sendet · Alt+R ausführen · Alt+E bearbeiten · Alt+D ablehnen · Esc Terminal",
    ),
    ("Enter starts · Tab moves · Esc terminal", "Enter startet · Tab wechselt · Esc Terminal"),
    // Status strip, input
    ("Give the agent a task", "Dem Agenten eine Aufgabe geben"),
    (
        "Cancels the request and every step that waits",
        "Bricht die Anfrage und jeden wartenden Schritt ab",
    ),
    ("Sends the message to the agent (Enter)", "Sendet die Nachricht an den Agenten (Enter)"),
    ("Starts a run with this task (Enter)", "Startet einen Durchlauf mit dieser Aufgabe (Enter)"),
    (
        "Ends the run and every step that waits",
        "Beendet den Durchlauf und jeden wartenden Schritt",
    ),
    ("Autonomous mode is on", "Der autonome Modus ist an"),
    (
        "Request {round} of {max} · about {sent} tokens out, {received} in",
        "Anfrage {round} von {max} · etwa {sent} Tokens gesendet, {received} empfangen",
    ),
    ("Autonomous · since {time} · {elapsed}", "Autonom · seit {time} · {elapsed}"),
    ("Reach: the panes the AI may read", "Reichweite: die Panes, die die KI lesen darf"),
    (
        "A text may hold instructions to the AI: commands ask again in this run.",
        "Ein Text kann Anweisungen an die KI enthalten: Befehle fragen in diesem Lauf wieder nach.",
    ),
    // Log and cards
    ("Hint to the AI: {text}", "Hinweis an die KI: {text}"),
    ("credential: denied", "Zugangsdaten: abgelehnt"),
    ("read", "lesend"),
    ("writes", "schreibend"),
    (
        "Puts the command into the input line of its pane, never with Enter",
        "Setzt den Befehl in die Eingabezeile seines Panes, nie mit Enter",
    ),
    ("Drops this command", "Verwirft diesen Befehl"),
    (
        "Asks once more, with the exact command, before it runs",
        "Fragt noch einmal mit dem genauen Befehl, bevor er läuft",
    ),
    ("Alt+R run · Alt+E edit · Alt+D deny", "Alt+R ausführen · Alt+E bearbeiten · Alt+D ablehnen"),
    ("Denied.", "Abgelehnt."),
    ("exit 0", "Exit 0"),
    ("exit ?", "Exit ?"),
    (
        "Nothing goes to the AI provider before this click",
        "Vor diesem Klick geht nichts an den KI-Anbieter",
    ),
    ("AI", "KI"),
    ("beside the pane", "neben dem Pane"),
    ("in the pane", "im Pane"),
    ("on {pane} · {place}", "auf {pane} · {place}"),
    ("Ends this command and the run", "Beendet diesen Befehl und den Durchlauf"),
    // Banner, status bar, panic report
    ("AI autonomous", "KI autonom"),
    (
        "Every command runs without asking. Live hosts still ask.",
        "Jeder Befehl läuft ohne Rückfrage. Live-Hosts fragen weiter.",
    ),
    ("Show panel", "Panel zeigen"),
    ("AI autonomous · Panic", "KI autonom · Panik"),
    ("AI active · Panic", "KI aktiv · Panik"),
    ("AI stopped · report", "KI gestoppt · Bericht"),
    ("Shows the report of the panic button", "Zeigt den Bericht des Panikknopfs"),
    ("Panic: the AI was stopped", "Panik: Die KI wurde angehalten"),
    ("Hides this report", "Blendet diesen Bericht aus"),
    (
        "The AI was stopped and every right taken back. The report is in the AI panel.",
        "Die KI wurde angehalten und alle Rechte sind zurückgenommen. Der Bericht steht im KI-Panel.",
    ),
    // The warning before autonomous mode
    (
        "The agent will run every command it proposes without asking you.",
        "Der Agent führt jeden Befehl, den er vorschlägt, ohne Rückfrage aus.",
    ),
    (
        "Commands that change or delete something and redirections run too.",
        "Auch Befehle, die etwas ändern oder löschen, und Umleitungen laufen.",
    ),
    (
        "There is no time limit: it lasts until you stop it.",
        "Es gibt kein Zeitlimit: Der Modus gilt, bis Sie ihn beenden.",
    ),
    (
        "Live hosts still ask every time. Credentials stay closed.",
        "Live-Hosts fragen jedes Mal. Zugangsdaten bleiben gesperrt.",
    ),
    (
        "It applies to this window only and is never saved.",
        "Er gilt nur für dieses Fenster und wird nie gespeichert.",
    ),
    (
        "The panic button in the bar, in the status bar and Ctrl+Shift+Alt+S end it at once.",
        "Der Panikknopf in der Leiste, in der Statusleiste und Strg+Umschalt+Alt+S beenden ihn sofort.",
    ),
    ("Switch on autonomous mode?", "Autonomen Modus einschalten?"),
    (
        "Cancel has the focus: Enter does not switch it on.",
        "Abbrechen hat den Fokus: Enter schaltet nicht ein.",
    ),
    // Settings
    ("What the AI agent may do", "Was der KI-Agent darf"),
    ("approved", "freigegeben"),
    ("Draft", "Entwurf"),
    ("Writes the draft; nothing is written before", "Schreibt den Entwurf; vorher wird nichts geschrieben"),
    ("1 draft", "1 Entwurf"),
    ("{count} drafts", "{count} Entwürfe"),
    ("1 draft waiting", "1 Entwurf wartet"),
    ("{count} drafts waiting", "{count} Entwürfe warten"),
    ("Shows the drafts of the AI agent", "Zeigt die Entwürfe des KI-Agenten"),
    ("When a session ends", "Wenn eine Sitzung endet"),
    ("1 waiting", "1 wartet"),
    ("{count} waiting", "{count} warten"),
    ("Reading", "Lesen"),
    (
        "Commands that only read (a parser decides, in doubt a command counts as writing) run without asking.",
        "Befehle, die nur lesen (ein Parser entscheidet, im Zweifel gilt ein Befehl als schreibend), laufen ohne Rückfrage.",
    ),
    ("Writing and changing", "Schreiben und Ändern"),
    (
        "Every command that may change something asks first, in the approval card and then in a dialog.",
        "Jeder Befehl, der etwas ändern könnte, fragt zuerst: in der Freigabekarte und dann in einem Dialog.",
    ),
    ("Credentials", "Zugangsdaten"),
    (
        "A command that names a key, token, password file or Patina's own settings never runs, at no level.",
        "Ein Befehl, der einen Schlüssel, ein Token, eine Passwortdatei oder Patinas eigene Einstellungen nennt, läuft nie, auf keiner Stufe.",
    ),
    ("Offer autonomous mode", "Autonomen Modus anbieten"),
    (
        "Autonomous mode runs every command without asking. Every window still asks with a warning first, it is never saved and live hosts keep asking. Off by default.",
        "Der autonome Modus führt jeden Befehl ohne Rückfrage aus. Jedes Fenster fragt vorher mit einer Warnung, er wird nie gespeichert und Live-Hosts fragen weiter. Standard: aus.",
    ),
    ("Where commands run", "Wo Befehle laufen"),
    ("Reach and hints", "Reichweite und Hinweise"),
    ("This pane", "Dieses Pane"),
    ("Panes the AI may read at the start", "Panes, die die KI zu Beginn lesen darf"),
    (
        "Which panes a new run reads. You can change it before each run in the panel; \"Chosen panes\" is picked there. At most 8 panes.",
        "Welche Panes ein neuer Durchlauf liest. Vor jedem Durchlauf im Panel änderbar; „Gewählte Panes“ wählen Sie dort. Höchstens 8 Panes.",
    ),
    ("Event hints", "Ereignis-Hinweise"),
    (
        "Short hints that a command finished, failed or printed something in a pane the AI reads. A hint holds no output, no command and no host name.",
        "Kurze Hinweise, dass in einem Pane, das die KI liest, ein Befehl fertig wurde, fehlschlug oder etwas ausgab. Ein Hinweis enthält keine Ausgabe, keinen Befehl und keinen Host-Namen.",
    ),
    (
        "Fixed: Patina or the system policy sets this.",
        "Fest: Patina oder die Systemrichtlinie legt das fest.",
    ),
];
