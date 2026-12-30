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
    ("Patina", "Patina"),
    ("Add to {bar}", "In „{bar}“ einfügen"),
    ("Move left", "Nach links"),
    ("Move right", "Nach rechts"),
    ("Take out", "Herausnehmen"),
    (
        "Pick an item (click or Tab and the arrow keys), then Enter puts it in, Left and Right move it, Delete takes it out.",
        "Ein Element wählen (Klick oder Tab und Pfeiltasten): Enter fügt es ein, Links und Rechts verschieben es, Entf nimmt es heraus.",
    ),
    (
        "Sidebars: which edge of the window",
        "Seitenleisten: an welchem Fensterrand",
    ),
    ("Left", "Links"),
    ("Right", "Rechts"),
    (
        "A module that is off adds nothing: its items leave the bars and the list.",
        "Ein abgeschaltetes Modul fügt nichts hinzu: seine Elemente verschwinden aus Leisten und Liste.",
    ),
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
    // the built-in bar items
    ("Tunnels pill", "Tunnel-Anzeige"),
    ("Automatic rules pill", "Anzeige der automatischen Regeln"),
    ("Search button", "Such-Knopf"),
    ("CPU / RAM / network", "CPU / RAM / Netz"),
    ("Presentation mode button", "Knopf Präsentationsmodus"),
    ("Broadcast button", "Broadcast-Knopf"),
    ("User and host", "Benutzer und Host"),
    ("Git branch and state", "Git-Zweig und Zustand"),
    ("Badges of the host", "Abzeichen des Hosts"),
    ("Note of the host", "Notiz zum Host"),
    ("Pane size", "Pane-Größe"),
    ("Broadcast targets", "Broadcast-Ziele"),
    ("Tunnels running", "Laufende Tunnel"),
    ("Secrets locked or open", "Secrets gesperrt oder offen"),
];
