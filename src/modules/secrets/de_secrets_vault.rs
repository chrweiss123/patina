// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (Patina Secrets: the vault core, its names and entries, the security
//! key through the libfido2 tools). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The vault (secrets/mod.rs)
    ("There is no vault yet.", "Es gibt noch keinen Tresor."),
    ("A vault exists already.", "Es gibt schon einen Tresor."),
    (
        "The vault did not open: wrong password, wrong security key, or the vault file was changed.",
        "Der Tresor ließ sich nicht öffnen: falsches Passwort, falscher Sicherheitsschlüssel, oder die Tresordatei wurde verändert.",
    ),
    (
        "This is not a vault file this version of Patina can read.",
        "Das ist keine Tresordatei, die diese Version von Patina lesen kann.",
    ),
    ("The vault file is too large.", "Die Tresordatei ist zu groß."),
    (
        "The vault file asks for more memory or time for its key derivation than Patina allows; it is damaged or was changed. Your password was not used.",
        "Die Tresordatei verlangt für die Schlüsselableitung mehr Speicher oder Zeit, als Patina zulässt; sie ist beschädigt oder wurde verändert. Dein Passwort wurde nicht verwendet.",
    ),
    (
        "The vault opened, but its content is damaged.",
        "Der Tresor ließ sich öffnen, aber sein Inhalt ist beschädigt.",
    ),
    (
        "The vault password needs at least 8 characters.",
        "Das Tresorpasswort braucht mindestens 8 Zeichen.",
    ),
    (
        "A secret with this name in another case exists already.",
        "Ein Geheimnis mit diesem Namen in anderer Groß-/Kleinschreibung gibt es schon.",
    ),
    (
        "The vault is full (4096 entries or 16 MiB).",
        "Der Tresor ist voll (4096 Einträge oder 16 MiB).",
    ),
    (
        "Not enough memory to open the vault.",
        "Nicht genug Arbeitsspeicher, um den Tresor zu öffnen.",
    ),
    (
        "The vault file could not be read or written",
        "Die Tresordatei ließ sich nicht lesen oder schreiben",
    ),
    (
        "The vault file was changed elsewhere meanwhile; nothing was saved. Lock the vault and unlock it again.",
        "Die Tresordatei wurde inzwischen anderswo geändert; nichts wurde gespeichert. Sperre den Tresor und entsperre ihn wieder.",
    ),
    // Entries (secrets/model.rs)
    ("The value is empty.", "Der Wert ist leer."),
    ("The value is longer than 64 KiB.", "Der Wert ist länger als 64 KiB."),
    (
        "The user name is longer than 256 bytes.",
        "Der Benutzername ist länger als 256 Bytes.",
    ),
    (
        "The entry contains control characters.",
        "Der Eintrag enthält Steuerzeichen.",
    ),
    ("The note is longer than 16 KiB.", "Die Notiz ist länger als 16 KiB."),
    (
        "More than 64 places where the secret is used.",
        "Mehr als 64 Stellen, an denen das Geheimnis verwendet wird.",
    ),
    (
        "A place where the secret is used is longer than 256 bytes.",
        "Eine Stelle, an der das Geheimnis verwendet wird, ist länger als 256 Bytes.",
    ),
    // Names (secrets/name.rs)
    ("The name is empty.", "Der Name ist leer."),
    (
        "The name is longer than 64 characters.",
        "Der Name ist länger als 64 Zeichen.",
    ),
    (
        "A name may only contain letters A-Z, digits, '.', '_' and '-', and starts with a letter or a digit.",
        "Ein Name darf nur die Buchstaben A-Z, Ziffern, „.“, „_“ und „-“ enthalten und beginnt mit einem Buchstaben oder einer Ziffer.",
    ),
    // The security key (secrets/fido.rs)
    (
        "The FIDO2 tools are not installed (fido2-token, fido2-cred, fido2-assert). Install them with: sudo apt install fido2-tools",
        "Die FIDO2-Werkzeuge sind nicht installiert (fido2-token, fido2-cred, fido2-assert). Installiere sie mit: sudo apt install fido2-tools",
    ),
    (
        "More than one security key is plugged in: leave only the one to set up.",
        "Mehr als ein Sicherheitsschlüssel ist eingesteckt: lass nur den einzurichtenden stecken.",
    ),
    (
        "The security key did not confirm: not touched in time, another key, or its PIN is needed.",
        "Der Sicherheitsschlüssel hat nicht bestätigt: nicht rechtzeitig berührt, ein anderer Schlüssel, oder seine PIN wird gebraucht.",
    ),
    (
        "No security key is set up for the vault.",
        "Für den Tresor ist kein Sicherheitsschlüssel eingerichtet.",
    ),
];
