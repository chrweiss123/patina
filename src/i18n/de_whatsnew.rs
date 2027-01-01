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
    ("Open the vault", "Tresor öffnen"),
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
    ("More comfort every day", "Mehr Komfort im Alltag"),
    (
        "The settings are sorted into nine groups, the context menu knows the host you clicked, the password manager is one table, and updates and help are easy to reach.",
        "Die Einstellungen sind in neun Gruppen sortiert, das Kontextmenü kennt den angeklickten Host, der Passwortmanager ist eine Tabelle, und Updates und Hilfe sind schnell erreichbar.",
    ),
    ("Settings in nine groups", "Einstellungen in neun Gruppen"),
    (
        "Every page has its place, every card a title. \u{201c}\u{22ef}\u{201d} resets a whole card; the reset of each option stays.",
        "Jede Seite hat ihren Platz, jede Karte einen Titel. \u{201e}\u{22ef}\u{201c} setzt eine ganze Karte zurück; das Zurücksetzen pro Option bleibt.",
    ),
    ("The password manager as a table", "Der Passwortmanager als Tabelle"),
    (
        "The vault, KeePass, Bitwarden and the keyring in one list: filter, search, sort, copy with one click, one-time codes. A KeePass file can open with the vault.",
        "Tresor, KeePass, Bitwarden und Schlüsselbund in einer Liste: filtern, suchen, sortieren, mit einem Klick kopieren, Einmalcodes. Eine KeePass-Datei kann sich mit dem Tresor öffnen.",
    ),
    ("Open the password manager", "Passwortmanager öffnen"),
    ("A context menu that knows the host", "Ein Kontextmenü, das den Host kennt"),
    (
        "What fits the click comes first, the host you clicked has its own section, the rest opens in groups. \u{201c}Customize menu\u{2026}\u{201d} hides what you do not need.",
        "Was zum Klick passt, steht oben, der angeklickte Host hat einen eigenen Abschnitt, der Rest öffnet sich in Gruppen. \u{201e}Menü anpassen \u{2026}\u{201c} blendet aus, was du nicht brauchst.",
    ),
    ("Context menu settings", "Kontextmenü-Einstellungen"),
    ("Updates and help", "Updates und Hilfe"),
    (
        "Updates show their progress and the signature check; \u{201c}Report a problem\u{201d} builds a cleaned report that you check before it goes anywhere.",
        "Updates zeigen ihren Fortschritt und die Signaturprüfung; \u{201e}Problem melden\u{201c} erstellt einen bereinigten Bericht, den du prüfst, bevor er irgendwohin geht.",
    ),
    ("Open updates", "Updates öffnen"),
    ("Know the host before you type", "Den Host kennen, bevor du tippst"),
    (
        "A Linux host can show its state on the host card, Open SSH pane keeps what you typed, hosts get a note editor, and the password table and the updates got a polish.",
        "Ein Linux-Host zeigt seinen Zustand auf der Host-Karte, \u{201e}SSH-Pane öffnen\u{201c} behält, was du getippt hast, Hosts bekommen einen Notiz-Editor, und Passworttabelle und Updates sind überarbeitet.",
    ),
    ("System state when connecting", "Systemzustand beim Verbinden"),
    (
        "Failed services, full file systems, load and a needed reboot on the host card, from one read-only command. Off by default; you name the hosts.",
        "Fehlgeschlagene Dienste, volle Dateisysteme, Last und ein nötiger Neustart auf der Host-Karte, aus einem einzigen lesenden Befehl. Standardmäßig aus; du nennst die Hosts.",
    ),
    ("Open connection checks", "Verbindungsprüfungen öffnen"),
    ("Open SSH pane keeps your options", "\u{201e}SSH-Pane öffnen\u{201c} behält deine Optionen"),
    (
        "In a pane where you typed ssh, the new pane takes over port, user, jump hosts and identity file. Nothing goes through a shell.",
        "In einem Pane, in dem du ssh getippt hast, übernimmt das neue Pane Port, Benutzer, Sprungserver und Identitätsdatei. Nichts läuft durch eine Shell.",
    ),
    ("A host note editor", "Ein Editor für Host-Notizen"),
    (
        "Write a Markdown note for a host in an editor of its own: Ctrl+S saves, Esc closes. It shows on the host card when a pane of that host opens.",
        "Schreibe eine Markdown-Notiz für einen Host in einem eigenen Editor: Strg+S speichert, Esc schließt. Sie erscheint auf der Host-Karte, wenn ein Pane dieses Hosts öffnet.",
    ),
    ("A password table that fits", "Eine Passworttabelle, die passt"),
    (
        "Long URLs are shortened, the whole address is the tooltip, and the columns you choose are kept. Presentation mode hides the tooltip.",
        "Lange URLs werden gekürzt, die ganze Adresse steht im Tooltip, und die gewählten Spalten bleiben erhalten. Der Präsentationsmodus blendet den Tooltip aus.",
    ),
    ("Safer updates and reports", "Sicherere Updates und Berichte"),
    (
        "The update check follows redirects only to GitHub release hosts. \u{201c}Report a problem\u{201d} masks more: folders, saved host names, MAC addresses, keys in links.",
        "Die Update-Prüfung folgt Weiterleitungen nur zu den GitHub-Release-Hosts. \u{201e}Problem melden\u{201c} maskiert mehr: Ordner, gespeicherte Hostnamen, MAC-Adressen, Schlüssel in Links.",
    ),

];
