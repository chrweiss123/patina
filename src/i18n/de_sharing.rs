// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (shared ssh connections: settings, pill, menu, notices). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Policy
    ("Shared ssh connections", "Geteilte ssh-Verbindungen"),
    // Pane header, context menu, palette
    ("shared connection", "geteilte Verbindung"),
    (
        "Further panes to this host use this ssh connection without logging in again. “Disconnect shared connection” ends it for all of them.",
        "Weitere Panes zu diesem Host nutzen diese ssh-Verbindung ohne neue Anmeldung. „Geteilte Verbindung trennen“ beendet sie für alle.",
    ),
    ("Disconnect shared connection", "Geteilte Verbindung trennen"),
    (
        "Only for panes with a shared ssh connection",
        "Nur bei Panes mit geteilter ssh-Verbindung",
    ),
    (
        "Ends the ssh connection the panes to {host} share",
        "Beendet die ssh-Verbindung, die sich die Panes zu {host} teilen",
    ),
    // Disconnecting
    (
        "The shared ssh connection to {host} ends as well.",
        "Die geteilte ssh-Verbindung zu {host} wird ebenfalls beendet.",
    ),
    (
        "Shared connection to {host} ended.",
        "Geteilte Verbindung zu {host} beendet.",
    ),
    (
        "No shared connection to {host} was open.",
        "Zu {host} war keine geteilte Verbindung offen.",
    ),
    (
        "Could not end the shared connection to {host}: {error}",
        "Die geteilte Verbindung zu {host} ließ sich nicht beenden: {error}",
    ),
    // Why Patina does not share
    (
        "Your ssh configuration sets up connection sharing itself (ControlMaster, ControlPath or ControlPersist), so Patina leaves it to ssh.",
        "Deine ssh-Konfiguration richtet das Teilen von Verbindungen selbst ein (ControlMaster, ControlPath oder ControlPersist), daher überlässt Patina es ssh.",
    ),
    (
        "Patina cannot read all of your ssh configuration, so it leaves connection sharing to ssh.",
        "Patina kann deine ssh-Konfiguration nicht vollständig lesen und überlässt das Teilen von Verbindungen daher ssh.",
    ),
    (
        "Not available here: the runtime folder ($XDG_RUNTIME_DIR) is missing or not private.",
        "Hier nicht verfügbar: Der Laufzeitordner ($XDG_RUNTIME_DIR) fehlt oder ist nicht privat.",
    ),
    (
        "Not available here: the path of the runtime folder is too long or unusual for ssh's control sockets.",
        "Hier nicht verfügbar: Der Pfad des Laufzeitordners ist für die Steuer-Sockets von ssh zu lang oder ungewöhnlich.",
    ),
    // Control commands
    (
        "Only ssh connections can be shared.",
        "Nur ssh-Verbindungen lassen sich teilen.",
    ),
    (
        "ssh did not answer in time.",
        "ssh hat nicht rechtzeitig geantwortet.",
    ),
    (
        "ssh gave no usable answer.",
        "ssh hat keine verwertbare Antwort gegeben.",
    ),
];
