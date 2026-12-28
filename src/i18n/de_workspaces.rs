// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (workspaces: the file, switching, the palette, the settings section and
//! the export). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The model and the file (workspaces.rs)
    ("layout “{name}”", "Layout „{name}“"),
    ("1 host entry", "1 Host-Eintrag"),
    ("{count} host entries", "{count} Host-Einträge"),
    ("1 snippet", "1 Snippet"),
    ("{count} snippets", "{count} Snippets"),
    ("empty", "leer"),
    (
        "Another workspace already has this name.",
        "Ein anderer Arbeitsbereich hat bereits diesen Namen.",
    ),
    (
        "There are already {count} workspaces; delete one first.",
        "Es gibt bereits {count} Arbeitsbereiche; lösche zuerst einen.",
    ),
    (
        "not a valid host name or user@host",
        "kein gültiger Hostname und kein gültiges benutzer@host",
    ),
    (
        "a name that is too long or holds control characters",
        "ein Name, der zu lang ist oder Steuerzeichen enthält",
    ),
    ("too many entries (at most 64)", "zu viele Einträge (höchstens 64)"),
    (
        "a layout, host list or snippet name that is not valid",
        "ein ungültiger Layout-, Hostlisten- oder Snippet-Name",
    ),
    (
        "an environment variable that is not allowed",
        "eine Umgebungsvariable, die nicht erlaubt ist",
    ),
    ("too many entries", "zu viele Einträge"),
    (
        "The workspaces file has lines that were not understood; they are ignored ({count}).",
        "Die Datei der Arbeitsbereiche hat Zeilen, die nicht verstanden wurden; sie werden ignoriert ({count}).",
    ),
    (
        "The workspaces file has unknown sections or settings; they are ignored ({count}).",
        "Die Datei der Arbeitsbereiche hat unbekannte Abschnitte oder Einstellungen; sie werden ignoriert ({count}).",
    ),
    (
        "Workspaces ignored because of problems in the workspaces file: {count} ({reasons}).",
        "Wegen Problemen in der Datei der Arbeitsbereiche ignorierte Arbeitsbereiche: {count} ({reasons}).",
    ),
    (
        "There are more than {count} workspaces; the rest is ignored.",
        "Es gibt mehr als {count} Arbeitsbereiche; der Rest wird ignoriert.",
    ),
    (
        "The workspaces file could not be read: {error}",
        "Die Datei der Arbeitsbereiche konnte nicht gelesen werden: {error}",
    ),
    (
        "The workspaces file could not be understood; the workspaces stay as they are.",
        "Die Datei der Arbeitsbereiche konnte nicht verstanden werden; die Arbeitsbereiche bleiben, wie sie sind.",
    ),
    // Saving (config.rs)
    (
        "The workspaces file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Datei der Arbeitsbereiche hatte Inhalte, die Patina nicht behalten konnte; die vorige Fassung wurde als {path} gesichert.",
    ),
    (
        "Workspaces could not be saved: {error}",
        "Arbeitsbereiche konnten nicht gespeichert werden: {error}",
    ),
    (
        "Workspaces were not saved: the workspaces file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Arbeitsbereiche wurden nicht gespeichert: Die Datei der Arbeitsbereiche hat Inhalte, die Patina nicht behalten kann, und {path} enthält bereits eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    // The running app (workspaces_app.rs, palette_entries.rs, keymap.rs)
    ("Switch workspace…", "Arbeitsbereich wechseln …"),
    ("Switch to workspace: {name}", "Zu Arbeitsbereich wechseln: {name}"),
    ("Leave workspace “{name}”", "Arbeitsbereich „{name}“ verlassen"),
    (
        "Save current as workspace…",
        "Aktuelles als Arbeitsbereich speichern …",
    ),
    ("active", "aktiv"),
    (
        "The workspace “{name}” no longer exists.",
        "Den Arbeitsbereich „{name}“ gibt es nicht mehr.",
    ),
    (
        "The host list “{name}” no longer exists.",
        "Die Hostliste „{name}“ gibt es nicht mehr.",
    ),
    ("Workspace “{name}” is active.", "Arbeitsbereich „{name}“ ist aktiv."),
    (
        "No workspace is active: all snippets are offered, new shells get no workspace variables.",
        "Kein Arbeitsbereich ist aktiv: Alle Snippets werden angeboten, neue Shells bekommen keine Variablen eines Arbeitsbereichs.",
    ),
    (
        "The workspaces file is full: 1 workspace was not saved.",
        "Die Datei der Arbeitsbereiche ist voll: 1 Arbeitsbereich wurde nicht gespeichert.",
    ),
    (
        "The workspaces file is full: {count} workspaces were not saved.",
        "Die Datei der Arbeitsbereiche ist voll: {count} Arbeitsbereiche wurden nicht gespeichert.",
    ),
    (
        "The workspaces file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Datei der Arbeitsbereiche wurde auf der Festplatte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    // -- settings section (settings_workspaces.rs)
    ("Workspace", "Arbeitsbereich"),
    ("Workspaces", "Arbeitsbereiche"),
    ("New workspace", "Neuer Arbeitsbereich"),
    ("Delete this workspace?", "Diesen Arbeitsbereich löschen?"),
    ("Workspace “{name}”", "Arbeitsbereich „{name}“"),
    ("e.g. Lab", "z. B. Labor"),
    ("In each workspace", "In jedem Arbeitsbereich"),
    (
        "No workspaces yet. Add one here or use “Save current as workspace…” in the command palette (Ctrl+Shift+P).",
        "Noch keine Arbeitsbereiche. Lege hier einen an oder nutze „Aktuelles als Arbeitsbereich speichern …“ in der Befehlspalette (Strg+Umschalt+P).",
    ),
    (
        "A workspace opens its layout next to the tabs there are, puts its hosts into the “Open hosts” dialog (nothing connects before you press Open), offers only its snippets and gives new local shells its environment variables. Switch with Ctrl+Shift+Alt+W.",
        "Ein Arbeitsbereich öffnet sein Layout neben den vorhandenen Tabs, trägt seine Hosts in den Dialog „Hosts öffnen“ ein (nichts verbindet sich, bevor du auf Öffnen drückst), bietet nur seine Snippets an und gibt neuen lokalen Shells seine Umgebungsvariablen. Wechseln mit Strg+Umschalt+Alt+W.",
    ),
    (
        "The list is applied once every line is valid.",
        "Die Liste wird übernommen, sobald jede Zeile gültig ist.",
    ),
    (
        "Its tabs open next to the ones there are when you switch to the workspace.",
        "Seine Tabs öffnen sich neben den vorhandenen, wenn du zum Arbeitsbereich wechselst.",
    ),
    (
        "One host or user@host per line. They fill the “Open hosts” dialog; nothing connects before you press Open.",
        "Ein Host oder benutzer@host pro Zeile. Sie füllen den Dialog „Hosts öffnen“; nichts verbindet sich, bevor du auf Öffnen drückst.",
    ),
    (
        "One host list name per line; their hosts join the ones above.",
        "Ein Hostlisten-Name pro Zeile; ihre Hosts kommen zu den obigen hinzu.",
    ),
    (
        "One snippet name per line: only these are offered while the workspace is active. Empty: all snippets.",
        "Ein Snippet-Name pro Zeile: Nur diese werden angeboten, solange der Arbeitsbereich aktiv ist. Leer: alle Snippets.",
    ),
    (
        "1 snippet named here does not exist.",
        "1 hier genanntes Snippet gibt es nicht.",
    ),
    (
        "{count} snippets named here do not exist.",
        "{count} hier genannte Snippets gibt es nicht.",
    ),
    (
        "One NAME=value per line, for new local shells started while the workspace is active. Plain text: do not store secrets here.",
        "Ein NAME=Wert pro Zeile, für neue lokale Shells, die gestartet werden, solange der Arbeitsbereich aktiv ist. Klartext: Speichere hier keine Geheimnisse.",
    ),
    // -- export and import (transfer/)
    (
        "1 workspace names host lists marked “Only on this device” or their hosts and is left out.",
        "1 Arbeitsbereich nennt Hostlisten mit „Nur auf diesem Gerät“ oder deren Hosts und wird weggelassen.",
    ),
    (
        "{count} workspaces name host lists marked “Only on this device” or their hosts and are left out.",
        "{count} Arbeitsbereiche nennen Hostlisten mit „Nur auf diesem Gerät“ oder deren Hosts und werden weggelassen.",
    ),
    (
        "1 workspace does not fit and is left out.",
        "1 Arbeitsbereich passt nicht mehr hinein und wird weggelassen.",
    ),
    (
        "{count} workspaces do not fit and are left out.",
        "{count} Arbeitsbereiche passen nicht mehr hinein und werden weggelassen.",
    ),
    (
        "Environment variables of workspaces are not exported; local ones are kept.",
        "Umgebungsvariablen von Arbeitsbereichen werden nicht exportiert; die lokalen bleiben erhalten.",
    ),
];
