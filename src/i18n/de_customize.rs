// SPDX-License-Identifier: GPL-3.0-or-later
//! German texts of customise mode (`customize/`).

pub const ENTRIES: &[(&str, &str)] = &[
    ("Customise", "Anpassen"),
    ("Customise the window", "Fenster anpassen"),
    (
        "Drag items from the list into a bar, within a bar to reorder, out of a bar to remove.",
        "Elemente aus der Liste in eine Leiste ziehen, innerhalb einer Leiste umsortieren, zum Entfernen herausziehen.",
    ),
    ("Done", "Fertig"),
    ("Available items", "Verfügbare Elemente"),
    ("Search …", "Suchen …"),
    ("No item left to add.", "Kein Element mehr zum Hinzufügen."),
    ("Head bar", "Kopfleiste"),
    ("Pane header", "Pane-Kopf"),
    ("Pane footer", "Pane-Fuß"),
    ("Status bar", "Statusleiste"),
    ("drop here", "hier ablegen"),
    (
        "Nothing here: drag an item in",
        "Hier ist nichts: ein Element hineinziehen",
    ),
    ("Tabs", "Tabs"),
    ("Add to {bar}", "In „{bar}“ einfügen"),
    ("Move left", "Nach links"),
    ("Move right", "Nach rechts"),
    ("Take out", "Herausnehmen"),
    (
        "Pick an item (click or Tab and the arrow keys), then Enter puts it in, Left and Right move it, Delete takes it out.",
        "Ein Element wählen (Klick oder Tab und Pfeiltasten): Enter fügt es ein, Links und Rechts verschieben es, Entf nimmt es heraus.",
    ),
    ("Left", "Links"),
    ("Right", "Rechts"),
    (
        "Docks: where a view stands (drag the edge of a dock in the window to resize it)",
        "Andockstellen: wo eine Ansicht steht (den Rand einer Seitenleiste im Fenster ziehen, um sie zu verbreitern)",
    ),
    (
        "Pane header (for all ssh panes)",
        "Pane-Kopf (für alle ssh-Panes)",
    ),
    (
        "A module that is off disappears from menus, palette and bars.",
        "Abgeschaltete Module verschwinden aus Menüs, Palette und Leisten.",
    ),
    ("left · centre · right", "links · Mitte · rechts"),
    ("API {api} · {kind}", "API {api} · {kind}"),
    ("Sidebar", "Seitenleiste"),
    ("Own pane type", "eigener Pane-Typ"),
    ("Text mark", "Textmarkierung"),
    ("Hover card", "Hover-Karte"),
    ("Commands", "Befehle"),
    ("AI agent", "KI-Agent"),
    (
        "bars.toml could not be read; it was kept as bars.toml.broken. Patina starts with the default bars.",
        "bars.toml konnte nicht gelesen werden; sie wurde als bars.toml.broken aufgehoben. Patina startet mit den Standard-Leisten.",
    ),
    (
        "{count} entries of bars.toml were not taken over.",
        "{count} Einträge der bars.toml wurden nicht übernommen.",
    ),
    (
        "bars.toml could not be saved.",
        "bars.toml konnte nicht gespeichert werden.",
    ),
    (
        "Size of the pane in characters",
        "Größe des Panes in Zeichen",
    ),
    (
        "Broadcast: {targets} of {total} panes",
        "Broadcast: {targets} von {total} Panes",
    ),
    (
        "Panes the next input reaches",
        "Panes, die die nächste Eingabe erreicht",
    ),
    ("Tunnels {active} of {total}", "Tunnel {active} von {total}"),
    ("SSH tunnels that run", "SSH-Tunnel, die laufen"),
    ("Secrets open", "Secrets offen"),
    ("Secrets locked", "Secrets gesperrt"),
    (
        "State of the secret sources",
        "Zustand der Secret-Quellen",
    ),
    ("{plugin}: {view}", "{plugin}: {view}"),
    // the built-in bar items (Tunnels, Search, Presentation mode and Broadcast are in other tables)
    ("Automatic rules", "Automatik-Regeln"),
    ("CPU / RAM / network", "CPU / RAM / Netz"),
    ("User and host", "Benutzer und Host"),
    ("Git", "Git"),
    ("Host badges", "Host-Abzeichen"),
    ("Host note", "Host-Notiz"),
    ("Pane size", "Pane-Größe"),
    (
        "Time of the clock in the performance meter",
        "Uhrzeit der Uhr in der Leistungsanzeige",
    ),
    ("Broadcast targets", "Broadcast-Ziele"),
    ("Tunnels running", "Laufende Tunnel"),
    ("Secrets state", "Secrets-Zustand"),
];
