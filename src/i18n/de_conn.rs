// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (connection types: mosh, telnet, serial consoles). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "{program} is not installed on this computer. Install it with your package manager (for example “sudo pacman -S {program}” or “sudo apt install {program}”); Patina never installs anything.",
        "{program} ist auf diesem Computer nicht installiert. Installiere es mit deiner Paketverwaltung (zum Beispiel „sudo pacman -S {program}“ oder „sudo apt install {program}“); Patina installiert nie etwas.",
    ),
];
