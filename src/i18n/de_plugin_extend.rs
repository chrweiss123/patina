// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 4: context menu entries, host cards, pane badges and
//! shortcuts of plugins). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The rights
    (
        "Entries in the context menu of a pane",
        "Einträge im Kontextmenü eines Panes",
    ),
    (
        "Entries in the context menu for the selection",
        "Einträge im Kontextmenü für die Auswahl",
    ),
    (
        "Entries in the context menu for a host name",
        "Einträge im Kontextmenü für einen Hostnamen",
    ),
    (
        "Cards on host names under the pointer",
        "Karten zu Hostnamen unter dem Mauszeiger",
    ),
    ("Badges in the header of panes", "Abzeichen im Kopf von Panes"),
    ("Shortcuts for its commands", "Tastenkürzel für seine Befehle"),
    ("Selection menu", "Auswahlmenü"),
    ("Host menu", "Hostmenü"),
    ("Host cards", "Hostkarten"),
    ("Badges", "Abzeichen"),
    ("Shortcuts", "Tastenkürzel"),
    (
        "A click on its entry hands it the selected text.",
        "Ein Klick auf seinen Eintrag übergibt ihm den ausgewählten Text.",
    ),
    (
        "A click on its entry hands it the host name under the pointer or the pane's host.",
        "Ein Klick auf seinen Eintrag übergibt ihm den Hostnamen unter dem Mauszeiger oder den Host des Panes.",
    ),
    (
        "While the pointer rests on a host name in the output, the plugin gets that name. Presentation mode masks the card.",
        "Während der Mauszeiger auf einem Hostnamen in der Ausgabe ruht, erhält das Plugin diesen Namen. Der Präsentationsmodus maskiert die Karte.",
    ),
    (
        "Patina puts them on the panes to the hosts the plugin names; the plugin does not learn which panes are open.",
        "Patina setzt sie auf die Panes der Hosts, die das Plugin nennt; das Plugin erfährt nicht, welche Panes offen sind.",
    ),
    (
        "You can change or remove them in Settings → Keyboard shortcuts; Patina's own shortcuts win.",
        "Sie lassen sich unter Einstellungen → Tastenkürzel ändern oder entfernen; Patinas eigene Kürzel haben Vorrang.",
    ),
    // Menu entries and shortcuts
    ("{plugin}: {entry}", "{plugin}: {entry}"),
    (
        "Taken by “{holder}”: this command has no shortcut.",
        "Belegt durch „{holder}“: Dieser Befehl hat kein Tastenkürzel.",
    ),
    (
        "Already used by a plugin command.",
        "Bereits von einem Plugin-Befehl belegt.",
    ),
    (
        "Invalid shortcut for \"{id}\"; using the default.",
        "Ungültiges Tastenkürzel für „{id}“; der Standard wird verwendet.",
    ),
    // Answers that break the rules
    (
        "the level is ok, info, warning, error or neutral",
        "die Stufe ist ok, info, warning, error oder neutral",
    ),
    (
        "the badges are not in the format of the plugin API",
        "die Abzeichen entsprechen nicht dem Format der Plugin-API",
    ),
    ("too many badges", "zu viele Abzeichen"),
    ("a badge names no valid host", "ein Abzeichen nennt keinen gültigen Host"),
    ("an empty badge", "ein leeres Abzeichen"),
    (
        "the card is not in the format of the plugin API",
        "die Karte entspricht nicht dem Format der Plugin-API",
    ),
    ("a card has too many lines", "eine Karte hat zu viele Zeilen"),
    ("an empty card", "eine leere Karte"),
];
