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
];
