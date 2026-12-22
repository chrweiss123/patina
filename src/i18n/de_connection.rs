// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (ended and disconnected connections). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Connection ended (exit code {code})",
        "Verbindung beendet (Exit-Code {code})",
    ),
    ("Connection ended", "Verbindung beendet"),
    ("Disconnected – {host}", "Getrennt – {host}"),
    ("Reconnect (R)", "Neu verbinden (R)"),
    ("Close (Enter)", "Schließen (Enter)"),
    ("Connect all", "Alle verbinden"),
    (
        "Could not connect to {host}: {error}",
        "Verbindung zu {host} ließ sich nicht starten: {error}",
    ),
];
