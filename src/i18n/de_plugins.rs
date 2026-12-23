// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins: rights, plugin files, signatures, the runtime). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Rights
    (
        "Commands in the command palette",
        "Befehle in der Befehlspalette",
    ),
    ("A hint in the header", "Ein Hinweis in der Kopfleiste"),
    ("Hosts for quick connect", "Hosts für die Schnellwahl"),
    (
        "Read the active pane's screen",
        "Bildschirm des aktiven Panes lesen",
    ),
    ("Send text to a pane", "Text an ein Pane senden"),
    ("Network access", "Netzwerkzugriff"),
    ("Files", "Dateien"),
    ("Run programs", "Programme starten"),
    // Plugin files
    (
        "This is not a Patina plugin file.",
        "Das ist keine Patina-Plugin-Datei.",
    ),
    (
        "The plugin file is damaged.",
        "Die Plugin-Datei ist beschädigt.",
    ),
    (
        "The plugin file contains “{name}”, which is not allowed.",
        "Die Plugin-Datei enthält „{name}“, das ist nicht erlaubt.",
    ),
    (
        "The plugin file contains “{name}” twice.",
        "Die Plugin-Datei enthält „{name}“ doppelt.",
    ),
    (
        "The plugin file is too large.",
        "Die Plugin-Datei ist zu groß.",
    ),
    (
        "The plugin file has no “{name}”.",
        "Der Plugin-Datei fehlt „{name}“.",
    ),
    (
        "The plugin file is only partly signed.",
        "Die Plugin-Datei ist nur teilweise signiert.",
    ),
    (
        "plugin.wasm is not a WebAssembly module.",
        "plugin.wasm ist kein WebAssembly-Modul.",
    ),
    (
        "“{name}” in the plugin file is not text.",
        "„{name}“ in der Plugin-Datei ist kein Text.",
    ),
    (
        "manifest.toml, line {line}: not understood",
        "manifest.toml, Zeile {line}: nicht verstanden",
    ),
    (
        "manifest.toml, line {line}: unknown entry “{key}”",
        "manifest.toml, Zeile {line}: unbekannter Eintrag „{key}“",
    ),
    (
        "manifest.toml, line {line}: “{key}” appears twice",
        "manifest.toml, Zeile {line}: „{key}“ kommt doppelt vor",
    ),
    (
        "manifest.toml: “{key}” is missing",
        "manifest.toml: „{key}“ fehlt",
    ),
    (
        "manifest.toml: “{key}” is not valid",
        "manifest.toml: „{key}“ ist ungültig",
    ),
    (
        "This plugin needs a newer version of Patina.",
        "Dieses Plugin braucht eine neuere Version von Patina.",
    ),
    // Installed plugins and signatures
    (
        "At most {count} plugins can be installed.",
        "Es können höchstens {count} Plugins installiert sein.",
    ),
    (
        "The folder name does not match the plugin's name.",
        "Der Ordnername passt nicht zum Namen des Plugins.",
    ),
    (
        "The plugins folder is not a folder (a link?); no plugins are loaded.",
        "Der Plugin-Ordner ist kein Ordner (ein Link?); es werden keine Plugins geladen.",
    ),
    (
        "The plugin's signing key is not the remembered one.",
        "Der Signaturschlüssel des Plugins ist nicht der gemerkte.",
    ),
    (
        "minisign.pub is not a minisign public key",
        "minisign.pub ist kein öffentlicher minisign-Schlüssel",
    ),
    ("not a folder", "kein Ordner"),
    ("{file} is missing", "{file} fehlt"),
    ("{name}: not a plugin folder", "{name}: kein Plugin-Ordner"),
    // The runtime
    ("The plugin is busy.", "Das Plugin ist beschäftigt."),
    (
        "The plugin runtime is not running.",
        "Die Plugin-Laufzeit läuft nicht.",
    ),
    (
        "The plugin did not answer in time.",
        "Das Plugin hat nicht rechtzeitig geantwortet.",
    ),
    ("The plugin is not loaded.", "Das Plugin ist nicht geladen."),
    (
        "The plugin worked too long and was stopped.",
        "Das Plugin hat zu lange gerechnet und wurde gestoppt.",
    ),
    (
        "The plugin failed: {error}",
        "Das Plugin ist gescheitert: {error}",
    ),
    (
        "The plugin gave an invalid answer: {error}",
        "Das Plugin hat ungültig geantwortet: {error}",
    ),
    (
        "The plugin runtime hit an internal error.",
        "Die Plugin-Laufzeit hatte einen internen Fehler.",
    ),
    (
        "The plugin cannot be compiled: {error}",
        "Das Plugin lässt sich nicht übersetzen: {error}",
    ),
    (
        "The plugin has no function “{name}” of the right kind.",
        "Dem Plugin fehlt eine passende Funktion „{name}“.",
    ),
    (
        "The plugin has no memory of the right kind.",
        "Dem Plugin fehlt ein passender Speicher.",
    ),
    (
        "The plugin imports functions from the host, which plugins may not.",
        "Das Plugin importiert Funktionen vom Host, das dürfen Plugins nicht.",
    ),
    ("no memory", "kein Speicher"),
    ("the request is too large", "die Anfrage ist zu groß"),
    (
        "patina_alloc gave no memory",
        "patina_alloc hat keinen Speicher geliefert",
    ),
    (
        "patina_alloc gave memory outside the module",
        "patina_alloc hat Speicher außerhalb des Moduls geliefert",
    ),
    ("the answer is too large", "die Antwort ist zu groß"),
    (
        "the answer lies outside the module's memory",
        "die Antwort liegt außerhalb des Modulspeichers",
    ),
    // Answers of plugins
    (
        "The plugin reported an error.",
        "Das Plugin hat einen Fehler gemeldet.",
    ),
    (
        "the answer is not valid JSON of the plugin API",
        "die Antwort ist kein gültiges JSON der Plugin-Schnittstelle",
    ),
    ("too many actions", "zu viele Aktionen"),
    (
        "a status call may not send text",
        "ein Statusaufruf darf keinen Text senden",
    ),
    (
        "unknown target of a send action",
        "unbekanntes Ziel einer Sendeaktion",
    ),
    ("an empty status hint", "ein leerer Statushinweis"),
    (
        "the text to send is empty, too long or holds control characters",
        "der zu sendende Text ist leer, zu lang oder enthält Steuerzeichen",
    ),
    // Action log
    ("done", "erledigt"),
    ("sent", "gesendet"),
    ("waiting for confirmation", "wartet auf Bestätigung"),
    ("declined", "abgelehnt"),
    ("refused", "verweigert"),
    ("too often", "zu oft"),
    ("failed", "fehlgeschlagen"),
    ("suspended", "ausgesetzt"),
    // The app glue: palette, header hint, live host confirmation, notices.
    ("Plugin", "Plugin"),
    ("Plugin: {plugin}", "Plugin: {plugin}"),
    (
        "Plugin: {plugin} · reads the screen and sends text",
        "Plugin: {plugin} · liest den Bildschirm und sendet Text",
    ),
    ("Plugin: {plugin} · {hint}", "Plugin: {plugin} · {hint}"),
    (
        "Plugin “{plugin}” wants to send “{command}” to {host}.",
        "Plugin „{plugin}“ will „{command}“ an {host} senden.",
    ),
    (
        "Plugin “{plugin}” wants to send “{command}” to {count} panes.",
        "Plugin „{plugin}“ will „{command}“ an {count} Panes senden.",
    ),
    (
        "A plugin wants to type this. Send it only if you expect it.",
        "Ein Plugin will das eintippen. Sende es nur, wenn du damit rechnest.",
    ),
    (
        "Plugin “{plugin}” could not be loaded: {error}",
        "Plugin „{plugin}“ konnte nicht geladen werden: {error}",
    ),
    (
        "Plugin “{plugin}” is still busy.",
        "Plugin „{plugin}“ ist noch beschäftigt.",
    ),
    (
        "Plugin “{plugin}” wanted to send text while a question was open.",
        "Plugin „{plugin}“ wollte Text senden, während eine Rückfrage offen war.",
    ),
    (
        "Plugin “{plugin}” was stopped after repeated errors: {error}",
        "Plugin „{plugin}“ wurde nach wiederholten Fehlern angehalten: {error}",
    ),
    ("Plugin “{plugin}”: {error}", "Plugin „{plugin}“: {error}"),
    (
        "The plugin runtime could not start: {error}",
        "Die Plugin-Laufzeit konnte nicht starten: {error}",
    ),
];
