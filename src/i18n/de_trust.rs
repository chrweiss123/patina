// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (trusted plugin sources: repositories and signing keys whose plugins
//! install and update without the rights review). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // System policy
    ("Trusted plugin sources", "Vertrauenswürdige Plugin-Quellen"),
    ("no repositories", "keine Repositorys"),
    ("no signing keys", "keine Signierschlüssel"),
    // Installing
    (
        "Plugin “{plugin}” is being installed from the trusted source “{source}”.",
        "Plugin „{plugin}“ wird aus der vertrauenswürdigen Quelle „{source}“ installiert.",
    ),
    ("from trusted source {source}", "aus vertrauenswürdiger Quelle {source}"),
    // Settings → Plugins
    (
        "New rights and servers are ticked; untick what you do not want.",
        "Neue Rechte und Server sind angehakt; entferne die Haken bei dem, was du nicht willst.",
    ),
    ("Trust this source?", "Dieser Quelle vertrauen?"),
    ("Trust", "Vertrauen"),
    ("Trusted", "Vertrauenswürdig"),
    ("Stop trusting", "Nicht mehr vertrauen"),
    ("Trust…", "Vertrauen …"),
    ("Trusted source", "Vertrauenswürdige Quelle"),
    ("Trust this key…", "Diesem Schlüssel vertrauen …"),
    ("Trusted sources: {hint}", "Vertrauenswürdige Quellen: {hint}"),
    (
        "Plugins from “{name}” will install and update without asking for their rights: they get every right they ask for. Their rights stay visible on their tiles, every install is in the action log, and the repository's signature and files are still checked.",
        "Plugins aus „{name}“ werden ohne Rückfrage zu ihren Rechten installiert und aktualisiert: Sie bekommen jedes Recht, das sie anfordern. Ihre Rechte bleiben auf ihren Kacheln sichtbar, jede Installation steht im Aktionsprotokoll, und Signatur und Dateien des Repositorys werden weiterhin geprüft.",
    ),
    (
        "Trusted signing keys: plugins signed with them install and update without asking.",
        "Vertrauenswürdige Signierschlüssel: Damit signierte Plugins werden ohne Rückfrage installiert und aktualisiert.",
    ),
    (
        "This key is trusted: plugins signed with it install and update without asking.",
        "Diesem Schlüssel wird vertraut: Damit signierte Plugins werden ohne Rückfrage installiert und aktualisiert.",
    ),
    (
        "Plugins signed with this key (by “{author}”) will install and update without asking for their rights: they get every right they ask for. Their rights stay visible on their tiles, every install is in the action log, and the signature is still checked.",
        "Mit diesem Schlüssel (von „{author}“) signierte Plugins werden ohne Rückfrage zu ihren Rechten installiert und aktualisiert: Sie bekommen jedes Recht, das sie anfordern. Ihre Rechte bleiben auf ihren Kacheln sichtbar, jede Installation steht im Aktionsprotokoll, und die Signatur wird weiterhin geprüft.",
    ),
];
