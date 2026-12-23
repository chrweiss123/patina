// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (updates: the package repositories, "Check for updates now"). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Installed from the Patina package repository
    (
        "Installed from the Patina repository: update with apt, e.g. sudo apt update && sudo apt upgrade",
        "Aus der Patina-Paketquelle installiert: aktualisiere mit apt, z. B. sudo apt update && sudo apt upgrade",
    ),
    (
        "Installed from the Patina repository: update with dnf, e.g. sudo dnf upgrade patina",
        "Aus der Patina-Paketquelle installiert: aktualisiere mit dnf, z. B. sudo dnf upgrade patina",
    ),
    (
        "Installed from the Patina repository: update with pacman, e.g. sudo pacman -Syu",
        "Aus der Patina-Paketquelle installiert: aktualisiere mit pacman, z. B. sudo pacman -Syu",
    ),
    // Settings, General: "Check for updates now" ("Checking…" is in de_plugins)
    ("Check for updates now", "Jetzt nach Updates suchen"),
    ("Installed version: {version}", "Installierte Version: {version}"),
    ("Patina is up to date.", "Patina ist auf dem neuesten Stand."),
    (
        "Patina {version} is available: “Update now” is at the top of the window.",
        "Patina {version} ist verfügbar: „Jetzt aktualisieren“ findest du oben im Fenster.",
    ),
    ("Check failed: {error}", "Suche fehlgeschlagen: {error}"),
    (
        "Debug builds do not check for updates.",
        "Debug-Builds suchen nicht nach Updates.",
    ),
];
