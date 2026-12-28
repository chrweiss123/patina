// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (team libraries: the settings page, the git messages, the review of a
//! fetch, the publish list, the badges, the policy). Key = English text exactly as passed to
//! `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Names and kinds
    ("Team library", "Team-Bibliothek"),
    ("Team libraries", "Team-Bibliotheken"),
    ("Library: {name}", "Bibliothek: {name}"),
    ("Rule", "Regel"),
    ("Plugin data", "Plugin-Daten"),
    // Checks of what is typed
    (
        "Use an https:// or ssh:// URL, user@host:path, a file:// URL or an absolute path.",
        "Nutze eine https://- oder ssh://-URL, benutzer@host:pfad, eine file://-URL oder einen absoluten Pfad.",
    ),
    (
        "An https URL must not contain a user name or password: set up a git credential helper (git config credential.helper).",
        "Eine https-URL darf keinen Benutzernamen und kein Passwort enthalten: Richte einen git-Credential-Helper ein (git config credential.helper).",
    ),
    (
        "The URL must not contain a password: git asks your credential helper or ssh agent.",
        "Die URL darf kein Passwort enthalten: git fragt deinen Credential-Helper oder ssh-Agenten.",
    ),
    ("The branch name is not valid.", "Der Zweigname ist ungültig."),
    ("Give the library a name.", "Gib der Bibliothek einen Namen."),
    // Policy
    (
        "The system policy does not allow team libraries.",
        "Die Systemrichtlinie erlaubt keine Team-Bibliotheken.",
    ),
    (
        "The system policy does not allow this library.",
        "Die Systemrichtlinie erlaubt diese Bibliothek nicht.",
    ),
    ("Any library", "Jede Bibliothek"),
    ("Library URLs", "Bibliotheks-URLs"),
    // git
    (
        "git is not installed (it is needed for team libraries).",
        "git ist nicht installiert (es wird für Team-Bibliotheken gebraucht).",
    ),
    ("git could not be started: {error}", "git konnte nicht gestartet werden: {error}"),
    ("git took too long and was stopped.", "git brauchte zu lange und wurde beendet."),
    ("The library is too large.", "Die Bibliothek ist zu groß."),
    (
        "The library has changes you do not have yet: fetch them first.",
        "Die Bibliothek hat Änderungen, die du noch nicht hast: Ruf sie zuerst ab.",
    ),
    (
        "git needs your name and e-mail address for a commit: set user.name and user.email (git config --global).",
        "git braucht für einen Commit deinen Namen und deine E-Mail-Adresse: Setze user.name und user.email (git config --global).",
    ),
    ("git failed: {error}", "git ist fehlgeschlagen: {error}"),
    // Applying and publishing
    ("The list is full.", "Die Liste ist voll."),
    ("Host lists are not available here.", "Hostlisten sind hier nicht verfügbar."),
    ("Runbooks are not available here.", "Runbooks sind hier nicht verfügbar."),
    ("Plugin data are not available here.", "Plugin-Daten sind hier nicht verfügbar."),
    ("The item does not fit its folder.", "Der Eintrag passt nicht zu seinem Ordner."),
    (
        "The library state could not be saved.",
        "Der Stand der Bibliothek konnte nicht gespeichert werden.",
    ),
    (
        "This library was made by a newer Patina: update Patina to use it.",
        "Diese Bibliothek stammt von einem neueren Patina: Aktualisiere Patina, um sie zu nutzen.",
    ),
    (
        "The library's patina-library.toml cannot be read.",
        "Die patina-library.toml der Bibliothek ist nicht lesbar.",
    ),
    (
        "The library has changes: apply them, then publish.",
        "Die Bibliothek hat Änderungen: Übernimm sie, dann veröffentliche.",
    ),
    (
        "Fetched: check the changes below and apply them.",
        "Abgerufen: Prüfe die Änderungen unten und übernimm sie.",
    ),
    (
        "Your items changed since the fetch: check the changes again.",
        "Deine Einträge haben sich seit dem Abrufen geändert: Prüfe die Änderungen erneut.",
    ),
    (
        "Apply or discard the changes from “{name}” first.",
        "Übernimm oder verwirf zuerst die Änderungen aus „{name}“.",
    ),
    (
        "1 item here could not be read and stays as it is.",
        "1 Eintrag hier konnte nicht gelesen werden und bleibt, wie er ist.",
    ),
    (
        "{count} items here could not be read and stay as they are.",
        "{count} Einträge hier konnten nicht gelesen werden und bleiben, wie sie sind.",
    ),
    (
        "It is removed as soon as git is done.",
        "Sie wird entfernt, sobald git fertig ist.",
    ),
    (
        "The library's repository is larger than {size}: the fetch was stopped and nothing was applied.",
        "Das Repository der Bibliothek ist größer als {size}: Das Abrufen wurde gestoppt, nichts wurde übernommen.",
    ),
    ("Nothing to publish.", "Nichts zu veröffentlichen."),
    ("Check what will be published.", "Prüfe, was veröffentlicht wird."),
    ("Up to date.", "Auf dem neuesten Stand."),
    ("Publishing…", "Veröffentliche …"),
    ("Comparing…", "Vergleiche …"),
    ("Applying…", "Übernehme …"),
    (
        "Some of your items changed meanwhile and stay as they are: fetch again.",
        "Einige deiner Einträge haben sich inzwischen geändert und bleiben, wie sie sind: Rufe erneut ab.",
    ),
    ("Nothing was changed.", "Es wurde nichts geändert."),
    ("Nothing was published.", "Es wurde nichts veröffentlicht."),
    (
        "There are as many libraries as Patina keeps.",
        "Es gibt schon so viele Bibliotheken, wie Patina verwaltet.",
    ),
    (
        "Patina has no data folder for libraries.",
        "Patina hat keinen Datenordner für Bibliotheken.",
    ),
    (
        "Added: it goes out with the next publish.",
        "Hinzugefügt: Es geht mit dem nächsten Veröffentlichen hinaus.",
    ),
    (
        "Copied as “{name}”: your own, no library changes it.",
        "Kopiert als „{name}“: deine eigene Kopie, keine Bibliothek ändert sie.",
    ),
    ("The copy could not be made.", "Die Kopie konnte nicht angelegt werden."),
    ("Applied 1 change.", "1 Änderung übernommen."),
    ("Applied {count} changes.", "{count} Änderungen übernommen."),
    ("1 local copy kept.", "1 lokale Kopie behalten."),
    ("{count} local copies kept.", "{count} lokale Kopien behalten."),
    (
        "1 file of the library could not be used.",
        "1 Datei der Bibliothek war nicht verwendbar.",
    ),
    (
        "{count} files of the library could not be used.",
        "{count} Dateien der Bibliothek waren nicht verwendbar.",
    ),
    (
        "1 item could not be written here.",
        "1 Eintrag konnte hier nicht geschrieben werden.",
    ),
    (
        "{count} items could not be written here.",
        "{count} Einträge konnten hier nicht geschrieben werden.",
    ),
    ("Published 1 change.", "1 Änderung veröffentlicht."),
    ("Published {count} changes.", "{count} Änderungen veröffentlicht."),
    // The settings page
    (
        "A team library is a git repository with shared snippets, runbooks, host lists, rules and plugin data. Patina uses your git with your own credentials and stores no password. Nothing is fetched or published without a click.",
        "Eine Team-Bibliothek ist ein Git-Repository mit gemeinsamen Snippets, Runbooks, Hostlisten, Regeln und Plugin-Daten. Patina nutzt dein git mit deinen eigenen Zugangsdaten und speichert kein Passwort. Ohne Klick wird nichts abgerufen oder veröffentlicht.",
    ),
    ("Changes from the library", "Änderungen aus der Bibliothek"),
    ("Publish", "Veröffentlichen"),
    ("No team library yet.", "Noch keine Team-Bibliothek."),
    ("Libraries", "Bibliotheken"),
    ("Add a library", "Bibliothek hinzufügen"),
    (
        "Rules from a library always arrive switched off and never run without asking until you switch them on here.",
        "Regeln aus einer Bibliothek kommen immer ausgeschaltet an und laufen nie ohne Nachfrage, bis du sie hier einschaltest.",
    ),
    (
        "Remove the library “{name}”? Its items stay here as your own.",
        "Bibliothek „{name}“ entfernen? Ihre Einträge bleiben hier als deine eigenen.",
    ),
    ("Working…", "Läuft …"),
    ("Hide items", "Einträge ausblenden"),
    ("Items", "Einträge"),
    ("Fetch when Patina starts", "Beim Start von Patina abrufen"),
    (
        "No items from this library here yet.",
        "Noch keine Einträge dieser Bibliothek hier.",
    ),
    ("not yet published", "noch nicht veröffentlicht"),
    ("Make a local copy", "Lokale Kopie anlegen"),
    ("Add to this library", "Zu dieser Bibliothek hinzufügen"),
    (
        "From “{name}”. Nothing changes here until you apply it.",
        "Aus „{name}“. Hier ändert sich nichts, bis du es übernimmst.",
    ),
    ("changed here and in the library", "hier und in der Bibliothek geändert"),
    (
        "removed here, changed in the library",
        "hier entfernt, in der Bibliothek geändert",
    ),
    (
        "changed here, removed in the library",
        "hier geändert, in der Bibliothek entfernt",
    ),
    ("Conflict", "Konflikt"),
    ("Keep mine", "Meine behalten"),
    ("Take theirs", "Fremde übernehmen"),
    ("Keep both", "Beide behalten"),
    (
        "Choose for every conflict what to keep: nothing is overwritten without your choice.",
        "Wähle für jeden Konflikt, was bleibt: Ohne deine Wahl wird nichts überschrieben.",
    ),
    ("Discard", "Verwerfen"),
    (
        "To “{name}”: a commit with your git name, pushed without force.",
        "Nach „{name}“: ein Commit mit deinem git-Namen, ohne Force gepusht.",
    ),
    ("Ops team", "Ops-Team"),
    ("Git URL", "Git-URL"),
    ("Branch", "Zweig"),
    ("Add library", "Bibliothek hinzufügen"),
    ("Use this URL", "Diese URL nehmen"),
    (
        "ssh needs your key in the ssh agent and a known host key; https uses your git credential helper.",
        "ssh braucht deinen Schlüssel im ssh-Agenten und einen bekannten Host-Schlüssel; https nutzt deinen git-Credential-Helper.",
    ),
    (
        "1 library folder could not be read; Patina leaves it alone.",
        "1 Bibliotheksordner war nicht lesbar; Patina lässt ihn unverändert.",
    ),
    (
        "{count} library folders could not be read; Patina leaves them alone.",
        "{count} Bibliotheksordner waren nicht lesbar; Patina lässt sie unverändert.",
    ),
    ("1 item", "1 Eintrag"),
    ("{count} items", "{count} Einträge"),
    ("… and 1 more", "… und 1 weiterer"),
    ("… and {count} more", "… und {count} weitere"),
];
