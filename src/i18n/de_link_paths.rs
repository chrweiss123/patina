// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (remote access: relays, the direct path, reachability, outgoing
//! connections, the `[remote]` policy keys of the paths). Key = English text exactly as passed
//! to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // relays.toml
    ("relays.toml could not be read.", "relays.toml konnte nicht gelesen werden."),
    ("relays.toml could not be saved.", "relays.toml konnte nicht gespeichert werden."),
    (
        "relays.toml: 1 entry could not be read and is ignored.",
        "relays.toml: 1 Eintrag konnte nicht gelesen werden und wird übergangen.",
    ),
    (
        "relays.toml: {count} entries could not be read and are ignored.",
        "relays.toml: {count} Einträge konnten nicht gelesen werden und werden übergangen.",
    ),
    // Adding and removing relays
    ("The relay “{name}” was added.", "Das Relay „{name}“ wurde hinzugefügt."),
    ("The relay “{name}” was removed.", "Das Relay „{name}“ wurde entfernt."),
    (
        "This relay is still being removed; try again in a moment.",
        "Dieses Relay wird noch entfernt; versuch es gleich noch einmal.",
    ),
    (
        "This relay is being added right now; try again in a moment.",
        "Dieses Relay wird gerade hinzugefügt; versuch es gleich noch einmal.",
    ),
    (
        "This is not an invitation line of patina-relay.",
        "Das ist keine Einladungszeile von patina-relay.",
    ),
    (
        "Name, host, port or path are not usable.",
        "Name, Host, Port oder Pfad sind nicht verwendbar.",
    ),
    (
        "A relay with this name exists already.",
        "Ein Relay mit diesem Namen gibt es schon.",
    ),
    ("The one-time code is missing.", "Der Einmalcode fehlt."),
    (
        "At most {count} listen addresses.",
        "Höchstens {count} Adressen zum Lauschen.",
    ),
    (
        "{address} cannot be listened on: never all interfaces, and a port is needed.",
        "Auf {address} kann nicht gelauscht werden: nie auf allen Schnittstellen, und ein Port ist nötig.",
    ),
    (
        "The access key saved for this relay is not valid.",
        "Der für dieses Relay gespeicherte Zugangsschlüssel ist ungültig.",
    ),
    // Status of the remote end
    (
        "Remote access is running in this window.",
        "Der Fernzugriff läuft in diesem Fenster.",
    ),
    (
        "The system policy switched remote access off.",
        "Die Systemrichtlinie hat den Fernzugriff abgeschaltet.",
    ),
    (
        "This device has no remote access keys yet, or the keyring is locked.",
        "Dieses Gerät hat noch keine Schlüssel für den Fernzugriff, oder der Schlüsselbund ist gesperrt.",
    ),
    (
        "No relay and no direct path to use.",
        "Kein Relay und kein Direktweg verfügbar.",
    ),
    (
        "Another Patina window runs remote access.",
        "Ein anderes Patina-Fenster betreibt den Fernzugriff.",
    ),
    // Relay connections
    ("TLS", "TLS"),
    ("WebSocket", "WebSocket"),
    ("Behind a reverse proxy", "Hinter einem Reverse-Proxy"),
    (
        "Post-quantum connection ({group})",
        "Post-Quanten-Verbindung ({group})",
    ),
    (
        "Not post-quantum ({group}): the connection to the relay could be recorded now and broken later.",
        "Nicht Post-Quanten-sicher ({group}): Die Verbindung zum Relay könnte heute mitgeschnitten und später gebrochen werden.",
    ),
    ("Not in use", "Nicht in Gebrauch"),
    ("Connected · {outer}", "Verbunden · {outer}"),
    ("Not connected: {why}", "Nicht verbunden: {why}"),
    ("Not reachable: {error}", "Nicht erreichbar: {error}"),
    (
        "The relay's identity does not match the pinned one.",
        "Die Identität des Relays passt nicht zur gespeicherten.",
    ),
    (
        "The relay's outer layer is not post-quantum (refused).",
        "Die äußere Schicht des Relays ist nicht Post-Quanten-sicher (abgelehnt).",
    ),
    ("The relay refused: {reason}", "Das Relay lehnt ab: {reason}"),
    ("The relay broke the protocol.", "Das Relay hat das Protokoll verletzt."),
    (
        "This relay speaks an older or newer protocol: update Patina and patina-relay together (relay protocol 2 since Patina 2.3).",
        "Dieses Relay spricht ein älteres oder neueres Protokoll: Patina und patina-relay gemeinsam aktualisieren (Relay-Protokoll 2 seit Patina 2.3).",
    ),
    (
        "this device's access key is blocked at this relay",
        "der Zugangsschlüssel dieses Geräts ist an diesem Relay gesperrt",
    ),
    (
        "this device's access key waits for approval by the relay's admins",
        "der Zugangsschlüssel dieses Geräts wartet auf Freigabe durch die Admins des Relays",
    ),
    (
        "No access key for this relay yet.",
        "Noch kein Zugangsschlüssel für dieses Relay.",
    ),
    // Outgoing connections
    (
        "This device is not paired, blocked, or its keys are locked.",
        "Dieses Gerät ist nicht gekoppelt, gesperrt, oder seine Schlüssel sind gesperrt.",
    ),
    (
        "This device has no remote access keys yet.",
        "Dieses Gerät hat noch keine Schlüssel für den Fernzugriff.",
    ),
    (
        "No path to the other device: no direct path and no relay connected.",
        "Kein Weg zum anderen Gerät: kein Direktweg und kein Relay verbunden.",
    ),
    ("The other device did not answer.", "Das andere Gerät hat nicht geantwortet."),
    (
        "The other device refused the connection.",
        "Das andere Gerät hat die Verbindung abgelehnt.",
    ),
    (
        "The other device ended the connection.",
        "Das andere Gerät hat die Verbindung beendet.",
    ),
    (
        "The other device answered something unexpected.",
        "Das andere Gerät hat etwas Unerwartetes geantwortet.",
    ),
    // Settings page: relays
    ("Relays", "Relays"),
    (
        "A relay forwards the encrypted traffic between your devices when they cannot reach each other directly. Run your own (patina-relay) and add it with the invitation line it prints; Patina connects only to relays listed here.",
        "Ein Relay leitet den verschlüsselten Verkehr zwischen deinen Geräten weiter, wenn sie sich nicht direkt erreichen. Betreibe dein eigenes (patina-relay) und füge es mit der Einladungszeile hinzu, die es ausgibt; Patina verbindet sich nur mit Relays, die hier stehen.",
    ),
    (
        "The system policy allows only the relays it sets.",
        "Die Systemrichtlinie erlaubt nur die Relays, die sie vorgibt.",
    ),
    ("No relays yet.", "Noch keine Relays."),
    (
        "Remove the relay “{name}” and its access key?",
        "Das Relay „{name}“ und seinen Zugangsschlüssel entfernen?",
    ),
    ("set by the system policy", "von der Systemrichtlinie vorgegeben"),
    ("Up", "Nach oben"),
    ("Add a relay", "Relay hinzufügen"),
    (
        "Paste the line patina-relay invite printed (it begins with patina-relay://). The relay's fingerprint in it is pinned.",
        "Füge die Zeile ein, die patina-relay invite ausgegeben hat (sie beginnt mit patina-relay://). Der Fingerprint des Relays darin wird fest gespeichert.",
    ),
    ("Adding…", "Wird hinzugefügt …"),
    ("Add by hand…", "Von Hand hinzufügen …"),
    ("Port", "Port"),
    ("WebSocket path", "WebSocket-Pfad"),
    (
        "One-time code from patina-relay invite",
        "Einmalcode von patina-relay invite",
    ),
    (
        "Compare this fingerprint with the one patina-relay prints on the relay (patina-relay fingerprint). Add the relay only if they are the same.",
        "Vergleiche diesen Fingerprint mit dem, den patina-relay auf dem Relay ausgibt (patina-relay fingerprint). Füge das Relay nur hinzu, wenn beide gleich sind.",
    ),
    ("Same fingerprint: add", "Gleicher Fingerprint: hinzufügen"),
    ("Fetch fingerprint", "Fingerprint abrufen"),
    ("There is no relay named “{name}”.", "Es gibt kein Relay namens „{name}“."),
    (
        "“{text}” is not an address with a port.",
        "„{text}“ ist keine Adresse mit Port.",
    ),
    // Settings page: reachability
    ("Reachability", "Erreichbarkeit"),
    (
        "Paired devices may connect to this device",
        "Gekoppelte Geräte dürfen sich mit diesem Gerät verbinden",
    ),
    (
        "Off: this device only connects to others; it holds no address for them and answers nobody.",
        "Aus: Dieses Gerät verbindet sich nur mit anderen; es hält keine Adresse für sie bereit und antwortet niemandem.",
    ),
    ("Also while Patina is closed", "Auch wenn Patina geschlossen ist"),
    (
        "The session service keeps the kept shells reachable for your own devices while no window is open. Trusted devices and guests need a window, since someone has to allow them.",
        "Der Sitzungsdienst hält die gehaltenen Shells für deine eigenen Geräte erreichbar, solange kein Fenster offen ist. Vertraute Geräte und Gäste brauchen ein Fenster, weil jemand sie zulassen muss.",
    ),
    (
        "Relays and reverse proxies without a post-quantum key exchange in TLS are refused, and the access key is never sent to them.",
        "Relays und Reverse-Proxys ohne Post-Quanten-Schlüsselaustausch in TLS werden abgelehnt, und der Zugangsschlüssel wird ihnen nie geschickt.",
    ),
    ("Direct path (LAN, WireGuard)", "Direktweg (LAN, WireGuard)"),
    (
        "The system policy does not allow the direct path.",
        "Die Systemrichtlinie erlaubt den Direktweg nicht.",
    ),
    (
        "Listens only on the addresses below, never on all interfaces. Unknown devices get no answer.",
        "Lauscht nur auf den Adressen unten, nie auf allen Schnittstellen. Unbekannte Geräte bekommen keine Antwort.",
    ),
    ("Listen addresses", "Lauschadressen"),
    (
        "This device's addresses with a port, e.g. 192.168.1.10:7450 or the WireGuard address. Enter saves.",
        "Adressen dieses Geräts mit Port, z. B. 192.168.1.10:7450 oder die WireGuard-Adresse. Eingabetaste speichert.",
    ),
    // Settings page: paths to paired devices
    ("Paths to paired devices", "Wege zu gekoppelten Geräten"),
    (
        "How this device reaches each paired device: its direct address (tried first) and the relays to use, in order, separated by commas. Empty: all relays.",
        "Wie dieses Gerät jedes gekoppelte Gerät erreicht: seine Direktadresse (zuerst versucht) und die Relays in Reihenfolge, durch Kommas getrennt. Leer: alle Relays.",
    ),
    ("Relays, e.g. home, work", "Relays, z. B. home, work"),
    ("Direct address (optional)", "Direktadresse (optional)"),
    // Policy page
    (
        "The system policy does not allow remote access.",
        "Die Systemrichtlinie erlaubt keinen Fernzugriff.",
    ),
    (
        "The system policy does not allow this relay.",
        "Die Systemrichtlinie erlaubt dieses Relay nicht.",
    ),
    ("Any relay", "Jedes Relay"),
    ("Forbidden relays", "Verbotene Relays"),
    ("Preset relays", "Vorgegebene Relays"),
    ("Direct path", "Direktweg"),
];
