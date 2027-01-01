// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (updates: "Check for updates now"). Key = English text exactly as passed
//! to `tr()`. The Updates card and the notice bar are in `de_help`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Settings, General: "Check for updates now" ("Checking…" is in de_plugins)
    ("Check for updates now", "Jetzt nach Updates suchen"),
    (
        "Installed version: {version}",
        "Installierte Version: {version}",
    ),
    (
        "Patina is up to date.",
        "Patina ist auf dem neuesten Stand.",
    ),
    (
        "Debug builds do not check for updates.",
        "Debug-Builds suchen nicht nach Updates.",
    ),
];
