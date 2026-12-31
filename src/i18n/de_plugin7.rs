// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins with API 7: the app layer, panes, sidebars and the Plugins page of
//! the settings). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Documentation", "Dokumentation"),
    ("From the plugin “{plugin}”", "Vom Plugin „{plugin}“"),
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
    // Repositories
    (
        "The fingerprint is 64 hexadecimal digits (0-9, a-f).",
        "Der Fingerabdruck besteht aus 64 Hexadezimalziffern (0-9, a-f).",
    ),
    (
        "The name is one line of at most 60 characters.",
        "Der Name ist eine Zeile mit höchstens 60 Zeichen.",
    ),
    (
        "Repositories are reached with https:// only.",
        "Repositorys werden nur über https:// erreicht.",
    ),
    (
        "The address is not valid (https://, a name, no query).",
        "Die Adresse ist ungültig (https://, ein Name, keine Abfrage).",
    ),
    (
        "From the repository “{name}”.",
        "Aus dem Repository „{name}“.",
    ),
    (
        "Plugin repositories are held off by the system policy.",
        "Plugin-Repositorys sind von der Systemrichtlinie ausgeschaltet.",
    ),
    (
        "Reading the repositories…",
        "Repositorys werden gelesen …",
    ),
    (
        "No repository yet. Add one with its address and the fingerprint of its key.",
        "Noch kein Repository. Füge eines mit seiner Adresse und dem Fingerabdruck seines Schlüssels hinzu.",
    ),
    (
        "Adding repositories is held off by the system policy.",
        "Das Hinzufügen von Repositorys ist von der Systemrichtlinie ausgeschaltet.",
    ),
    (
        "Repositories",
        "Repositorys",
    ),
    (
        "Name (optional)",
        "Name (optional)",
    ),
    (
        "Address, starting with https://",
        "Adresse, beginnend mit https://",
    ),
    (
        "Fingerprint of its key, as the owner published it",
        "Fingerabdruck seines Schlüssels, wie ihn der Betreiber veröffentlicht hat",
    ),
    (
        "The fingerprint is pinned: every list must be signed with that key. Compare it with the one the owner published elsewhere.",
        "Der Fingerabdruck wird festgehalten: Jede Liste muss mit diesem Schlüssel signiert sein. Vergleiche ihn mit dem, den der Betreiber an anderer Stelle veröffentlicht hat.",
    ),
    (
        "Added by you.",
        "Von dir hinzugefügt.",
    ),
    (
        "Switched off in plugin-repos.toml.",
        "In plugin-repos.toml ausgeschaltet.",
    ),
    (
        "Remove the repository “{name}”?",
        "Repository „{name}“ entfernen?",
    ),
    (
        "{list} (from “{repo}”)",
        "{list} (aus „{repo}“)",
    ),
    (
        "The list offers no plugins.",
        "Die Liste bietet keine Plugins an.",
    ),
    (
        "Available plugins",
        "Verfügbare Plugins",
    ),
    (
        "Newer than the installed {version}.",
        "Neuer als die installierte Version {version}.",
    ),
    (
        "Update",
        "Aktualisieren",
    ),
    (
        "Installed.",
        "Installiert.",
    ),
    (
        "Older than the installed {version}.",
        "Älter als die installierte Version {version}.",
    ),
    (
        "Update to {version}",
        "Auf {version} aktualisieren",
    ),
    (
        "The installed version is newer than the one the list offers.",
        "Die installierte Version ist neuer als die der Liste.",
    ),
    (
        "The repositories cannot be kept: there is no config folder.",
        "Die Repositorys lassen sich nicht speichern: Es gibt keinen Konfigurationsordner.",
    ),
    (
        "The repositories could not be read: {reason}",
        "Die Repositorys konnten nicht gelesen werden: {reason}",
    ),
    (
        "The repositories could not be saved: {reason}",
        "Die Repositorys konnten nicht gespeichert werden: {reason}",
    ),
    (
        "This repository is already in the list.",
        "Dieses Repository ist schon in der Liste.",
    ),
    (
        "There are too many repositories.",
        "Es gibt zu viele Repositorys.",
    ),
    (
        "This repository is set by the system policy and cannot be removed.",
        "Dieses Repository kommt von der Systemrichtlinie und lässt sich nicht entfernen.",
    ),
    (
        "There is no such repository.",
        "Dieses Repository gibt es nicht.",
    ),
    (
        "This repository is switched off in plugin-repos.toml.",
        "Dieses Repository ist in plugin-repos.toml ausgeschaltet.",
    ),
    (
        "The request was refused.",
        "Die Anfrage wurde abgelehnt.",
    ),
    (
        "The repository did not answer in time.",
        "Das Repository hat nicht rechtzeitig geantwortet.",
    ),
    (
        "The certificate of the repository was not accepted.",
        "Das Zertifikat des Repositorys wurde nicht akzeptiert.",
    ),
    (
        "The repository could not be reached.",
        "Das Repository ist nicht erreichbar.",
    ),
    (
        "The answer is larger than allowed.",
        "Die Antwort ist größer als erlaubt.",
    ),
    (
        "The request failed.",
        "Die Anfrage ist fehlgeschlagen.",
    ),
    (
        "The list is too large.",
        "Die Liste ist zu groß.",
    ),
    (
        "The list is not valid.",
        "Die Liste ist ungültig.",
    ),
    (
        "The list has format {format}; Patina 3 reads format 7 (a repository of plugins for Patina 2 is not usable).",
        "Die Liste hat das Format {format}; Patina 3 liest Format 7 (ein Repository mit Plugins für Patina 2 ist nicht verwendbar).",
    ),
    (
        "The key of the repository is not the pinned one. Remove the repository and add it again only if you trust the change.",
        "Der Schlüssel des Repositorys ist nicht der festgehaltene. Entferne das Repository und füge es nur dann erneut hinzu, wenn du der Änderung traust.",
    ),
    (
        "The signature of the list is wrong.",
        "Die Signatur der Liste ist falsch.",
    ),
    (
        "The list is older than the last one accepted from this repository.",
        "Die Liste ist älter als die letzte, die von diesem Repository angenommen wurde.",
    ),
    (
        "The package is not signed; a repository lists signed packages only.",
        "Das Paket ist nicht signiert; ein Repository führt nur signierte Pakete.",
    ),
    (
        "The package is not valid: {reason}",
        "Das Paket ist ungültig: {reason}",
    ),
    (
        "The package has another size than the list says.",
        "Das Paket hat eine andere Größe, als die Liste angibt.",
    ),
    (
        "The package has another checksum than the list says.",
        "Das Paket hat eine andere Prüfsumme, als die Liste angibt.",
    ),
    (
        "The package is signed with another key than the list says.",
        "Das Paket ist mit einem anderen Schlüssel signiert, als die Liste angibt.",
    ),
    (
        "The package says something else than the list.",
        "Das Paket sagt etwas anderes als die Liste.",
    ),
    (
        "The server answered with the status {status}.",
        "Der Server hat mit dem Status {status} geantwortet.",
    ),
    (
        "The list cannot be remembered, so it is not used.",
        "Die Liste lässt sich nicht merken und wird deshalb nicht verwendet.",
    ),
    ("On", "An"),
    ("Forget", "Vergessen"),
    ("Use this repository", "Dieses Repository verwenden"),
    (
        "Look at its list once a day (the only time Patina contacts it without a click)",
        "Die Liste einmal am Tag ansehen (der einzige Fall, in dem Patina es ohne Klick kontaktiert)",
    ),
    (
        "Trusted: its plugins install and update without the review, as long as they ask for nothing risky that is new and the key stays the pinned one",
        "Vertrauenswürdig: Seine Plugins werden ohne Prüfung installiert und aktualisiert, solange sie nichts Neues mit Risiko anfordern und der Schlüssel der angeheftete bleibt",
    ),
    (
        "Trust the key {key} from now on: plugins of repositories signed with it install and update without this review, as long as they ask for nothing risky that is new",
        "Dem Schlüssel {key} ab jetzt vertrauen: Plugins aus Repositories, die damit signiert sind, werden ohne diese Prüfung installiert und aktualisiert, solange sie nichts Neues mit Risiko anfordern",
    ),
    (
        "A signing key you trust: plugins of repositories signed with it install and update without the review ({label}).",
        "Ein Signaturschlüssel, dem du vertraust: Plugins aus Repositories, die damit signiert sind, werden ohne Prüfung installiert und aktualisiert ({label}).",
    ),
    (
        "Installed “{plugin}” without the review: “{source}” is a source you trust. Its rights are under “Rights”.",
        "„{plugin}“ ohne Prüfung installiert: „{source}“ ist eine Quelle, der du vertraust. Die Rechte stehen unter „Rechte“.",
    ),
    (
        "Newer plugins are available: {list}. Open Settings → Plugins, fetch the list of the repository and look at the update.",
        "Neuere Plugins sind verfügbar: {list}. Öffne Einstellungen → Plugins, hole die Liste des Repositorys und sieh dir das Update an.",
    ),
    (
        "This repository is set by the system policy and cannot be changed.",
        "Dieses Repository stammt aus der Systemrichtlinie und lässt sich nicht ändern.",
    ),
    (
        "This repository is switched off.",
        "Dieses Repository ist ausgeschaltet.",
    ),
    (
        "The system policy does not allow trusting this repository.",
        "Die Systemrichtlinie erlaubt es nicht, diesem Repository zu vertrauen.",
    ),
    (
        "The system policy does not allow trusting this key.",
        "Die Systemrichtlinie erlaubt es nicht, diesem Schlüssel zu vertrauen.",
    ),
    (
        "There are too many trusted sources.",
        "Es gibt zu viele vertrauenswürdige Quellen.",
    ),
    (
        "Plugin “{plugin}” asks for a file to read.",
        "Das Plugin „{plugin}“ bittet um eine Datei zum Lesen.",
    ),
    (
        "Plugin “{plugin}” offers a file to save.",
        "Das Plugin „{plugin}“ bietet eine Datei zum Speichern an.",
    ),
    (
        "Choose a file that ends in {extensions}.",
        "Wähle eine Datei, die auf {extensions} endet.",
    ),
    (
        "Only files that end in {extensions}.",
        "Nur Dateien, die auf {extensions} enden.",
    ),
    (
        "{file} is not a regular file.",
        "{file} ist keine gewöhnliche Datei.",
    ),
    (
        "{file} is larger than 4 MiB.",
        "{file} ist größer als 4 MiB.",
    ),
    (
        "{file} already exists. Replace it?",
        "{file} gibt es schon. Ersetzen?",
    ),
    (
        "The plugin offers {name}, {size} bytes.",
        "Das Plugin bietet {name} an, {size} Bytes.",
    ),
    (
        "Path of the file (a full path, or one starting with ~/):",
        "Pfad der Datei (ein voller Pfad oder einer, der mit ~/ beginnt):",
    ),
    (
        "The plugin gets the file name, never the path. Enter cancels.",
        "Das Plugin erfährt den Dateinamen, nie den Pfad. Enter bricht ab.",
    ),
    (
        "May contact a server you type for {setting}: {schema}",
        "Darf einen Server erreichen, den Sie für {setting} eingeben: {schema}",
    ),
    (
        "May ask you to run: {commands}",
        "Darf Sie bitten, auszuführen: {commands}",
    ),
    (
        "New in this version: {commands}",
        "Neu in dieser Version: {commands}",
    ),
    (", IP addresses", ", IP-Adressen"),
    (
        ", also private and local addresses",
        ", auch private und lokale Adressen",
    ),
];
