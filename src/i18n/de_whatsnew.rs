// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations ("What's new" card). Key = English text exactly as passed to `tr()`.
//! The release notes themselves (CHANGELOG.md) are English only.

pub const ENTRIES: &[(&str, &str)] = &[
    ("What's new", "Neuigkeiten"),
    (
        "The release notes are in English.",
        "Die Hinweise zu den Versionen sind auf Englisch.",
    ),
    ("Versions", "Versionen"),
    ("New", "Neu"),
    ("Older version", "Ältere Version"),
    ("Newer version", "Neuere Version"),
    ("All changes in this version", "Alle Änderungen dieser Version"),
    ("No notes for this version", "Zu dieser Version gibt es keine Hinweise."),
    (
        "Show automatically after updates",
        "Nach Updates automatisch zeigen",
    ),
    ("All changes on GitHub", "Alle Änderungen auf GitHub"),
    (
        "Show \"What's new\" after updates",
        "„Neuigkeiten“ nach Updates zeigen",
    ),
    // 3.1.0
    (
        "A calmer look, safer secrets, a better assistant",
        "Ein ruhigeres Aussehen, sicherere Geheimnisse, ein besserer Assistent",
    ),
    (
        "Settings apply as you change them, the vault and the AI assistant got new controls, and you choose the accent color and build your own color schemes.",
        "Einstellungen gelten sofort, Tresor und KI-Assistent haben neue Regler, und du wählst die Akzentfarbe und baust eigene Farbschemata.",
    ),
    ("Settings that save themselves", "Einstellungen, die sich selbst speichern"),
    (
        "Most settings apply at once, with \u{201c}Saved \u{b7} Undo\u{201d} and a reset for each option. Sensitive pages collect changes and ask before you leave.",
        "Die meisten Einstellungen gelten sofort, mit „Gespeichert · Rückgängig“ und einem Zurücksetzen je Option. Heikle Seiten sammeln Änderungen und fragen, bevor du sie verlässt.",
    ),
    ("Open settings", "Einstellungen öffnen"),
    ("Vault protection levels", "Schutzstufen für den Tresor"),
    (
        "Choose how strongly the vault is protected and when it locks again: on screen lock, when idle, or after a fixed time.",
        "Wähle, wie stark der Tresor geschützt ist und wann er sich wieder sperrt: bei Bildschirmsperre, im Leerlauf oder nach fester Zeit.",
    ),
    ("Open Secrets", "Geheimnisse öffnen"),
    ("AI assistant 2", "KI-Assistent 2"),
    (
        "The assistant reads your panes when it needs to. Reading is free, writing asks first. An autonomous mode and a panic button are there for the rest.",
        "Der Assistent liest deine Panes, wenn er es braucht. Lesen ist frei, Schreiben fragt vorher. Für den Rest gibt es einen Autonom-Modus und einen Panikknopf.",
    ),
    ("Plugin API 7.1", "Plugin-API 7.1"),
    (
        "Plugins can start Patina commands (with your confirmation), open file dialogs and show buttons and trees on their settings pages. Plugins for 7.0 keep working.",
        "Plugins können Patina-Befehle starten (mit deiner Bestätigung), Dateidialoge öffnen und auf ihren Einstellungsseiten Knöpfe und Bäume zeigen. Plugins für 7.0 laufen weiter.",
    ),
    ("Open plugins", "Plugins öffnen"),
    ("Accent color and theme editor", "Akzentfarbe und Theme-Editor"),
    (
        "Pick an accent color that stays readable in every scheme, or edit your own color scheme with a live preview and contrast checks.",
        "Wähle eine Akzentfarbe, die in jedem Schema lesbar bleibt, oder bearbeite dein eigenes Farbschema mit Live-Vorschau und Kontrastprüfung.",
    ),
    ("Choose a color", "Farbe wählen"),
    // 3.0.0
    (
        "The rebuild: Patina becomes modular",
        "Der Neubau: Patina wird modular",
    ),
    (
        "Everything is a module now, plugins dock at the same points as Patina itself, and you decide what goes where.",
        "Alles ist jetzt ein Modul, Plugins docken an denselben Stellen an wie Patina selbst, und du bestimmst, was wo steht.",
    ),
    ("Modules you can switch off", "Module zum Abschalten"),
    (
        "Assistant, file tree, case file, secrets, connection checks and more are modules with a switch of their own.",
        "Assistent, Dateibaum, Fallakte, Geheimnisse, Verbindungs-Checks und mehr sind Module mit eigenem Schalter.",
    ),
    ("Open modules", "Module öffnen"),
    (
        "Plugin API 7: WebAssembly and Lua",
        "Plugin-API 7: WebAssembly und Lua",
    ),
    (
        "Plugins get their own panes, fields in the pane header, marks in the terminal text and hover cards with buttons, each behind a right.",
        "Plugins bekommen eigene Panes, Felder im Pane-Kopf, Markierungen im Terminaltext und Hover-Karten mit Knöpfen, jedes hinter einem Recht.",
    ),
    ("Customise the bars", "Leisten anpassen"),
    (
        "Drag the items of the head bar, pane header and status bar where you want them, and place the sidebar views.",
        "Ziehe die Einträge von Kopfleiste, Pane-Kopf und Statusleiste dorthin, wo du sie haben willst, und platziere die Seitenleisten-Ansichten.",
    ),
    ("Start customise mode", "Anpassen-Modus starten"),
    (
        "Markdown, images, JSON, YAML, CSV and logs in a pane of their own, on this computer and over ssh, read only.",
        "Markdown, Bilder, JSON, YAML, CSV und Logs in einem eigenen Pane, lokal und per ssh, nur lesend.",
    ),
    ("Open a preview", "Vorschau öffnen"),
    ("Highlights", "Das Wichtigste"),
    ("Added", "Hinzugefügt"),
    ("Changed", "Geändert"),
    ("Deprecated", "Veraltet"),
    ("Removed", "Entfernt"),
    ("Fixed", "Behoben"),
    ("Security", "Sicherheit"),
    ("Known limitations", "Bekannte Einschränkungen"),
];
