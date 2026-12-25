// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins, Patina 0.12: settings fields, the page of a plugin). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Settings fields: what is wrong with a value
    (
        "Not a valid value for this field.",
        "Kein gültiger Wert für dieses Feld.",
    ),
    (
        "This field must not be empty.",
        "Dieses Feld darf nicht leer sein.",
    ),
    (
        "Too long: at most {max} characters.",
        "Zu lang: höchstens {max} Zeichen.",
    ),
    (
        "No line breaks, control or invisible characters, please.",
        "Bitte keine Zeilenumbrüche, Steuer- oder unsichtbaren Zeichen.",
    ),
    (
        "An entry is not in the format this plugin expects.",
        "Ein Eintrag hat nicht das Format, das dieses Plugin erwartet.",
    ),
    (
        "Not in the format this plugin expects.",
        "Nicht im Format, das dieses Plugin erwartet.",
    ),
    (
        "A whole number from {min} to {max}.",
        "Eine ganze Zahl von {min} bis {max}.",
    ),
    ("Out of range.", "Außerhalb des erlaubten Bereichs."),
    ("Not one of the choices.", "Keine der Auswahlmöglichkeiten."),
    (
        "Too many entries: at most {max}.",
        "Zu viele Einträge: höchstens {max}.",
    ),
    (
        "All settings of this plugin together are too large.",
        "Alle Einstellungen dieses Plugins zusammen sind zu groß.",
    ),
    (
        "secret is true, false or the key of a secret settings field",
        "secret ist true, false oder der Schlüssel eines geheimen Einstellungsfelds",
    ),
    // The page of a plugin
    ("Back", "Zurück"),
    ("Settings…", "Einstellungen …"),
    ("One entry per line", "Ein Eintrag pro Zeile"),
    (
        "The saved value was not valid; the default is used.",
        "Der gespeicherte Wert war ungültig; der Standardwert wird verwendet.",
    ),
    (
        "The saved settings could not be read; the defaults are used.",
        "Die gespeicherten Einstellungen konnten nicht gelesen werden; die Standardwerte werden verwendet.",
    ),
    (
        "Saved on this device only; the plugin gets them with every call.",
        "Nur auf diesem Gerät gespeichert; das Plugin bekommt sie bei jedem Aufruf.",
    ),
    ("Settings saved.", "Einstellungen gespeichert."),
    // The tiles of the installed plugins
    ("Palette", "Palette"),
    ("Status", "Status"),
    ("Publishes", "Veröffentlicht"),
    ("Reads", "Liest"),
    ("Rule events", "Regelereignisse"),
    ("Rule ideas", "Regelvorschläge"),
    ("Programs", "Programme"),
    ("File", "Datei"),
    ("Imported", "Importiert"),
    ("Official", "Offiziell"),
    ("Repository removed", "Repository entfernt"),
    ("{version} · {author}", "{version} · {author}"),
    ("Remove “{name}”?", "„{name}“ entfernen?"),
    ("Also delete its settings", "Auch seine Einstellungen löschen"),
    (
        "Also delete its saved tokens",
        "Auch seine gespeicherten Tokens löschen",
    ),
    ("Source: {source}", "Herkunft: {source}"),
    ("About", "Über"),
];
