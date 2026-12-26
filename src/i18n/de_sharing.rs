// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (shared ssh connections: settings, pill, menu, notices). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Policy
    ("Shared ssh connections", "Geteilte ssh-Verbindungen"),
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
