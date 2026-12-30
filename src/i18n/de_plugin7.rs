// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins with API 7: the app layer, panes, sidebars and the Plugins page of
//! the settings). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Plugin “{plugin}”: its view was refused: {problem}",
        "Plugin „{plugin}“: Seine Ansicht wurde abgelehnt: {problem}",
    ),
    ("Plugin “{plugin}”: {message}", "Plugin „{plugin}“: {message}"),
    (
        "Plugin “{plugin}” copied text to the clipboard.",
        "Plugin „{plugin}“ hat Text in die Zwischenablage kopiert.",
    ),
    (
        "Plugin “{plugin}” does not run, or it has no such command.",
        "Plugin „{plugin}“ läuft nicht oder hat diesen Befehl nicht.",
    ),
    (
        "Plugin “{plugin}” does not run, or it has no such sidebar.",
        "Plugin „{plugin}“ läuft nicht oder hat diese Seitenleiste nicht.",
    ),
    (
        "Plugin “{plugin}” does not run, or it has no such pane type.",
        "Plugin „{plugin}“ läuft nicht oder hat diesen Pane-Typ nicht.",
    ),
    ("Esc: back to the terminal", "Esc: zurück zum Terminal"),
    ("No plugin sidebar is open.", "Keine Plugin-Seitenleiste ist offen."),
    ("Waiting for the plugin…", "Warten auf das Plugin …"),
    (
        "The plugin of this pane does not run. The pane keeps its place.",
        "Das Plugin dieses Panes läuft nicht. Das Pane behält seinen Platz.",
    ),
    ("The file is too big for a plugin.", "Die Datei ist zu groß für ein Plugin."),
    (
        "Plugins cannot be installed: there is no data folder.",
        "Plugins lassen sich nicht installieren: Es gibt keinen Datenordner.",
    ),
    ("Installed “{plugin}”.", "„{plugin}“ ist installiert."),
    ("The plugin was removed.", "Das Plugin wurde entfernt."),
    ("This is not a valid token.", "Das ist kein gültiges Token."),
    (
        "The token was saved in the keyring.",
        "Das Token wurde im Schlüsselbund gespeichert.",
    ),
    (
        "The token could not be saved in the keyring.",
        "Das Token ließ sich nicht im Schlüsselbund speichern.",
    ),
    (
        "Plugins add views, commands and bar items. Each one only gets what you allow.",
        "Plugins fügen Ansichten, Befehle und Leistenelemente hinzu. Jedes bekommt nur, was du erlaubst.",
    ),
    ("All plugins are off.", "Alle Plugins sind aus."),
    (
        "Path of a .patina-plugin file",
        "Pfad einer .patina-plugin-Datei",
    ),
    (
        "You can also drop a plugin file on the window.",
        "Du kannst eine Plugin-Datei auch auf das Fenster ziehen.",
    ),
    ("{name} {version} by {author}", "{name} {version} von {author}"),
    (
        "Not signed. Nobody vouches for who made it.",
        "Nicht signiert. Niemand bürgt dafür, wer es gemacht hat.",
    ),
    (
        "Signed with a key not seen before: {key}",
        "Signiert mit einem bisher unbekannten Schlüssel: {key}",
    ),
    (
        "Signed with the key you know: {key}",
        "Signiert mit dem Schlüssel, den du kennst: {key}",
    ),
    (
        "Signed with another key than before. Before: {old}. Now: {new}.",
        "Signiert mit einem anderen Schlüssel als zuvor. Vorher: {old}. Jetzt: {new}.",
    ),
    ("It asks for no rights.", "Es verlangt keine Rechte."),
    ("May contact {server}", "Darf {server} kontaktieren"),
    ("Review", "Prüfen"),
    ("No plugins are installed.", "Es sind keine Plugins installiert."),
    ("{title} {version}", "{title} {version}"),
    ("Stopped: {reason}", "Angehalten: {reason}"),
    ("Hide rights", "Rechte ausblenden"),
    ("Signed with the key {key}", "Signiert mit dem Schlüssel {key}"),
    ("Remove “{plugin}”?", "„{plugin}“ entfernen?"),
    ("Plugin pane: {plugin}", "Plugin-Pane: {plugin}"),
    ("Address", "Adresse"),
    ("Switch off", "Ausschalten"),
    ("Loading…", "Wird geladen …"),
];
