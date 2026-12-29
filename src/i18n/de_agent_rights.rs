// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI agent 2.2: rights, reach, progress, autonomous mode).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Allow list", "Cancel",
//! "Put into input", "Skip", "Run…", "Stopped", "Stopped.", "Pane: {pane}", "All panes",
//! "1 pane", "{count} panes", "Rights" (de_plugin_ui).

pub const ENTRIES: &[(&str, &str)] = &[
    // Context menu
    ("AI assistance for this pane", "KI-Assistenz für dieses Pane"),
    // Rights
    ("Read only", "Nur lesen"),
    ("Suggest", "Vorschlagen"),
    ("Run after approval", "Ausführen nach Freigabe"),
    ("Autonomous", "Autonom"),
    ("Forbidden agent rights", "Verbotene Agentenrechte"),
    (
        "Not offered with the rights “Read only”.",
        "Mit den Rechten „Nur lesen“ nicht angeboten.",
    ),
    (
        "The agent proposed commands; with the rights “Read only” they are not offered.",
        "Der Agent hat Befehle vorgeschlagen; mit den Rechten „Nur lesen“ werden sie nicht angeboten.",
    ),
    (
        "Live host: this command needs your approval.",
        "Live-Host: Dieser Befehl braucht deine Freigabe.",
    ),
    (
        "Click into the pane {pane} first.",
        "Klicke zuerst in das Pane {pane}.",
    ),
    // Autonomous mode
    ("Switch on autonomous mode?", "Autonomen Modus einschalten?"),
    (
        "For 15 minutes the agent runs the read-only commands it proposes without asking you, and sends their output to the AI provider by itself. On a live host every command still needs your approval. The panes of the run show a red mark while it lasts; Stop ends it at once.",
        "15 Minuten lang führt der Agent die lesenden Befehle, die er vorschlägt, ohne Rückfrage aus und sendet ihre Ausgabe selbst an den KI-Anbieter. Auf einem Live-Host braucht jeder Befehl weiter deine Freigabe. Die Panes des Durchlaufs tragen solange eine rote Markierung; Stoppen beendet ihn sofort.",
    ),
    ("Switch on for 15 minutes", "Für 15 Minuten einschalten"),
    (
        "Autonomous mode is on for 15 minutes: read-only commands run without asking, but never on a live host.",
        "Der autonome Modus ist 15 Minuten an: Lesende Befehle laufen ohne Rückfrage, aber nie auf einem Live-Host.",
    ),
    (
        "Autonomous mode has ended; every command needs your approval again.",
        "Der autonome Modus ist zu Ende; jeder Befehl braucht wieder deine Freigabe.",
    ),
    ("Autonomous: {minutes} min left", "Autonom: noch {minutes} Min."),
    ("AI autonomous • {minutes} min left", "KI autonom • noch {minutes} Min."),
    // Reach
    ("Reach", "Reichweite"),
    ("This pane", "Dieses Pane"),
    ("Chosen panes", "Gewählte Panes"),
    ("Choose at least one pane.", "Wähle mindestens ein Pane."),
    ("For {pane}:", "Für {pane}:"),
    // Progress
    (
        "{activity} · request {round} of {max} · about {sent} tokens sent, {received} received",
        "{activity} · Anfrage {round} von {max} · etwa {sent} Tokens gesendet, {received} empfangen",
    ),
    ("Waiting for the model", "Wartet auf das Modell"),
    ("The model answers", "Das Modell antwortet"),
    ("Reading files", "Liest Dateien"),
    ("A command runs", "Ein Befehl läuft"),
    ("Waiting for you", "Wartet auf dich"),
    ("Ready", "Bereit"),
    (
        "The window has {count} panes; the agent works in the first {max}, the focused one first.",
        "Das Fenster hat {count} Panes; der Agent arbeitet in den ersten {max}, das fokussierte zuerst.",
    ),
    (
        "The command holds letters beyond ASCII, and the shell in this pane does not take pasted text as it is (no bracketed paste): it might read them as editing keys. Nothing was sent.",
        "Der Befehl enthält Zeichen außerhalb von ASCII, und die Shell in diesem Pane nimmt eingefügten Text nicht unverändert an (kein Bracketed Paste): Sie könnte sie als Bearbeitungstasten lesen. Es wurde nichts gesendet.",
    ),
    (
        "Not sent: the text holds letters beyond ASCII, and the shell does not take pasted text as it is (no bracketed paste), so it might read them as editing keys.",
        "Nicht gesendet: Der Text enthält Zeichen außerhalb von ASCII, und die Shell nimmt eingefügten Text nicht unverändert an (kein Bracketed Paste), sie könnte sie also als Bearbeitungstasten lesen.",
    ),
    ("At most {max} panes can be chosen.", "Höchstens {max} Panes lassen sich wählen."),
    // Prompt injection
    (
        "{what}: this text may contain instructions to the AI (possible prompt injection). It was sent as data; from now on every command of this run needs your approval.",
        "{what}: Dieser Text enthält womöglich Anweisungen an die KI (mögliche Prompt-Injection). Er wurde als Daten gesendet; ab jetzt braucht jeder Befehl dieses Durchlaufs deine Freigabe.",
    ),
];
