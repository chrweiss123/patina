// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugins, stage 2: network requests, API tokens). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Fetch answers (plugin API 2)
    (
        "an answer that asks for requests may hold nothing else",
        "eine Antwort, die Anfragen verlangt, darf nichts anderes enthalten",
    ),
    (
        "the requests are not in the format of the plugin API",
        "die Anfragen entsprechen nicht dem Format der Plugin-API",
    ),
    (
        "an answer may ask for one or two requests",
        "eine Antwort darf eine oder zwei Anfragen verlangen",
    ),
    (
        "every request needs its own id",
        "jede Anfrage braucht ihre eigene ID",
    ),
    (
        "the state is not text of at most 8 KiB",
        "der Zustand ist kein Text von höchstens 8 KiB",
    ),
    (
        "too many rounds of requests",
        "zu viele Runden von Anfragen",
    ),
    // Servers (review and details)
    ("Servers it may contact", "Server, die es kontaktieren darf"),
    (
        "HTTPS only, certificate checked, no redirects to other servers, at most 10 requests a minute. Every request is logged (server, status, size).",
        "Nur HTTPS, Zertifikat geprüft, keine Umleitung auf andere Server, höchstens 10 Anfragen pro Minute. Jede Anfrage wird protokolliert (Server, Status, Größe).",
    ),
    (
        "With screen reading and network access on, this plugin can send what a pane shows to its servers.",
        "Mit Bildschirm-Lesen und Netzwerkzugriff kann dieses Plugin an seine Server schicken, was ein Pane zeigt.",
    ),
    // Activity
    ("with token", "mit Token"),
    // Tokens (review, details, notices)
    ("Gets the token", "Bekommt den Token"),
    (
        "Asks for a token (“{label}”). You enter it after installing; Patina keeps it in the system keyring and sends it only to: {hosts}.",
        "Braucht einen Token („{label}“). Du gibst ihn nach der Installation ein; Patina bewahrt ihn im System-Schlüsselbund auf und schickt ihn nur an: {hosts}.",
    ),
    ("Token", "Token"),
    ("Set", "Gesetzt"),
    ("Not set", "Nicht gesetzt"),
    ("Locked", "Gesperrt"),
    ("No keyring", "Kein Schlüsselbund"),
    ("Set…", "Setzen …"),
    ("Change…", "Ändern …"),
    ("Unlock", "Entsperren"),
    ("Save in keyring", "Im Schlüsselbund speichern"),
    ("Remove token", "Token entfernen"),
    (
        "Remove the token from the keyring?",
        "Den Token aus dem Schlüsselbund entfernen?",
    ),
    ("Sent only to: {hosts}", "Geht nur an: {hosts}"),
    (
        "A token is 1 to 4096 visible ASCII characters, without spaces.",
        "Ein Token besteht aus 1 bis 4096 sichtbaren ASCII-Zeichen, ohne Leerzeichen.",
    ),
    (
        "No system keyring (Secret Service) found. Patina does not save the token anywhere else.",
        "Kein System-Schlüsselbund (Secret Service) gefunden. Patina speichert den Token nirgendwo sonst.",
    ),
    ("The keyring is locked.", "Der Schlüsselbund ist gesperrt."),
    ("The keyring failed: {error}", "Fehler im Schlüsselbund: {error}"),
    (
        "The keyring's question was cancelled.",
        "Die Abfrage des Schlüsselbunds wurde abgebrochen.",
    ),
    (
        "The saved token is not valid.",
        "Der gespeicherte Token ist ungültig.",
    ),
    (
        "The keyring has no default collection.",
        "Der Schlüsselbund hat keine Standard-Sammlung.",
    ),
    (
        "Token saved in the system keyring.",
        "Token im System-Schlüsselbund gespeichert.",
    ),
    (
        "Patina plugin “{plugin}”: {label}",
        "Patina-Plugin „{plugin}“: {label}",
    ),
    (
        "Plugin “{plugin}” needs a token: Settings → Plugins → {plugin}.",
        "Plugin „{plugin}“ braucht einen Token: Einstellungen → Plugins → {plugin}.",
    ),
    (
        "Plugin “{plugin}” needs its token: Settings → Plugins.",
        "Plugin „{plugin}“ braucht seinen Token: Einstellungen → Plugins.",
    ),
    (
        "Plugin “{plugin}” cannot use its token: the keyring is locked. Unlock it in Settings → Plugins.",
        "Plugin „{plugin}“ kann seinen Token nicht nutzen: Der Schlüsselbund ist gesperrt. Entsperre ihn unter Einstellungen → Plugins.",
    ),
    (
        "Plugin “{plugin}” cannot use a token: no system keyring (Secret Service) found.",
        "Plugin „{plugin}“ kann keinen Token nutzen: kein System-Schlüsselbund (Secret Service) gefunden.",
    ),
    (
        "Plugin “{plugin}” could not read its token from the system keyring.",
        "Plugin „{plugin}“ konnte seinen Token nicht aus dem System-Schlüsselbund lesen.",
    ),
    // Data channels between plugins.
    (
        "Publish data for other plugins",
        "Daten für andere Plugins veröffentlichen",
    ),
    ("Read data of other plugins", "Daten anderer Plugins lesen"),
    ("Publishes for other plugins", "Veröffentlicht für andere Plugins"),
    ("Reads from other plugins", "Liest von anderen Plugins"),
    ("From “{plugin}”", "Von „{plugin}“"),
    (
        "Plugin “{plugin}” is not installed.",
        "Plugin „{plugin}“ ist nicht installiert.",
    ),
    (
        "Kept in memory only; other plugins read it only where you allow it.",
        "Nur im Arbeitsspeicher; andere Plugins lesen es nur, wo du es erlaubst.",
    ),
    ("a command may not publish", "ein Befehl darf nichts veröffentlichen"),
    (
        "the name of a channel is not valid",
        "der Name eines Kanals ist nicht gültig",
    ),
    (
        "the data of a channel is larger than 16 KiB",
        "die Daten eines Kanals sind größer als 16 KiB",
    ),
    // Review fixes
    (
        "Plugin: {plugin} · reads the screen and can send it to its servers",
        "Plugin: {plugin} · liest den Bildschirm und kann ihn an seine Server senden",
    ),
    (
        "Plugin: {plugin} · reads the screen, sends text and can send it to its servers",
        "Plugin: {plugin} · liest den Bildschirm, sendet Text und kann ihn an seine Server senden",
    ),
    (
        "Plugin: {plugin} · reads the screen and can publish it in its channels",
        "Plugin: {plugin} · liest den Bildschirm und kann ihn in seinen Kanälen veröffentlichen",
    ),
    (
        "With screen reading and publishing on, what this plugin reads from a pane can reach its channels through its store.",
        "Mit Bildschirm-Lesen und Veröffentlichen kann, was dieses Plugin aus einem Pane liest, über seinen Speicher in seine Kanäle gelangen.",
    ),
    (
        "The plugin's requests were stopped.",
        "Die Anfragen des Plugins wurden angehalten.",
    ),
    (
        "Removed, but its token could not be removed from the system keyring: {error}",
        "Entfernt, aber sein Token konnte nicht aus dem System-Schlüsselbund entfernt werden: {error}",
    ),
    // Bughunt fixes
    (
        "Not installed: the token saved for this plugin could not be removed from the system keyring: {error}",
        "Nicht installiert: Der für dieses Plugin gespeicherte Token konnte nicht aus dem System-Schlüsselbund entfernt werden: {error}",
    ),
    (
        "Keeps the saved token (“{label}”) and sends it only to: {hosts}.",
        "Behält den gespeicherten Token („{label}“) und schickt ihn nur an: {hosts}.",
    ),
];
