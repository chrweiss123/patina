// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin repositories: the list format, the repository client and the
//! author tool `patina --plugin-tool`). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Addresses and requests
    (
        "This is not a valid repository address (https://name/path/).",
        "Das ist keine gültige Repository-Adresse (https://name/pfad/).",
    ),
    (
        "Repository addresses must start with https://.",
        "Repository-Adressen müssen mit https:// beginnen.",
    ),
    (
        "The repository could not be reached: {error}",
        "Das Repository war nicht erreichbar: {error}",
    ),
    (
        "The repository did not answer in time.",
        "Das Repository hat nicht rechtzeitig geantwortet.",
    ),
    (
        "The repository answered with status {status}.",
        "Das Repository hat mit Status {status} geantwortet.",
    ),
    (
        "The repository moved to {url}; add that address instead.",
        "Das Repository ist nach {url} umgezogen; trage stattdessen diese Adresse ein.",
    ),
    (
        "The repository sent more data than allowed.",
        "Das Repository hat mehr Daten geschickt als erlaubt.",
    ),
    // The list
    (
        "The plugin list is not UTF-8 text.",
        "Die Plugin-Liste ist kein UTF-8-Text.",
    ),
    (
        "The plugin list is not valid JSON: {error}",
        "Die Plugin-Liste ist kein gültiges JSON: {error}",
    ),
    (
        "The plugin list needs a newer version of Patina.",
        "Die Plugin-Liste braucht eine neuere Version von Patina.",
    ),
    (
        "The plugin list is not valid (“{field}”).",
        "Die Plugin-Liste ist nicht gültig („{field}“).",
    ),
    (
        "The plugin list names “{name}” twice.",
        "Die Plugin-Liste nennt „{name}“ doppelt.",
    ),
    (
        "The repository is now signed with a different key. Patina does not use it. If its owner announced a new key, remove the repository and add it again.",
        "Das Repository ist jetzt mit einem anderen Schlüssel signiert. Patina verwendet es nicht. Hat sein Betreiber einen neuen Schlüssel angekündigt, entferne das Repository und füge es neu hinzu.",
    ),
    (
        "The signature of the plugin list is not valid.",
        "Die Signatur der Plugin-Liste ist nicht gültig.",
    ),
    (
        "The signature was made for another plugin list.",
        "Die Signatur wurde für eine andere Plugin-Liste erstellt.",
    ),
    (
        "The repository sent an older plugin list than before; it is not used.",
        "Das Repository hat eine ältere Plugin-Liste als zuvor geschickt; sie wird nicht verwendet.",
    ),
    (
        "The repository's key differs from the key you entered.",
        "Der Schlüssel des Repositorys weicht vom eingegebenen Schlüssel ab.",
    ),
    // Plugin files
    (
        "The plugin file has another size than the list says.",
        "Die Plugin-Datei hat eine andere Größe, als die Liste angibt.",
    ),
    (
        "The checksum of the plugin file does not match the list.",
        "Die Prüfsumme der Plugin-Datei passt nicht zur Liste.",
    ),
    (
        "Plugins from repositories must be signed.",
        "Plugins aus Repositorys müssen signiert sein.",
    ),
    (
        "The plugin's signature is not valid: {error}",
        "Die Signatur des Plugins ist nicht gültig: {error}",
    ),
    (
        "The plugin is signed with another key than the list says.",
        "Das Plugin ist mit einem anderen Schlüssel signiert, als die Liste angibt.",
    ),
    (
        "The plugin is signed with another key than the version you installed before. Install it from a file if you trust the new key.",
        "Das Plugin ist mit einem anderen Schlüssel signiert als die zuvor installierte Version. Installiere es aus einer Datei, wenn du dem neuen Schlüssel vertraust.",
    ),
    (
        "The plugin's manifest does not match the list (“{field}”).",
        "Das Manifest des Plugins passt nicht zur Liste („{field}“).",
    ),
    (
        "This is an older version than the one installed.",
        "Das ist eine ältere Version als die installierte.",
    ),
    (
        "This plugin needs Patina {version} or newer.",
        "Dieses Plugin braucht Patina {version} oder neuer.",
    ),
    // Managing repositories
    (
        "At most {count} repositories can be added.",
        "Es können höchstens {count} Repositorys hinzugefügt werden.",
    ),
    (
        "A repository with this name already exists.",
        "Ein Repository mit diesem Namen gibt es schon.",
    ),
    (
        "A repository with this address already exists.",
        "Ein Repository mit dieser Adresse gibt es schon.",
    ),
    (
        "The repository no longer lists this plugin.",
        "Das Repository führt dieses Plugin nicht mehr.",
    ),
    (
        "Could not save the repository data: {error}",
        "Die Repository-Daten konnten nicht gespeichert werden: {error}",
    ),
    // The system policy
    (
        "The system policy does not allow plugin repositories.",
        "Die Systemrichtlinie erlaubt keine Plugin-Repositorys.",
    ),
    (
        "The system policy switched off the official repository.",
        "Die Systemrichtlinie hat das offizielle Repository abgeschaltet.",
    ),
    (
        "The system policy no longer lists this repository.",
        "Die Systemrichtlinie führt dieses Repository nicht mehr.",
    ),
    (
        "The system policy does not allow repositories of your own.",
        "Die Systemrichtlinie erlaubt keine eigenen Repositorys.",
    ),
    (
        "The system policy does not allow repositories with this key.",
        "Die Systemrichtlinie erlaubt keine Repositorys mit diesem Schlüssel.",
    ),
    (
        "Only with these keys: {list}",
        "Nur mit diesen Schlüsseln: {list}",
    ),
    ("Plugin repositories", "Plugin-Repositorys"),
    ("Official repository", "Offizielles Repository"),
    ("Your own repositories", "Eigene Repositorys"),
    (
        "Repositories set by the administrator",
        "Von der Administration vorgegebene Repositorys",
    ),
    (
        "Line {line}: plugin repository without a valid name, address or key, or given twice (left out).",
        "Zeile {line}: Plugin-Repository ohne gültigen Namen, gültige Adresse oder gültigen Schlüssel oder doppelt angegeben (ausgelassen).",
    ),
    // The author tool (patina --plugin-tool)
    (
        "Could not make a temporary folder.",
        "Es konnte kein temporärer Ordner angelegt werden.",
    ),
    (
        "minisign was not found; it is needed to sign.",
        "minisign wurde nicht gefunden; es wird zum Signieren gebraucht.",
    ),
    (
        "minisign failed ({status}).",
        "minisign ist fehlgeschlagen ({status}).",
    ),
    (
        "The secret key does not belong to the public key.",
        "Der geheime Schlüssel gehört nicht zum öffentlichen Schlüssel.",
    ),
    (
        "{file} is not a WebAssembly module.",
        "{file} ist kein WebAssembly-Modul.",
    ),
    (
        "The repository name must be one line of at most {max} characters.",
        "Der Name des Repositorys muss eine Zeile mit höchstens {max} Zeichen sein.",
    ),
    (
        "{file}: {plugins}, generated {generated}",
        "{file}: {plugins}, erstellt {generated}",
    ),
    (
        "Key: {key}",
        "Schlüssel: {key}",
    ),
    (
        "{name}: {plugins}, generated {generated}",
        "{name}: {plugins}, erstellt {generated}",
    ),
    ("1 plugin", "1 Plugin"),
    (
        "{count} plugins",
        "{count} Plugins",
    ),
    (
        "{count} entries of the list are not valid.",
        "{count} Einträge der Liste sind ungültig.",
    ),
    (
        "1 entry of the list is not valid.",
        "1 Eintrag der Liste ist ungültig.",
    ),
    (
        "Problem",
        "Problem",
    ),
    (
        "{file} holds another key than --pub.",
        "{file} enthält einen anderen Schlüssel als --pub.",
    ),
    ("{file} is missing.", "{file} fehlt."),
    ("Blocked, see below", "Gesperrt, siehe unten"),
];

#[cfg(test)]
mod tests {
    #[test]
    fn the_repository_files_are_translated() {
        for source in [
            include_str!("../plugin/repo.rs"),
            include_str!("../repo_client.rs"),
            include_str!("../plugin_tool.rs"),
        ] {
            crate::i18n::tests::assert_translated(source);
        }
    }
}
