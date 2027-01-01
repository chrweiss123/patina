// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (remote access: this device's keys, pairing, trust levels, the device
//! list, the confirmation card, the policy keys). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Settings page
    ("Remote access", "Fernzugriff"),
    (
        "Reach your sessions from your other devices, end to end encrypted with post-quantum keys. Only this device decides who gets in; a relay only forwards what it cannot read.",
        "Erreiche deine Sitzungen von deinen anderen Geräten, Ende-zu-Ende verschlüsselt mit Post-Quanten-Schlüsseln. Nur dieses Gerät entscheidet, wer hereinkommt; ein Relay leitet nur weiter, was es nicht lesen kann.",
    ),
    (
        "This device has no keys for remote access yet. They are made once and kept in the system keyring; only the public part is saved in devices.toml.",
        "Dieses Gerät hat noch keine Schlüssel für den Fernzugriff. Sie werden einmal erzeugt und im Schlüsselbund des Systems aufbewahrt; nur der öffentliche Teil steht in devices.toml.",
    ),
    ("Creating…", "Wird erzeugt …"),
    ("Create keys", "Schlüssel erzeugen"),
    ("Fingerprint of this device", "Fingerprint dieses Geräts"),
    (
        "Compare it with what the other device shows for this one. It stays the same when the device key is renewed.",
        "Vergleiche ihn mit dem, was das andere Gerät für dieses anzeigt. Er bleibt gleich, wenn der Geräteschlüssel erneuert wird.",
    ),
    ("Name shown to other devices", "Name für andere Geräte"),
    ("Name of this device", "Name dieses Geräts"),
    ("Enter saves it.", "Eingabetaste speichert ihn."),
    (
        "Renew the device key? Paired devices learn the new key with the next connection.",
        "Geräteschlüssel erneuern? Gekoppelte Geräte lernen den neuen Schlüssel bei der nächsten Verbindung.",
    ),
    ("Renew", "Erneuern"),
    ("Renew the device key", "Geräteschlüssel erneuern"),
    (
        "A new key, signed by this device's root key. Use it when the old one may have been seen.",
        "Ein neuer Schlüssel, signiert vom Wurzelschlüssel dieses Geräts. Nutze es, wenn der alte gesehen worden sein könnte.",
    ),
    ("Renewing…", "Wird erneuert …"),
    ("Unlock keyring", "Schlüsselbund entsperren"),
    // Pairing
    ("Pair a device", "Gerät koppeln"),
    (
        "Pairing connects two of your Patina installations once: one shows a code, the other enters it, then both compare the same digits. Choose first what the other device may do here.",
        "Die Kopplung verbindet zwei deiner Patina-Installationen einmalig: eine zeigt einen Code, die andere gibt ihn ein, dann vergleichen beide dieselben Ziffern. Wähle vorher, was das andere Gerät hier darf.",
    ),
    (
        "Add a relay or turn on the direct path first (see below).",
        "Trage zuerst einen Relay ein oder schalte den Direktweg ein (siehe unten).",
    ),
    ("Show a pairing code", "Kopplungscode anzeigen"),
    (
        "This device shows a QR code; the other device scans or pastes it.",
        "Dieses Gerät zeigt einen QR-Code; das andere Gerät scannt oder fügt ihn ein.",
    ),
    ("Show code", "Code anzeigen"),
    ("Pair", "Koppeln"),
    ("Enter a pairing code", "Kopplungscode eingeben"),
    (
        "The code or QR text the other device shows.",
        "Der Code oder QR-Text, den das andere Gerät zeigt.",
    ),
    (
        "The pairing code is hidden while presentation mode is on.",
        "Der Kopplungscode ist verborgen, solange der Präsentationsmodus an ist.",
    ),
    (
        "Scan this code with the other device, or paste its text there:",
        "Scanne diesen Code mit dem anderen Gerät oder füge dort seinen Text ein:",
    ),
    (
        "Enter this code on the other device:",
        "Gib diesen Code auf dem anderen Gerät ein:",
    ),
    ("Waiting for the other device…", "Warte auf das andere Gerät …"),
    ("Show a code to type instead", "Stattdessen Code zum Abtippen zeigen"),
    (
        "Do these digits match on both screens?",
        "Stimmen diese Ziffern auf beiden Bildschirmen überein?",
    ),
    (
        "Store the pairing only if the other device shows exactly the same digits.",
        "Speichere die Kopplung nur, wenn das andere Gerät genau dieselben Ziffern zeigt.",
    ),
    ("Name for the other device", "Name für das andere Gerät"),
    ("They match", "Sie stimmen überein"),
    ("They differ", "Sie weichen ab"),
    ("The pairing was cancelled.", "Die Kopplung wurde abgebrochen."),
    (
        "The other device did not answer in time. Start the pairing again.",
        "Das andere Gerät hat nicht rechtzeitig geantwortet. Starte die Kopplung neu.",
    ),
    (
        "The connection to the other device was lost.",
        "Die Verbindung zum anderen Gerät ist abgerissen.",
    ),
    (
        "The pairing failed: wrong code, or another device answered. The code is used up; start again.",
        "Die Kopplung ist fehlgeschlagen: falscher Code, oder ein anderes Gerät hat geantwortet. Der Code ist verbraucht; starte neu.",
    ),
    ("No pairing code could be made.", "Es konnte kein Kopplungscode erzeugt werden."),
    (
        "No relay could be reached for the pairing.",
        "Für die Kopplung war kein Relay erreichbar.",
    ),
    ("This is not a pairing code.", "Das ist kein Kopplungscode."),
    ("Paired with “{name}”.", "Mit „{name}“ gekoppelt."),
    (
        "The pairing is no longer there; start again.",
        "Die Kopplung ist nicht mehr vorhanden; starte neu.",
    ),
    // Trust levels and rights
    ("Own device", "Eigenes Gerät"),
    ("Guest", "Gast"),
    ("view", "zuschauen"),
    ("type", "tippen"),
    ("existing sessions", "vorhandene Sitzungen"),
    ("new sessions", "neue Sitzungen"),
    ("files", "Dateien"),
    ("no rights", "keine Rechte"),
    ("15 min", "15 Min."),
    ("No end", "Ohne Ende"),
    ("1 hour", "1 Stunde"),
    ("1 day", "1 Tag"),
    ("The system policy lets no device in.", "Die Systemrichtlinie lässt kein Gerät herein."),
    (
        "Own device: connects without asking, with the rights ticked here.",
        "Eigenes Gerät: verbindet sich ohne Nachfrage, mit den hier angehakten Rechten.",
    ),
    (
        "Trusted: every connection must be allowed on this device; it only sees and types in sessions you share with it.",
        "Vertraut: jede Verbindung muss auf diesem Gerät erlaubt werden; es sieht und tippt nur in Sitzungen, die du mit ihm teilst.",
    ),
    (
        "Guest: every connection must be allowed, it watches shared sessions and types only where you let it, and its access ends.",
        "Gast: jede Verbindung muss erlaubt werden, er schaut geteilten Sitzungen zu und tippt nur, wo du es erlaubst, und sein Zugang endet.",
    ),
    // Devices
    ("Devices", "Geräte"),
    ("No paired devices yet.", "Noch keine gekoppelten Geräte."),
    ("Device", "Gerät"),
    ("counts as {level} (system policy)", "gilt als {level} (Systemrichtlinie)"),
    ("blocked", "gesperrt"),
    ("expired", "abgelaufen"),
    ("until {time}", "bis {time}"),
    ("last contact {time}", "letzter Kontakt {time}"),
    ("never connected", "nie verbunden"),
    ("1 connection", "1 Verbindung"),
    ("{count} connections", "{count} Verbindungen"),
    ("Unblock", "Entsperren"),
    ("Change", "Ändern"),
    (
        "Remove “{name}” and its key? It can only connect again after a new pairing.",
        "„{name}“ und seinen Schlüssel entfernen? Es kann sich erst nach einer neuen Kopplung wieder verbinden.",
    ),
    ("The device was removed.", "Das Gerät wurde entfernt."),
    // Keys
    ("The keys of this device are not available.", "Die Schlüssel dieses Geräts sind nicht verfügbar."),
    ("The device key could not be renewed.", "Der Geräteschlüssel konnte nicht erneuert werden."),
    (
        "The system policy does not allow this trust level.",
        "Die Systemrichtlinie erlaubt diese Vertrauensstufe nicht.",
    ),
    ("Too many paired devices.", "Zu viele gekoppelte Geräte."),
    (
        "Another Patina window runs remote access: change the devices there.",
        "Ein anderes Patina-Fenster betreibt den Fernzugriff: Ändere die Geräte dort.",
    ),
    (
        "This device is blocked – unblock it first.",
        "Dieses Gerät ist gesperrt – entsperre es zuerst.",
    ),
    ("The keys could not be made.", "Die Schlüssel konnten nicht erzeugt werden."),
    ("The keys of this device are ready.", "Die Schlüssel dieses Geräts sind bereit."),
    ("The device key was renewed.", "Der Geräteschlüssel wurde erneuert."),
    ("The keys were read from the keyring.", "Die Schlüssel wurden aus dem Schlüsselbund gelesen."),
    (
        "No system keyring (Secret Service) found. Remote access keeps its keys only there.",
        "Kein Schlüsselbund des Systems (Secret Service) gefunden. Der Fernzugriff bewahrt seine Schlüssel nur dort auf.",
    ),
    (
        "The saved key of a paired device is not valid.",
        "Der gespeicherte Schlüssel eines gekoppelten Geräts ist ungültig.",
    ),
    // Files
    (
        "devices.toml: 1 device or line could not be read and is ignored.",
        "devices.toml: 1 Gerät oder Zeile konnte nicht gelesen werden und wird ignoriert.",
    ),
    (
        "devices.toml: {count} devices or lines could not be read and are ignored.",
        "devices.toml: {count} Geräte oder Zeilen konnten nicht gelesen werden und werden ignoriert.",
    ),
    (
        "The paired devices file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Datei der gekoppelten Geräte hatte Inhalt, den Patina nicht behalten konnte; die vorige Fassung wurde als {path} gesichert.",
    ),
    // Confirmation card
    ("“{name}” wants to connect", "„{name}“ möchte sich verbinden"),
    (
        "{level} · via {route} · fingerprint {fingerprint}",
        "{level} · über {route} · Fingerprint {fingerprint}",
    ),
    ("It asks for: {rights}", "Es möchte: {rights}"),
    (
        "Access ends at {time} at the latest.",
        "Der Zugang endet spätestens um {time}.",
    ),
    (
        "Only allow what you expect: compare the fingerprint with the other device if in doubt. Enter denies.",
        "Erlaube nur, was du erwartest: vergleiche im Zweifel den Fingerprint mit dem anderen Gerät. Die Eingabetaste lehnt ab.",
    ),
    ("Deny", "Ablehnen"),
    ("Watch only", "Nur zuschauen"),
    ("Allow", "Erlauben"),
    // Policy
    ("Longest guest access", "Längster Gastzugang"),
    ("No guests", "Keine Gäste"),
    ("{minutes} min", "{minutes} Min."),
    // Pairing directly (LAN, WireGuard)
    ("Pair directly", "Direkt koppeln"),
    (
        "Without a relay, on the LAN or WireGuard: this device shows a code and listens on the approved addresses of the direct path until the pairing ends.",
        "Ohne Relay, im LAN oder über WireGuard: Dieses Gerät zeigt einen Code und lauscht auf den freigegebenen Adressen des Direktwegs, bis die Kopplung endet.",
    ),
    (
        "Without a relay, on the LAN or WireGuard: add an address to listen on under “Direct path” first.",
        "Ohne Relay, im LAN oder über WireGuard: Trage zuerst unter „Direktweg“ eine Adresse zum Lauschen ein.",
    ),
    (
        "Address of the other device, only to pair directly (192.168.1.20:7450)",
        "Adresse des anderen Geräts, nur zum direkten Koppeln (192.168.1.20:7450)",
    ),
    (
        "Enter the address with its port, such as 192.168.1.20:7450 or [fd00::2]:7450.",
        "Gib die Adresse mit Port ein, etwa 192.168.1.20:7450 oder [fd00::2]:7450.",
    ),
    (
        "… and one of these addresses as the other device's address:",
        "… und eine dieser Adressen als Adresse des anderen Geräts:",
    ),
    (
        "Too many direct pairings failed. Wait a few minutes or pair through a relay.",
        "Zu viele direkte Kopplungen sind fehlgeschlagen. Warte einige Minuten oder kopple über ein Relay.",
    ),
    (
        "The direct pairing could not listen on any approved address of the direct path.",
        "Die direkte Kopplung konnte auf keiner freigegebenen Adresse des Direktwegs lauschen.",
    ),
    (
        "This is not an address of a single device with a port.",
        "Das ist keine Adresse eines einzelnen Geräts mit Port.",
    ),
    (
        "The other device could not be reached on the direct path.",
        "Das andere Gerät war über den Direktweg nicht erreichbar.",
    ),
];
