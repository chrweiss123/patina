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
        "The signatures of the manifest and the module do not belong together.",
        "Die Signaturen von Manifest und Modul gehören nicht zusammen.",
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
    (
        "Other plugins kept the plugin runtime busy; the call did not run.",
        "Andere Plugins haben die Plugin-Laufzeit belegt; der Aufruf lief nicht.",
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
        "Plugin “{plugin}” wants to type this text into {host}:",
        "Plugin „{plugin}“ will diesen Text in {host} eintippen:",
    ),
    (
        "Plugin “{plugin}” wants to type this text into {count} panes:",
        "Plugin „{plugin}“ will diesen Text in {count} Panes eintippen:",
    ),
    (
        "Then Enter is pressed: the text runs at once.",
        "Danach wird Enter gedrückt: Der Text läuft sofort.",
    ),
    (
        "Enter is not pressed: the text waits on the command line.",
        "Enter wird nicht gedrückt: Der Text wartet in der Befehlszeile.",
    ),
    (
        "Its line breaks can run each line as it arrives.",
        "Seine Zeilenumbrüche können jede Zeile gleich ausführen.",
    ),
    ("Send and run", "Senden und ausführen"),
    (
        "A plugin wants to type this. Send it only if you expect it.",
        "Ein Plugin will das eintippen. Sende es nur, wenn du damit rechnest.",
    ),
    (
        "This Patina version cannot use the plugin, so it stays off ({error}). Install an update of the plugin or remove it.",
        "Diese Patina-Version kann das Plugin nicht verwenden, es bleibt aus ({error}). Installiere eine neuere Version des Plugins oder entferne es.",
    ),
    ("Plugins: {problem}", "Plugins: {problem}"),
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
    // The switch of one plugin could not be saved: nothing changed
    (
        "Plugin “{plugin}” could not be switched on: {error}",
        "Plugin „{plugin}“ konnte nicht eingeschaltet werden: {error}",
    ),
    (
        "Plugin “{plugin}” could not be switched off: {error}",
        "Plugin „{plugin}“ konnte nicht ausgeschaltet werden: {error}",
    ),
    (
        "The plugin runtime could not start: {error}",
        "Die Plugin-Laufzeit konnte nicht starten: {error}",
    ),
    // The Plugins settings page
    ("Plugins", "Plugins"),
    (
        "Plugins run in a sandbox and can only do what you allow.",
        "Plugins laufen in einer Sandbox und dürfen nur, was du erlaubst.",
    ),
    (
        "Safe mode: Patina was started with --no-plugins, no plugin runs.",
        "Abgesicherter Modus: Patina wurde mit --no-plugins gestartet, kein Plugin läuft.",
    ),
    (
        "Plugins cannot be installed: there is no home folder.",
        "Plugins lassen sich nicht installieren: Es gibt keinen Home-Ordner.",
    ),
    ("Install from file", "Aus Datei installieren"),
    (
        "/path/to/plugin.patina-plugin",
        "/pfad/zu/plugin.patina-plugin",
    ),
    ("Checking…", "Wird geprüft …"),
    ("Load", "Laden"),
    (
        "Or drop the file on the window (X11 only). Nothing is installed before you confirm.",
        "Oder zieh die Datei auf das Fenster (nur X11). Installiert wird erst, wenn du bestätigst.",
    ),
    (
        "Enter the full path of a .patina-plugin file.",
        "Gib den vollständigen Pfad einer .patina-plugin-Datei ein.",
    ),
    ("Powerful plugin", "Mächtiges Plugin"),
    (
        "Not available in this version",
        "In dieser Version nicht verfügbar",
    ),
    (
        "For commands you start: the visible text and the selection of the active pane.",
        "Für Befehle, die du startest: der sichtbare Text und die Auswahl des aktiven Panes.",
    ),
    (
        "Typed like a snippet. A live pane or several panes ask you first.",
        "Wird wie ein Snippet eingetippt. Bei einem Live-Pane oder mehreren Panes wirst du vorher gefragt.",
    ),
    (
        "This plugin asks for no rights.",
        "Dieses Plugin verlangt keine Rechte.",
    ),
    ("Refused", "Abgelehnt"),
    (
        "Signed with the key you trusted before:",
        "Signiert mit dem Schlüssel, dem du schon vertraut hast:",
    ),
    (
        "Signed. Patina will remember this key and expect it for every update of this plugin:",
        "Signiert. Patina merkt sich diesen Schlüssel und erwartet ihn bei jedem Update dieses Plugins:",
    ),
    ("This plugin is not signed.", "Dieses Plugin ist nicht signiert."),
    (
        "Nobody vouches that it comes from its author or was not changed on the way. Install it only if you got it from a source you trust.",
        "Niemand bürgt dafür, dass es von seinem Autor stammt und unterwegs nicht verändert wurde. Installiere es nur, wenn du es aus einer Quelle hast, der du vertraust.",
    ),
    (
        "The installed version of this plugin was signed.",
        "Die installierte Version dieses Plugins war signiert.",
    ),
    ("I trust this plugin", "Ich vertraue diesem Plugin"),
    ("The signing key changed.", "Der Signaturschlüssel hat sich geändert."),
    (
        "This version is signed with another key than the one you trusted. If the author did not announce a new key, someone else may have made it.",
        "Diese Version ist mit einem anderen Schlüssel signiert als dem, dem du vertraut hast. Wenn der Autor keinen neuen Schlüssel angekündigt hat, stammt sie vielleicht von jemand anderem.",
    ),
    ("Trusted key:", "Vertrauter Schlüssel:"),
    ("New key:", "Neuer Schlüssel:"),
    ("I trust the new key", "Ich vertraue dem neuen Schlüssel"),
    ("By {author}", "Von {author}"),
    (
        "Replaces the installed version {version}.",
        "Ersetzt die installierte Version {version}.",
    ),
    ("File: {path}", "Datei: {path}"),
    ("What it may do", "Was es darf"),
    (
        "With both rights on, this plugin can read what a pane shows and type into panes.",
        "Mit beiden Rechten kann dieses Plugin lesen, was ein Pane zeigt, und in Panes tippen.",
    ),
    ("Install with new key", "Mit neuem Schlüssel installieren"),
    ("Install anyway", "Trotzdem installieren"),
    ("Install", "Installieren"),
    ("Install “{name}”?", "„{name}“ installieren?"),
    ("Running", "Läuft"),
    ("Failed", "Fehlgeschlagen"),
    ("Suspended", "Angehalten"),
    (
        "No plugins installed. Examples and how to build your own: examples/plugins in Patina's source.",
        "Keine Plugins installiert. Beispiele und wie du eigene baust: examples/plugins im Quellcode von Patina.",
    ),
    ("Unsigned", "Unsigniert"),
    ("Installed plugins", "Installierte Plugins"),
    ("Version {version} by {author}", "Version {version} von {author}"),
    (
        "Could not be loaded: {error}",
        "Konnte nicht geladen werden: {error}",
    ),
    (
        "Stopped after repeated errors. Switch it off and on again to restart it.",
        "Nach wiederholten Fehlern angehalten. Schalte es aus und wieder ein, um es neu zu starten.",
    ),
    ("Signed with the key:", "Signiert mit dem Schlüssel:"),
    ("Not signed.", "Nicht signiert."),
    ("Folder: {path}", "Ordner: {path}"),
    ("Remove", "Entfernen"),
    (
        "Removing keeps its signing key remembered.",
        "Beim Entfernen bleibt sein Signaturschlüssel gemerkt.",
    ),
    ("Plugin “{name}”", "Plugin „{name}“"),
    ("pane {id}", "Pane {id}"),
    ("{count}×", "{count}×"),
    (
        "What plugins did and what was refused, without any content: no text, no screen, no ssh hosts; network requests with server, status and size. Times in UTC.",
        "Was Plugins getan haben und was abgelehnt wurde, ohne Inhalte: kein Text, kein Bildschirm, keine ssh-Hosts; Netzwerkanfragen mit Server, Status und Größe. Zeiten in UTC.",
    ),
    ("Nothing yet.", "Noch nichts."),
    ("Activity", "Aktivität"),
];
