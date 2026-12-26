// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (export and import of the settings). Key = English text exactly as
//! passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Snippets" (de_snippets),
//! "Layouts" (de_layouts).

pub const ENTRIES: &[(&str, &str)] = &[
    // The areas.
    ("Settings & shortcuts", "Einstellungen & Kürzel"),
    ("Host lists & notes", "Hostlisten & Notizen"),
    ("Own color schemes", "Eigene Farbschemata"),
    ("Plugins and their rights", "Plugins und ihre Rechte"),
    // Reading the export file.
    (
        "This is not a Patina export file.",
        "Das ist keine Exportdatei von Patina.",
    ),
    (
        "This file was made by a newer Patina (format {n}); update Patina to import it.",
        "Diese Datei stammt von einem neueren Patina (Format {n}); aktualisiere Patina, um sie zu importieren.",
    ),
    ("The export file is too large.", "Die Exportdatei ist zu groß."),
    (
        "The export file contains “{name}”, which is not allowed.",
        "Die Exportdatei enthält „{name}“, das ist nicht erlaubt.",
    ),
    (
        "The export file contains “{name}” twice.",
        "Die Exportdatei enthält „{name}“ doppelt.",
    ),
    (
        "The export file is damaged ({what}).",
        "Die Exportdatei ist beschädigt ({what}).",
    ),
    (
        "“{name}” in the export file is not text.",
        "„{name}“ in der Exportdatei ist kein Text.",
    ),
    ("its description is not valid", "ihre Beschreibung ist ungültig"),
    (
        "the list of areas does not match the content",
        "die Liste der Bereiche passt nicht zum Inhalt",
    ),
    ("plugin rights without the plugin", "Plugin-Rechte ohne das Plugin"),
    ("too many color schemes", "zu viele Farbschemata"),
    ("too many plugins", "zu viele Plugins"),
    ("a name is used twice", "ein Name kommt doppelt vor"),
    ("a name is not valid", "ein Name ist ungültig"),
    ("a header is broken", "ein Kopfeintrag ist kaputt"),
    // Reading the areas.
    (
        "The color scheme file {file} cannot be used and is left out.",
        "Die Farbschema-Datei {file} ist nicht brauchbar und wird ausgelassen.",
    ),
    (
        "The plugin {name} cannot be imported: {error}",
        "Das Plugin {name} kann nicht importiert werden: {error}",
    ),
    (
        "The plugin's name does not match its file name.",
        "Der Name des Plugins passt nicht zu seinem Dateinamen.",
    ),
    // Merging.
    (
        "{count} snippets do not fit and are left out.",
        "{count} Snippets passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "1 snippet does not fit and is left out.",
        "1 Snippet passt nicht mehr hinein und wird ausgelassen.",
    ),
    (
        "{count} layouts do not fit and are left out.",
        "{count} Layouts passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "1 layout does not fit and is left out.",
        "1 Layout passt nicht mehr hinein und wird ausgelassen.",
    ),
    (
        "{count} profiles do not fit and are left out.",
        "{count} Profile passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "1 profile does not fit and is left out.",
        "1 Profil passt nicht mehr hinein und wird ausgelassen.",
    ),
    (
        "“{name}” is marked “Only on this device” here; the list of that name in the file is left out.",
        "„{name}“ ist hier als „Nur auf diesem Gerät“ markiert; die gleichnamige Liste aus der Datei wird ausgelassen.",
    ),
    (
        "{count} snippets are offered only for host lists marked “Only on this device” or their hosts and are left out.",
        "{count} Snippets werden nur für als „Nur auf diesem Gerät“ markierte Hostlisten oder deren Hosts angeboten und werden ausgelassen.",
    ),
    (
        "1 snippet is offered only for host lists marked “Only on this device” or their hosts and is left out.",
        "1 Snippet wird nur für als „Nur auf diesem Gerät“ markierte Hostlisten oder deren Hosts angeboten und wird ausgelassen.",
    ),
    (
        "{count} snippets name host lists marked “Only on this device” or their hosts; the export leaves those names out.",
        "{count} Snippets nennen als „Nur auf diesem Gerät“ markierte Hostlisten oder deren Hosts; der Export lässt diese Namen weg.",
    ),
    (
        "1 snippet names host lists marked “Only on this device” or their hosts; the export leaves those names out.",
        "1 Snippet nennt als „Nur auf diesem Gerät“ markierte Hostlisten oder deren Hosts; der Export lässt diese Namen weg.",
    ),
    (
        "{count} layouts hold hosts of lists marked “Only on this device” and are left out.",
        "{count} Layouts enthalten Hosts von als „Nur auf diesem Gerät“ markierten Listen und werden ausgelassen.",
    ),
    (
        "1 layout holds hosts of lists marked “Only on this device” and is left out.",
        "1 Layout enthält Hosts von als „Nur auf diesem Gerät“ markierten Listen und wird ausgelassen.",
    ),
    // The preview.
    (
        "{count} profiles with environment variables are removed, and their variables with them; the backup keeps a full copy of config.toml.",
        "{count} Profile mit Umgebungsvariablen werden entfernt, ihre Variablen mit ihnen; die Sicherung behält eine vollständige Kopie der config.toml.",
    ),
    (
        "1 profile with environment variables is removed, and its variables with it; the backup keeps a full copy of config.toml.",
        "1 Profil mit Umgebungsvariablen wird entfernt, seine Variablen mit ihm; die Sicherung behält eine vollständige Kopie der config.toml.",
    ),
    ("{count} to check", "{count} zu prüfen"),
    (
        "{added} new · {changed} changed · {removed} removed · {unchanged} unchanged",
        "{added} neu · {changed} geändert · {removed} entfernt · {unchanged} unverändert",
    ),
    (
        "Profile environment variables are not exported; local ones are kept.",
        "Umgebungsvariablen der Profile werden nicht exportiert; die hiesigen bleiben erhalten.",
    ),
    (
        "{count} lists marked “Only on this device” stay as they are.",
        "{count} als „Nur auf diesem Gerät“ markierte Listen bleiben, wie sie sind.",
    ),
    (
        "1 list marked “Only on this device” stays as it is.",
        "1 als „Nur auf diesem Gerät“ markierte Liste bleibt, wie sie ist.",
    ),
    (
        "Each plugin opens the install review; you decide about its rights again.",
        "Jedes Plugin öffnet die Installationsprüfung; du entscheidest erneut über seine Rechte.",
    ),
    ("version {version}", "Version {version}"),
    ("update {old} → {new}", "Update {old} → {new}"),
    (
        "differs from the installed one",
        "weicht vom installierten ab",
    ),
    ("Signed", "Signiert"),
    ("allowed there: {rights}", "dort erlaubt: {rights}"),
    // The settings page.
    ("Export & Import", "Export & Import"),
    ("Export", "Exportieren"),
    ("Exporting…", "Exportiere …"),
    ("Exported to {path}.", "Exportiert nach {path}."),
    (
        "{count} lists marked “Only on this device” are left out.",
        "{count} als „Nur auf diesem Gerät“ markierte Listen werden ausgelassen.",
    ),
    (
        "1 list marked “Only on this device” is left out.",
        "1 als „Nur auf diesem Gerät“ markierte Liste wird ausgelassen.",
    ),
    (
        "Never exported: the session, histories, secrets, host lists marked “Only on this device” and settings of this device (font size, interface size, blur, software rendering, log level, recording folder, dropdown screen, meter hardware, VPN names, profile environment variables).",
        "Nie exportiert: die Sitzung, Verläufe, Geheimnisse, als „Nur auf diesem Gerät“ markierte Hostlisten und Einstellungen dieses Geräts (Schriftgröße, Größe der Oberfläche, Unschärfe, Software-Rendering, Log-Stufe, Ordner für Aufzeichnungen, Bildschirm des Dropdowns, Hardware der Leistungsanzeige, VPN-Namen, Umgebungsvariablen der Profile).",
    ),
    // Writing the export file.
    (
        "{count} color scheme files cannot be used and are left out.",
        "{count} Farbschema-Dateien sind nicht brauchbar und werden ausgelassen.",
    ),
    (
        "1 color scheme file cannot be used and is left out.",
        "1 Farbschema-Datei ist nicht brauchbar und wird ausgelassen.",
    ),
    (
        "The plugin {name} cannot be exported: {error}",
        "Das Plugin {name} kann nicht exportiert werden: {error}",
    ),
    (
        "A plugin cannot be exported: {problem}",
        "Ein Plugin kann nicht exportiert werden: {problem}",
    ),
    (
        "The export would be larger than 64 MB; leave out the plugins and try again.",
        "Der Export wäre größer als 64 MB; lass die Plugins weg und versuche es noch einmal.",
    ),
    (
        "Enter a full path (or one starting with ~/).",
        "Gib einen vollständigen Pfad ein (oder einen, der mit ~/ beginnt).",
    ),
    (
        "Enter the path of a file, not of a folder.",
        "Gib den Pfad einer Datei ein, nicht den eines Ordners.",
    ),
    (
        "The folder {folder} does not exist.",
        "Den Ordner {folder} gibt es nicht.",
    ),
    (
        "{file} already exists; choose another name.",
        "{file} gibt es schon; wähle einen anderen Namen.",
    ),
    (
        "Could not write {file}: {error}",
        "{file} konnte nicht geschrieben werden: {error}",
    ),
    // The import.
    ("Import", "Importieren"),
    ("Importing…", "Importiere …"),
    ("Merge", "Zusammenführen"),
    ("Replace", "Ersetzen"),
    ("Show changes", "Änderungen zeigen"),
    ("Hide changes", "Änderungen ausblenden"),
    ("Check", "Prüfen"),
    ("Unusable", "Unbrauchbar"),
    (
        "Cannot be imported: {reason}",
        "Kann nicht importiert werden: {reason}",
    ),
    (
        "Or drop a .patina-export file on the window (X11 only). Nothing changes before you import.",
        "Oder zieh eine .patina-export-Datei auf das Fenster (nur X11). Nichts ändert sich, bevor du importierst.",
    ),
    (
        "{file}: from Patina {version}, exported {date}",
        "{file}: von Patina {version}, exportiert am {date}",
    ),
    (
        "Imported: {areas}. The previous state was saved as {path}; import that file with “Replace” to go back.",
        "Importiert: {areas}. Der vorherige Stand wurde als {path} gesichert; importiere diese Datei mit „Ersetzen“, um zurückzugehen.",
    ),
    ("Imported: {areas}.", "Importiert: {areas}."),
    (
        "There is no file for host lists here.",
        "Hier gibt es keine Datei für Hostlisten.",
    ),
    (
        "There is no folder for color schemes here.",
        "Hier gibt es keinen Ordner für Farbschemata.",
    ),
    (
        "The import was stopped: the current state could not be backed up ({error}). Nothing was changed.",
        "Der Import wurde abgebrochen: Der aktuelle Stand konnte nicht gesichert werden ({error}). Nichts wurde geändert.",
    ),
    ("there is no folder for it", "es gibt keinen Ordner dafür"),
    (
        "Something changed since the file was loaded; nothing was imported. Check the preview and import again.",
        "Seit dem Laden der Datei hat sich etwas geändert; nichts wurde importiert. Prüfe die Vorschau und importiere erneut.",
    ),
    (
        "Could not remove {file}: {error}",
        "{file} konnte nicht entfernt werden: {error}",
    ),
    (
        "{file} would be larger than allowed; it was not changed.",
        "{file} wäre größer als erlaubt; die Datei wurde nicht geändert.",
    ),
    (
        "{file} was not changed: the backup before the import does not hold it.",
        "{file} wurde nicht geändert: Die Sicherung vor dem Import enthält die Datei nicht.",
    ),
    (
        "{file} is not written: the file of that name here is not a color scheme Patina can use (a link, a file it cannot read, or past the first 32).",
        "{file} wird nicht geschrieben: Die Datei dieses Namens hier ist kein Farbschema, das Patina nutzen kann (ein Link, eine nicht lesbare Datei oder nach den ersten 32).",
    ),
    (
        "The whole config.toml, with the settings of this device and the environment variables of the profiles, was saved as {path}.",
        "Die ganze config.toml, mit den Einstellungen dieses Geräts und den Umgebungsvariablen der Profile, wurde als {path} gesichert.",
    ),
    (
        "The plugin {name} from the import was left out: another plugin file was opened for review.",
        "Das Plugin {name} aus dem Import wurde ausgelassen: Eine andere Plugin-Datei wurde zur Prüfung geöffnet.",
    ),
    // Imported plugins in the install review
    (
        "From the import: its rights are asked for again. Only those on by default that the other device allowed are on.",
        "Aus dem Import: Seine Rechte werden neu abgefragt. Eingeschaltet sind nur die standardmäßig aktiven, die das andere Gerät erlaubt hat.",
    ),
    (
        "More plugins from the import wait for your review: {count}",
        "Weitere Plugins aus dem Import warten auf deine Prüfung: {count}",
    ),
    (
        "Allowed on the other device: {rights}",
        "Auf dem anderen Gerät erlaubt: {rights}",
    ),
    // Saved broadcast selections and plugin approvals in the export (added at the merge).
    (
        "{count} saved broadcast selections do not fit and are left out.",
        "{count} gespeicherte Broadcast-Auswahlen passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "1 saved broadcast selection does not fit and is left out.",
        "1 gespeicherte Broadcast-Auswahl passt nicht mehr hinein und wird ausgelassen.",
    ),
    (
        "{count} saved broadcast selections hold only hosts of lists marked “Only on this device” and are left out.",
        "{count} gespeicherte Broadcast-Auswahlen enthalten nur Hosts von als „Nur auf diesem Gerät“ markierten Listen und werden ausgelassen.",
    ),
    (
        "1 saved broadcast selection holds only hosts of lists marked “Only on this device” and is left out.",
        "1 gespeicherte Broadcast-Auswahl enthält nur Hosts von als „Nur auf diesem Gerät“ markierten Listen und wird ausgelassen.",
    ),
    (
        "{count} saved broadcast selections name hosts of lists marked “Only on this device”; the export leaves those hosts out.",
        "{count} gespeicherte Broadcast-Auswahlen nennen Hosts von als „Nur auf diesem Gerät“ markierten Listen; der Export lässt diese Hosts weg.",
    ),
    (
        "1 saved broadcast selection names hosts of lists marked “Only on this device”; the export leaves those hosts out.",
        "1 gespeicherte Broadcast-Auswahl nennt Hosts von als „Nur auf diesem Gerät“ markierten Listen; der Export lässt diese Hosts weg.",
    ),
    (
        "There is no file for saved broadcast selections here.",
        "Hier gibt es keine Datei für gespeicherte Broadcast-Auswahlen.",
    ),
    (
        "Servers approved on the other device: {names}",
        "Auf dem anderen Gerät freigegebene Server: {names}",
    ),
    (
        "Channels approved on the other device: {names}",
        "Auf dem anderen Gerät freigegebene Kanäle: {names}",
    ),
];
