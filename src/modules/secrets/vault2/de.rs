// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations of the vault format 2 (its errors). Key = English text exactly as passed
//! to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "The vault did not open: wrong password, recovery code or security key, or the vault file was changed.",
        "Der Tresor ließ sich nicht öffnen: falsches Passwort, falscher Wiederherstellungscode oder Sicherheitsschlüssel, oder die Tresordatei wurde verändert.",
    ),
    ("The vault file is damaged.", "Die Tresordatei ist beschädigt."),
    (
        "The key derivation settings are outside the allowed range (at least 64 MiB and 3 passes, at most 4 GiB and 16 passes).",
        "Die Einstellungen der Schlüsselableitung liegen außerhalb des erlaubten Bereichs (mindestens 64 MiB und 3 Durchgänge, höchstens 4 GiB und 16 Durchgänge).",
    ),
    (
        "These settings are weaker than the vault has had. Confirm to lower the protection on purpose.",
        "Diese Einstellungen sind schwächer, als der Tresor sie hatte. Bestätige, um den Schutz bewusst zu senken.",
    ),
    (
        "The vault file is older than the last one this computer saw. Someone may have put an old copy in its place. Open it only if you restored it on purpose.",
        "Die Tresordatei ist älter als die letzte, die dieser Rechner gesehen hat. Vielleicht hat jemand eine alte Kopie an ihre Stelle gelegt. Öffne sie nur, wenn du sie absichtlich wiederhergestellt hast.",
    ),
    (
        "Not enough free memory for this key derivation setting",
        "Nicht genug freier Speicher für diese Einstellung der Schlüsselableitung",
    ),
    (
        "The system could not give random numbers.",
        "Das System konnte keine Zufallszahlen liefern.",
    ),
    ("The encryption failed.", "Die Verschlüsselung ist fehlgeschlagen."),
    (
        "The recovery code is not valid. Check it for typing mistakes.",
        "Der Wiederherstellungscode ist ungültig. Prüfe ihn auf Tippfehler.",
    ),
    (
        "The second factor (security key) did not answer.",
        "Der zweite Faktor (Sicherheitsschlüssel) hat nicht geantwortet.",
    ),
    ("There is no such lock.", "Dieses Schloss gibt es nicht."),
    (
        "The last way into the vault cannot be removed.",
        "Der letzte Zugang zum Tresor lässt sich nicht entfernen.",
    ),
    ("The vault holds at most 16 locks.", "Der Tresor fasst höchstens 16 Schlösser."),
    (
        "Enter the vault password for this.",
        "Gib dafür das Tresorpasswort ein.",
    ),
    (
        "Some security keys or key files are not at hand; their locks would be lost.",
        "Einige Sicherheitsschlüssel oder Schlüsseldateien sind nicht zur Hand; ihre Schlösser gingen verloren.",
    ),
    (
        "This file is not a valid, intact vault backup.",
        "Diese Datei ist keine gültige, unversehrte Tresorsicherung.",
    ),
    (
        "This security key has a credential longer than the vault holds (at most 900 bytes). Use another security key.",
        "Dieser Sicherheitsschlüssel hat eine längere Kennung, als der Tresor fasst (höchstens 900 Bytes). Nimm einen anderen Sicherheitsschlüssel.",
    ),
    (
        "This is not a vault of the version before 3.1.",
        "Das ist kein Tresor der Version vor 3.1.",
    ),
    (
        "The file with the KeePass keys next to the vault does not belong to this vault or is damaged. KeePass files stay locked until you unlock them and switch on \"Unlock with the vault\" again.",
        "Die Datei mit den KeePass-Schlüsseln neben dem Tresor gehört nicht zu diesem Tresor oder ist beschädigt. KeePass-Dateien bleiben gesperrt, bis du sie entsperrst und „Mit dem Tresor entsperren“ erneut einschaltest.",
    ),
    (
        "The file with the KeePass keys could not be read or written",
        "Die Datei mit den KeePass-Schlüsseln konnte nicht gelesen oder geschrieben werden",
    ),
];
