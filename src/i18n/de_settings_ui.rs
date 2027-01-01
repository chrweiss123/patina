// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the settings dialog of 3.1: navigation, page descriptions, the save
//! rules). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Relay & sharing", "Relay & Teilen"),
    (
        "Start, updates, notifications and everyday behaviour.",
        "Start, Updates, Benachrichtigungen und das tägliche Verhalten.",
    ),
    (
        "Saved arrangements of tabs and panes, and workspaces.",
        "Gespeicherte Anordnungen von Tabs und Panes sowie Arbeitsbereiche.",
    ),
    (
        "Colour scheme, accent, font and window look.",
        "Farbschema, Akzent, Schrift und Aussehen des Fensters.",
    ),
    (
        "The performance meter in the status bar.",
        "Die Leistungsanzeige in der Statusleiste.",
    ),
    (
        "Scrollback, cursor, bell, selection and the input editor.",
        "Verlauf, Cursor, Glocke, Auswahl und der Eingabe-Editor.",
    ),
    (
        "Shells, environments and colours per profile.",
        "Shells, Umgebungen und Farben je Profil.",
    ),
    (
        "Keyboard shortcuts and their conflicts.",
        "Tastenkürzel und ihre Konflikte.",
    ),
    (
        "Host lists, broadcast to several panes and checks when connecting.",
        "Hostlisten, Broadcast an mehrere Panes und Checks beim Verbinden.",
    ),
    (
        "SSH tunnels that start with a host or on demand.",
        "SSH-Tunnel, die mit einem Host oder auf Abruf starten.",
    ),
    (
        "VPN profiles and when they connect.",
        "VPN-Profile und wann sie verbinden.",
    ),
    (
        "Paired devices, relays and sharing of sessions.",
        "Gekoppelte Geräte, Relays und das Teilen von Sitzungen.",
    ),
    (
        "What the system policy of your administrator holds.",
        "Was die Systemrichtlinie deiner Administration festlegt.",
    ),
    (
        "Answers given to plugins and the AI, and the audit log.",
        "Antworten an Plugins und die KI sowie das Prüfprotokoll.",
    ),
    (
        "Text and commands you insert with a key or the palette.",
        "Text und Befehle, die du per Taste oder Palette einfügst.",
    ),
    (
        "Actions that run when output matches a pattern.",
        "Aktionen, die laufen, wenn die Ausgabe zu einem Muster passt.",
    ),
    (
        "Small comforts: copying, selection, dimming and more.",
        "Kleine Annehmlichkeiten: Kopieren, Auswahl, Abdunkeln und mehr.",
    ),
    (
        "Libraries of snippets and runbooks shared with a team.",
        "Bibliotheken mit Snippets und Runbooks, die ein Team teilt.",
    ),
    (
        "Installed plugins, their rights and repositories.",
        "Installierte Plugins, ihre Rechte und Repositories.",
    ),
    (
        "Switch parts of Patina on or off.",
        "Teile von Patina ein- oder ausschalten.",
    ),
    (
        "Program-wide options for experts and the tool check.",
        "Programmweite Optionen für Fortgeschrittene und der Werkzeug-Check.",
    ),
    (
        "Export and import your settings.",
        "Einstellungen exportieren und importieren.",
    ),
    ("Changes apply immediately.", "Änderungen gelten sofort."),
    (
        "Sensitive page: setting changes wait for “Apply”; actions ask on their own.",
        "Heikle Seite: Änderungen an Einstellungen warten auf „Übernehmen“; Aktionen fragen selbst nach.",
    ),
    ("Unsaved changes", "Ungespeicherte Änderungen"),
    (
        "On the page “{page}” {changes} not applied yet. What should happen to them?",
        "Auf der Seite „{page}“ {changes} noch nicht übernommen. Was soll damit passieren?",
    ),
    ("1 change is", "ist 1 Änderung"),
    ("{count} changes are", "sind {count} Änderungen"),
    (
        "Appears when you close the settings or switch to another page.",
        "Erscheint beim Schließen der Einstellungen und beim Wechsel auf eine andere Seite.",
    ),
    (
        "changed (not applied yet)",
        "geändert (noch nicht übernommen)",
    ),
    ("Applied: {changes}", "Übernommen: {changes}"),
    ("Saved: {what}", "Gespeichert: {what}"),
    ("{count} settings", "{count} Einstellungen"),
    ("on", "an"),
    ("off", "aus"),
    ("Take answer back", "Antwort zurücknehmen"),
    // The navigation of 3.2: eight main entries and "Advanced".
    ("Snippets & automation", "Snippets & Automatisierung"),
    ("Password manager", "Passwortmanager"),
    ("Plugins & modules", "Plugins & Module"),
    ("Theme editor", "Theme-Editor"),
    ("Layouts & workspaces", "Layouts & Arbeitsbereiche"),
    ("Entries & sources", "Einträge & Quellen"),
    ("Scripts & access", "Skripte & Zugriffe"),
    ("Providers & models", "Anbieter & Modelle"),
    ("Rights & autonomous mode", "Rechte & Autonom-Modus"),
    ("Classification", "Einstufung"),
    ("Rights & log", "Rechte & Protokoll"),
    (
        "Set up an AI provider first (AI assistant › Providers & models).",
        "Richte zuerst einen KI-Anbieter ein (KI-Assistent › Anbieter & Modelle).",
    ),
    (
        "Which hosts are checked, how often, and which checks run.",
        "Welche Hosts geprüft werden, wie oft und mit welchen Checks.",
    ),
    ("What presentation mode masks on the screen.", "Was der Präsentationsmodus auf dem Bildschirm verdeckt."),
    (
        "The entries of all unlocked sources: search, copy, details; the sources themselves.",
        "Die Einträge aller entsperrten Quellen: suchen, kopieren, Details; und die Quellen selbst.",
    ),
    ("The vault: unlock, protection and backups.", "Der Tresor: entsperren, Schutz und Sicherungen."),
    (
        "Which scripts may read secrets, and how they ask.",
        "Welche Skripte Secrets lesen dürfen und wie sie fragen.",
    ),
    ("Providers, models and the semantic search.", "Anbieter, Modelle und die semantische Suche."),
    (
        "What the AI agent may do, where it runs and its autonomous mode.",
        "Was der KI-Agent darf, wo er läuft, und sein Autonom-Modus.",
    ),
    (
        "How data is classified before it reaches the AI.",
        "Wie Daten eingestuft werden, bevor sie die KI erreichen.",
    ),
    // About Patina (System page)
    ("About Patina", "Über Patina"),
    ("Version", "Version"),
    ("Licence", "Lizenz"),
    (
        "The licences of the crates used are in THIRDPARTY.md.",
        "Die Lizenzen der verwendeten Crates stehen in THIRDPARTY.md.",
    ),
    ("Fonts", "Schriften"),
    (
        "Each under its own licence (SIL Open Font License, Bitstream Vera).",
        "Jede unter ihrer eigenen Lizenz (SIL Open Font License, Bitstream Vera).",
    ),
    ("Icons", "Symbole"),
    ("Hugeicons Free, MIT License.", "Hugeicons Free, MIT-Lizenz."),
    ("Reset this card", "Diese Karte zurücksetzen"),
    ("Card menu", "Kartenmenü"),
    ("How it works", "So funktioniert es"),
    ("Notes", "Hinweise"),
    ("More options", "Weitere Optionen"),
    ("Header bar", "Kopfleiste"),
    ("Plugin system", "Plugin-System"),
    ("AI provider", "KI-Anbieter"),
    ("Provider", "Anbieter"),
    ("Language and start", "Sprache & Start"),
    ("Interface", "Oberfläche"),
    ("Backups", "Sicherungen"),
    ("Clipboard", "Zwischenablage"),
    ("Script access", "Skriptzugriff"),
    ("Checks in the background", "Prüfungen im Hintergrund"),
];
