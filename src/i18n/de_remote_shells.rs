// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the kept shells of paired devices: `remote/shells_app.rs`,
//! `remote/paths/shells_client.rs`, their part of the "Remote access" page). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Shells", "Shells"),
    ("Refresh", "Aktualisieren"),
    ("New shell", "Neue Shell"),
    ("Shell {id}", "Shell {id}"),
    ("active {time}", "aktiv {time}"),
    ("started {time}", "gestartet {time}"),
    ("open elsewhere", "anderswo geöffnet"),
    (
        "No kept shells on this device.",
        "Auf diesem Gerät werden keine Shells gehalten.",
    ),
    ("{shell} on {device}", "{shell} auf {device}"),
    (
        "Kept shells on “{name}”…",
        "Gehaltene Shells auf „{name}“ …",
    ),
    ("Kept shells on “{name}”", "Gehaltene Shells auf „{name}“"),
    ("Paired device", "Gekoppeltes Gerät"),
    (
        "Remote access is not running: add a relay or turn on the direct path first.",
        "Der Fernzugriff läuft nicht: Füge zuerst ein Relay hinzu oder schalte den Direktweg ein.",
    ),
    (
        "The other device does not allow this device to do that.",
        "Das andere Gerät erlaubt diesem Gerät das nicht.",
    ),
    (
        "This shell is no longer there.",
        "Diese Shell gibt es nicht mehr.",
    ),
    (
        "The other device keeps no shells now (its session service is not running).",
        "Das andere Gerät hält gerade keine Shells (sein Sitzungsdienst läuft nicht).",
    ),
    (
        "The other device did not understand the request.",
        "Das andere Gerät hat die Anfrage nicht verstanden.",
    ),
    (
        "The other device does not allow typing here; you can only watch.",
        "Das andere Gerät erlaubt hier kein Tippen; du kannst nur zusehen.",
    ),
    (
        "The shell on the other device ended.",
        "Die Shell auf dem anderen Gerät wurde beendet.",
    ),
];
