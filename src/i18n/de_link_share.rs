// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (live sharing, security status of remote connections, emergency stop:
//! `remote/share/`). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Menu, palette, settings page
    ("Share pane…", "Pane teilen …"),
    ("Shared pane…", "Geteiltes Pane …"),
    ("Share pane", "Pane teilen"),
    (
        "Only while the system policy allows sharing",
        "Nur wenn die Systemrichtlinie Teilen erlaubt",
    ),
    ("Show remote access", "Fernzugriff anzeigen"),
    (
        "Emergency stop: end all remote connections and shares",
        "Not-Aus: alle Fernverbindungen und Freigaben beenden",
    ),
    ("Sharing", "Teilen"),
    // Panel
    ("Emergency stop", "Not-Aus"),
    (
        "Ends every remote connection, share and guest access at once.",
        "Beendet sofort jede Fernverbindung, jede Freigabe und jeden Gastzugang.",
    ),
    (
        "Emergency stop: all remote connections and shares ended.",
        "Not-Aus: Alle Fernverbindungen und Freigaben sind beendet.",
    ),
    ("Share “{title}”", "„{title}“ teilen"),
    (
        "Viewers see what this pane shows (masked in presentation mode). Nobody may type until you allow it.",
        "Zuschauer sehen, was dieses Pane zeigt (im Präsentationsmodus maskiert). Tippen darf niemand, bis du es erlaubst.",
    ),
    (
        "No paired devices yet (Settings → Remote access).",
        "Noch keine gekoppelten Geräte (Einstellungen → Fernzugriff).",
    ),
    ("own device", "eigenes Gerät"),
    ("trusted", "vertraut"),
    ("guest", "Gast"),
    ("may not watch", "darf nicht zuschauen"),
    (
        "Invite a guest with a one-time code (view only, 1 minute)",
        "Gast mit Einmal-Code einladen (nur zuschauen, 1 Minute)",
    ),
    (
        "Invite a guest with a one-time code (view only, {count} minutes)",
        "Gast mit Einmal-Code einladen (nur zuschauen, {count} Minuten)",
    ),
    ("Share", "Teilen"),
    ("Shared panes", "Geteilte Panes"),
    ("End sharing", "Teilen beenden"),
    ("One-time code: {code}", "Einmal-Code: {code}"),
    (
        "valid for 1 more minute, for one guest",
        "noch 1 Minute gültig, für einen Gast",
    ),
    (
        "valid for {count} more minutes, for one guest",
        "noch {count} Minuten gültig, für einen Gast",
    ),
    ("offered", "angeboten"),
    ("watching", "schaut zu"),
    ("watching, may type", "schaut zu, darf tippen"),
    ("Allow typing", "Tippen erlauben"),
    ("Stop typing", "Tippen entziehen"),
    ("Watched panes", "Angesehene Panes"),
    ("ended", "beendet"),
    ("you may type", "du darfst tippen"),
    ("view only", "nur zuschauen"),
    ("“{title}” of {name}", "„{title}“ von {name}"),
    ("Leave", "Verlassen"),
    ("Watch", "Zuschauen"),
    ("Decline", "Ablehnen"),
    (
        "“{name}” wants to share “{title}” with you.",
        "„{name}“ möchte „{title}“ mit dir teilen.",
    ),
    (
        "“{name}” wants to share a pane with you.",
        "„{name}“ möchte ein Pane mit dir teilen.",
    ),
    ("Connections", "Verbindungen"),
    ("No remote connections.", "Keine Fernverbindungen."),
    // Security status
    ("Secure", "Sicher"),
    ("End-to-end encrypted", "Ende-zu-Ende verschlüsselt"),
    ("Post-quantum: {algorithms}", "Post-Quanten: {algorithms}"),
    ("Not post-quantum", "Nicht post-quanten-sicher"),
    ("Peer verified: {fingerprint}", "Gegenstelle verifiziert: {fingerprint}"),
    ("Path: {path}", "Weg: {path}"),
    ("Direct", "Direkt"),
    ("Relay “{name}”", "Relay „{name}“"),
    ("Outer layer: {outer}", "Äußere Schicht: {outer}"),
    ("None (direct path)", "Keine (direkter Weg)"),
    (
        "TLS 1.3, {group} (post-quantum)",
        "TLS 1.3, {group} (post-quanten-sicher)",
    ),
    (
        "TLS 1.3, {group} (not post-quantum)",
        "TLS 1.3, {group} (nicht post-quanten-sicher)",
    ),
    ("Next key update: {when}", "Nächster Schlüsselwechsel: {when}"),
    ("in less than a minute", "in weniger als einer Minute"),
    ("in 1 minute", "in 1 Minute"),
    ("in {count} minutes", "in {count} Minuten"),
    (
        "This device shows a new key (signed by its root key). Continue only if you expected a key change.",
        "Dieses Gerät zeigt einen neuen Schlüssel (von seinem Wurzelschlüssel signiert). Fahre nur fort, wenn du einen Schlüsselwechsel erwartet hast.",
    ),
    (
        "The outer layer of this connection is not post-quantum (the end-to-end layer still is). Continue?",
        "Die äußere Schicht dieser Verbindung ist nicht post-quanten-sicher (die Ende-zu-Ende-Schicht weiterhin). Fortfahren?",
    ),
    ("Continue", "Fortfahren"),
    (
        "The connection to “{name}” was ended: its outer layer is not post-quantum.",
        "Die Verbindung zu „{name}“ wurde beendet: Ihre äußere Schicht ist nicht post-quanten-sicher.",
    ),
    // Bars and tabs
    ("Live", "Live"),
    ("Manage", "Verwalten"),
    ("Shared · nobody watches yet", "Geteilt · noch schaut niemand zu"),
    ("Shared · watching: {names}", "Geteilt · schauen zu: {names}"),
    (" · may type: {names}", " · dürfen tippen: {names}"),
    ("Shared by {name} · view only", "Geteilt von {name} · nur zuschauen"),
    (
        "Shared by {name} · you may type",
        "Geteilt von {name} · du darfst tippen",
    ),
    ("{name} ended sharing", "{name} hat das Teilen beendet"),
    ("Shared: {title}", "Geteilt: {title}"),
    ("{name} (shared)", "{name} (geteilt)"),
    // Notices
    (
        "A watched pane cannot be shared again.",
        "Ein angesehenes Pane kann nicht weitergeteilt werden.",
    ),
    (
        "View only: the sharer has not allowed you to type.",
        "Nur zuschauen: Tippen wurde dir nicht erlaubt.",
    ),
    (
        "You may type in the shared pane now.",
        "Du darfst jetzt im geteilten Pane tippen.",
    ),
    (
        "Typing in the shared pane was stopped.",
        "Das Tippen im geteilten Pane wurde dir entzogen.",
    ),
    ("The shared pane was ended.", "Das geteilte Pane wurde beendet."),
    (
        "Guest access to shared panes ended.",
        "Gastzugänge zu geteilten Panes sind beendet.",
    ),
    ("“{name}” cannot be reached.", "„{name}“ ist nicht erreichbar."),
    (
        "This pane is connected to {host}, which matches your hint patterns.",
        "Dieses Pane ist mit {host} verbunden, das zu deinen Hinweis-Mustern passt.",
    ),
    (
        "This pane is attached to a VPN.",
        "Dieses Pane hängt an einem VPN.",
    ),
    // Refusals and policy
    (
        "The system policy does not allow sharing panes.",
        "Die Systemrichtlinie erlaubt kein Teilen von Panes.",
    ),
    (
        "The system policy does not allow sharing panes of flagged hosts or VPNs.",
        "Die Systemrichtlinie erlaubt kein Teilen von Panes markierter Hosts oder VPNs.",
    ),
    (
        "The system policy does not allow guests.",
        "Die Systemrichtlinie erlaubt keine Gäste.",
    ),
    (
        "Choose a device or invite a guest.",
        "Wähle ein Gerät oder lade einen Gast ein.",
    ),
    (
        "“{name}” may not do that at its trust level.",
        "„{name}“ darf das in seiner Vertrauensstufe nicht.",
    ),
    ("Sharing panes", "Panes teilen"),
    ("Guests with a one-time code", "Gäste mit Einmal-Code"),
    (
        "Sharing panes of flagged hosts and VPNs",
        "Panes markierter Hosts und VPNs teilen",
    ),
    ("Outer layer", "Äußere Schicht"),
    ("Post-quantum only", "Nur post-quanten-sicher"),
    // Settings
    ("Hint for these hosts", "Hinweis bei diesen Hosts"),
    (
        "Sharing a pane connected to a matching host shows a hint first (patterns as for live hosts, separated by commas).",
        "Ein Pane, das mit einem passenden Host verbunden ist, wird erst nach einem Hinweis geteilt (Muster wie bei Live-Hosts, durch Kommas getrennt).",
    ),
    ("Hint for panes with a VPN", "Hinweis bei Panes mit VPN"),
    ("Guests may watch for", "Gäste dürfen zuschauen für"),
    (
        "A one-time code and the guest's access end after this time.",
        "Ein Einmal-Code und der Zugang des Gasts enden nach dieser Zeit.",
    ),
    ("Guests stop watching after", "Gäste hören auf zuzuschauen nach"),
    (
        "Without typing in Patina for this long; locking the screen ends their access at once.",
        "So lange ohne Tippen in Patina; das Sperren des Bildschirms beendet ihren Zugang sofort.",
    ),
    ("Outer layer post-quantum only", "Äußere Schicht nur post-quanten-sicher"),
    (
        "Refuses relays whose TLS has no post-quantum key exchange (the access key is never sent to them) and ends such connections instead of asking.",
        "Lehnt Relays ab, deren TLS keinen Post-Quanten-Schlüsselaustausch hat (der Zugangsschlüssel wird ihnen nie geschickt), und beendet solche Verbindungen, statt nachzufragen.",
    ),
    ("1 minute", "1 Minute"),
    ("{count} minutes", "{count} Minuten"),
    (
        "A guest answered the code. Compare these digits with the guest's screen:",
        "Ein Gast hat den Code eingegeben. Vergleiche diese Ziffern mit dem Bildschirm des Gasts:",
    ),
    (
        "Guest paired: it joins once its connection is allowed.",
        "Gast gekoppelt: Er kommt dazu, sobald seine Verbindung erlaubt ist.",
    ),
    (
        "The digits differed: the code is used up.",
        "Die Ziffern waren verschieden: Der Code ist verbraucht.",
    ),
    (
        "Create the keys of this device first (Settings, Remote access).",
        "Erzeuge zuerst die Schlüssel dieses Geräts (Einstellungen, Fernzugriff).",
    ),
    (
        "No relay or direct path is set up for pairing yet.",
        "Für das Koppeln ist noch kein Relay und kein direkter Weg eingerichtet.",
    ),
    (
        "The code is no longer valid.",
        "Der Code gilt nicht mehr.",
    ),
];
