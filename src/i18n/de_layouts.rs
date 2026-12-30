// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (saved layouts). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Palette, menu at "+", settings page
    ("Layouts", "Layouts"),
    ("Saved layout", "Gespeichertes Layout"),
    ("Saved layouts", "Gespeicherte Layouts"),
    ("Open layout: {name}", "Layout öffnen: {name}"),
    ("Save tab as layout…", "Tab als Layout speichern …"),
    ("Save window as layout…", "Fenster als Layout speichern …"),
    ("Window", "Fenster"),
    ("New layout", "Neues Layout"),
    ("1 tab", "1 Tab"),
    ("{count} tabs", "{count} Tabs"),
    ("1 pane", "1 Pane"),
    ("{count} panes", "{count} Panes"),
    ("start layout", "Startlayout"),
    ("Layout “{name}”", "Layout „{name}“"),
    ("Contains {summary}.", "Enthält {summary}."),
    ("Delete this layout?", "Dieses Layout löschen?"),
    (
        "Another layout already has this name.",
        "Ein anderes Layout hat schon diesen Namen.",
    ),
    (
        "Shown in the palette and the menu at “+”. Must be different from the other names.",
        "Wird in der Befehlspalette und im Menü bei „+“ angezeigt. Muss sich von den anderen Namen unterscheiden.",
    ),
    (
        "No layouts yet. Save a tab or the whole window from the command palette (Ctrl+Shift+P): “Save tab as layout…” or “Save window as layout…”.",
        "Noch keine Layouts. Speichere einen Tab oder das ganze Fenster über die Befehlspalette (Strg+Umschalt+P): „Tab als Layout speichern …“ oder „Fenster als Layout speichern …“.",
    ),
    (
        "Open a layout from the command palette or the menu at “+”: its tabs open next to the ones there are. Host panes keep only host and user name and open disconnected; nothing connects by itself.",
        "Öffne ein Layout über die Befehlspalette oder das Menü bei „+“: Seine Tabs öffnen sich neben den vorhandenen. Host-Panes behalten nur Host- und Benutzernamen und öffnen getrennt; nichts verbindet sich von selbst.",
    ),
    // Start
    ("When Patina starts", "Beim Start von Patina"),
    ("On start", "Beim Start"),
    ("Last session", "Letzte Sitzung"),
    ("Start layout", "Startlayout"),
    ("Both", "Beides"),
    ("Open at start", "Beim Start öffnen"),
    (
        "Start layout: only the start layout. Both: the start layout, then the other tabs of the last session. Starting Patina again while it runs opens one new window with a fresh tab.",
        "Startlayout: nur das Startlayout. Beides: das Startlayout, dann die übrigen Tabs der letzten Sitzung. Ein erneuter Start, während Patina läuft, öffnet ein neues Fenster mit einem neuen Tab.",
    ),
    (
        "Used when “On start” is “Start layout” or “Both”. Only one layout opens at start.",
        "Gilt, wenn „Beim Start“ auf „Startlayout“ oder „Beides“ steht. Beim Start öffnet sich nur ein Layout.",
    ),
    (
        "No start layout is chosen: select a layout below and switch on “Open at start”.",
        "Kein Startlayout gewählt: Wähle unten ein Layout und schalte „Beim Start öffnen“ ein.",
    ),
    (
        "The start layout “{name}” no longer exists: select a layout below and switch on “Open at start”.",
        "Das Startlayout „{name}“ gibt es nicht mehr: Wähle unten ein Layout und schalte „Beim Start öffnen“ ein.",
    ),
    (
        "Changes in the tabs of the start layout are not kept: it opens as saved at every start. To keep them, save the window or the tab as a layout again and make that the start layout.",
        "Änderungen in den Tabs des Startlayouts bleiben nicht erhalten: Es öffnet sich bei jedem Start so, wie es gespeichert ist. Um sie zu behalten, speichere das Fenster oder den Tab erneut als Layout und mach es zum Startlayout.",
    ),
    (
        "“Restore session at startup” is off (General): only the start layout opens.",
        "„Sitzung beim Start wiederherstellen“ ist aus (Allgemein): Es öffnet sich nur das Startlayout.",
    ),
    (
        "No start layout is chosen (Settings, Layouts); Patina started without one.",
        "Kein Startlayout gewählt (Einstellungen, Layouts); Patina ist ohne gestartet.",
    ),
    (
        "The start layout “{name}” was not found; Patina started without it.",
        "Das Startlayout „{name}“ wurde nicht gefunden; Patina ist ohne gestartet.",
    ),
    // Opening and saving
    (
        "The layout “{name}” no longer exists.",
        "Das Layout „{name}“ gibt es nicht mehr.",
    ),
    (
        "The layout “{name}” could not be opened: none of its panes started.",
        "Das Layout „{name}“ konnte nicht geöffnet werden: Keines seiner Panes ist gestartet.",
    ),
    (
        "This is too large for a layout (at most {tabs} tabs and {panes} panes).",
        "Das ist zu groß für ein Layout (höchstens {tabs} Tabs und {panes} Panes).",
    ),
    (
        "There are already {count} layouts; delete one first.",
        "Es gibt schon {count} Layouts; lösche zuerst eines.",
    ),
    // The file
    (
        "The layouts file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Layout-Datei wurde auf der Platte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    (
        "The layouts file is full: 1 layout was not saved. Delete some large layouts.",
        "Die Layout-Datei ist voll: 1 Layout wurde nicht gespeichert. Lösche einige große Layouts.",
    ),
    (
        "The layouts file is full: {count} layouts were not saved. Delete some large layouts.",
        "Die Layout-Datei ist voll: {count} Layouts wurden nicht gespeichert. Lösche einige große Layouts.",
    ),
    (
        "The layouts file could not be read: {error}",
        "Die Layout-Datei konnte nicht gelesen werden: {error}",
    ),
    (
        "The layouts file could not be understood; the layouts stay as they are.",
        "Die Layout-Datei ist nicht lesbar; die Layouts bleiben, wie sie sind.",
    ),
    (
        "The layouts file has lines that were not understood; they are ignored ({count}).",
        "Die Layout-Datei hat Zeilen, die nicht verstanden wurden; sie werden ignoriert ({count}).",
    ),
    (
        "The layouts file has unknown sections or settings; they are ignored ({count}).",
        "Die Layout-Datei hat unbekannte Abschnitte oder Einstellungen; sie werden ignoriert ({count}).",
    ),
    (
        "Layouts ignored because of problems in the layouts file: {count} ({reasons}).",
        "Wegen Problemen in der Layout-Datei ignorierte Layouts: {count} ({reasons}).",
    ),
    (
        "There are more than {count} layouts; the rest is ignored.",
        "Es gibt mehr als {count} Layouts; der Rest wird ignoriert.",
    ),
    ("no tabs", "keine Tabs"),
    ("too many tabs or panes", "zu viele Tabs oder Panes"),
    ("the panes of a tab are not a valid layout", "die Panes eines Tabs sind kein gültiges Layout"),
    (
        "a tab, pane or profile name that is not valid",
        "ein ungültiger Tab-, Pane- oder Profilname",
    ),
    (
        "a host or user name that is not valid",
        "ein ungültiger Host- oder Benutzername",
    ),
    (
        "The layouts file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Layout-Datei hatte Inhalte, die Patina nicht übernehmen konnte; die vorige Fassung wurde als {path} gesichert.",
    ),
    ("Layouts could not be saved: {error}", "Layouts konnten nicht gespeichert werden: {error}"),
    (
        "Layouts were not saved: the layouts file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Layouts wurden nicht gespeichert: Die Layout-Datei hat Inhalte, die Patina nicht übernehmen kann, und {path} enthält schon eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
];
