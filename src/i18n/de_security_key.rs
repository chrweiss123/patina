// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (remote access: the security key touch before a connection with a
//! paired device). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "No security key found: plug it in and try again.",
        "Kein Sicherheitsschlüssel gefunden: Stecke ihn ein und versuche es noch einmal.",
    ),
    (
        "The security key cannot be opened: the system gives no access to it (install your distribution's udev rules for FIDO keys, e.g. the libfido2 package).",
        "Der Sicherheitsschlüssel lässt sich nicht öffnen: Das System gibt keinen Zugriff darauf (installiere die udev-Regeln deiner Distribution für FIDO-Schlüssel, z. B. das Paket libfido2).",
    ),
    (
        "The security key was not touched within 30 seconds.",
        "Der Sicherheitsschlüssel wurde nicht innerhalb von 30 Sekunden berührt.",
    ),
    (
        "This security key is not the one set up for this device.",
        "Dieser Sicherheitsschlüssel ist nicht der für dieses Gerät eingerichtete.",
    ),
    (
        "The answer of the security key did not verify.",
        "Die Antwort des Sicherheitsschlüssels ließ sich nicht bestätigen.",
    ),
    (
        "The system policy requires a security key for this device: set one up under Change.",
        "Die Richtlinie des Systems verlangt für dieses Gerät einen Sicherheitsschlüssel: Richte unter „Ändern“ einen ein.",
    ),
    (
        "The security key confirmation was cancelled.",
        "Die Bestätigung mit dem Sicherheitsschlüssel wurde abgebrochen.",
    ),
    (
        "The security key reported an error.",
        "Der Sicherheitsschlüssel hat einen Fehler gemeldet.",
    ),
    (
        "A paired device was not let in: {reason}",
        "Ein gekoppeltes Gerät wurde nicht hereingelassen: {reason}",
    ),
    (
        "No connection to a paired device: {reason}",
        "Keine Verbindung zu einem gekoppelten Gerät: {reason}",
    ),
    (
        "Touch your security key within 30 seconds to go on. Enter denies.",
        "Berühre innerhalb von 30 Sekunden deinen Sicherheitsschlüssel, um fortzufahren. Enter lehnt ab.",
    ),
    (
        "Security key set up: it must be touched before every connection with this device.",
        "Sicherheitsschlüssel eingerichtet: Er muss vor jeder Verbindung mit diesem Gerät berührt werden.",
    ),
    (
        "Security key taken off this device.",
        "Sicherheitsschlüssel von diesem Gerät entfernt.",
    ),
    (
        "Touch your security key now (within 30 seconds).",
        "Berühre jetzt deinen Sicherheitsschlüssel (innerhalb von 30 Sekunden).",
    ),
    ("security key", "Sicherheitsschlüssel"),
    ("Security key", "Sicherheitsschlüssel"),
    (
        "Touch a security key (YubiKey or another FIDO key) before every connection with this device, either way.",
        "Vor jeder Verbindung mit diesem Gerät, in beide Richtungen, einen Sicherheitsschlüssel (YubiKey oder einen anderen FIDO-Schlüssel) berühren.",
    ),
    ("Take off", "Entfernen"),
    ("Set up", "Einrichten"),
    (
        "Security key for paired devices",
        "Sicherheitsschlüssel für gekoppelte Geräte",
    ),
    ("Required for every connection", "Für jede Verbindung verlangt"),
];
