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
    ("Too long: at most 1 character.", "Zu lang: höchstens 1 Zeichen."),
    (
        "Too long: at most {count} characters.",
        "Zu lang: höchstens {count} Zeichen.",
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
    ("Plugin documentation", "Plugin-Dokumentation"),
    (
        "Plugin “{plugin}”: settings not saved, a value is not valid.",
        "Plugin „{plugin}“: Einstellungen nicht gespeichert, ein Wert ist ungültig.",
    ),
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
    // Plugin repositories: the page and the review of an update
    ("Source: repository “{name}”", "Herkunft: Repository „{name}“"),
    ("Changes", "Änderungen"),
    ("New rights: {names}", "Neue Rechte: {names}"),
    ("New servers: {names}", "Neue Server: {names}"),
    ("New channels to read: {names}", "Neue Kanäle zum Lesen: {names}"),
    ("New token fields: {names}", "Neue Token-Felder: {names}"),
    ("No longer asked for: {names}", "Nicht mehr verlangt: {names}"),
    (
        "Its settings fields changed; check them after installing.",
        "Seine Einstellungsfelder haben sich geändert; prüfe sie nach der Installation.",
    ),
    (
        "New rights and servers start off; you switch them on.",
        "Neue Rechte und Server sind zunächst aus; du schaltest sie ein.",
    ),
    (
        "A name is one line of at most {max} characters.",
        "Ein Name ist eine Zeile mit höchstens {max} Zeichen.",
    ),
    (
        "This is not a key line of minisign.pub (it starts with RW).",
        "Das ist keine Schlüsselzeile aus minisign.pub (sie beginnt mit RW).",
    ),
    ("Press Fetch to load the plugin lists.", "Drücke „Abrufen“, um die Plugin-Listen zu laden."),
    ("Available plugins", "Verfügbare Plugins"),
    ("Search plugins", "Plugins suchen"),
    ("All repositories", "Alle Repositorys"),
    ("No plugin fits the search.", "Kein Plugin passt zur Suche."),
    ("{count} more – refine the search.", "{count} weitere – verfeinere die Suche."),
    ("{author} · {repository}", "{author} · {repository}"),
    ("Needs Patina {version}", "Braucht Patina {version}"),
    ("Needs a newer Patina", "Braucht ein neueres Patina"),
    ("Older than installed", "Älter als installiert"),
    ("Installed", "Installiert"),
    ("Update", "Aktualisieren"),
    ("Not fetched yet", "Noch nicht abgerufen"),
    ("Fetched {time}, {count} plugins", "Abgerufen {time}, {count} Plugins"),
    ("Fetched {time}, 1 plugin", "Abgerufen {time}, 1 Plugin"),
    ("Repositories", "Repositorys"),
    ("No repositories.", "Keine Repositorys."),
    ("Fetching…", "Wird abgerufen …"),
    ("Fetch", "Abrufen"),
    (
        "Patina contacts repositories only when you press Fetch.",
        "Patina kontaktiert Repositorys nur, wenn du „Abrufen“ drückst.",
    ),
    ("Check for plugin updates once a day", "Einmal am Tag nach Plugin-Updates suchen"),
    (
        "Only the lists are fetched; nothing is installed without you.",
        "Nur die Listen werden abgerufen; ohne dich wird nichts installiert.",
    ),
    ("Add repository…", "Repository hinzufügen …"),
    ("Set by the system policy", "Von der Systemrichtlinie festgelegt"),
    ("Repository “{name}” is blocked.", "Repository „{name}“ ist gesperrt."),
    (
        "Remove this repository? Its plugins stay installed.",
        "Dieses Repository entfernen? Seine Plugins bleiben installiert.",
    ),
    ("Add repository", "Repository hinzufügen"),
    ("Optional: the list's name", "Optional: der Name der Liste"),
    ("Address", "Adresse"),
    ("Key", "Schlüssel"),
    ("Optional: from the repository's owner", "Optional: vom Betreiber des Repositorys"),
    ("Key:", "Schlüssel:"),
    ("List: {name}, {count} plugins", "Liste: {name}, {count} Plugins"),
    ("List: {name}, 1 plugin", "Liste: {name}, 1 Plugin"),
    (
        "Compare this key with the one the owner publishes.",
        "Vergleiche diesen Schlüssel mit dem, den der Betreiber veröffentlicht.",
    ),
    ("Add", "Hinzufügen"),
    ("Update to {version}", "Auf {version} aktualisieren"),
    (
        "Plugin updates are available: {plugins}. Settings → Plugins.",
        "Plugin-Updates sind verfügbar: {plugins}. Einstellungen → Plugins.",
    ),
    // The tabs of the page of a plugin
    ("Overview", "Übersicht"),
    ("Rights", "Rechte"),
    ("Log", "Protokoll"),
    (
        "This plugin has no settings.",
        "Dieses Plugin hat keine Einstellungen.",
    ),
];
