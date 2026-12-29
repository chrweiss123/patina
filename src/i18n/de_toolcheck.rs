// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the tool check on the System page, `toolcheck.rs`, `settings_tools.rs`).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The section and its palette entry
    ("Tool check", "Programmprüfung"),
    ("Not checked yet.", "Noch nicht geprüft."),
    (
        "Every program a feature needs is there.",
        "Jedes Programm, das eine Funktion braucht, ist vorhanden.",
    ),
    (
        "1 program a feature needs is missing.",
        "1 Programm, das eine Funktion braucht, fehlt.",
    ),
    (
        "{count} programs a feature needs are missing.",
        "{count} Programme, die eine Funktion braucht, fehlen.",
    ),
    ("Check again", "Erneut prüfen"),
    ("Check now", "Jetzt prüfen"),
    (
        "Patina only looks for the programs in PATH on this computer: it starts nothing and installs nothing. Programs on hosts (tmux, mosh-server) are not checked here.",
        "Patina sucht die Programme nur im PATH dieses Computers: Es startet nichts und installiert nichts. Programme auf Hosts (tmux, mosh-server) werden hier nicht geprüft.",
    ),
    // A row
    ("Found", "Gefunden"),
    ("Missing", "Fehlt"),
    ("Not found", "Nicht gefunden"),
    ("Required", "Nötig"),
    ("Optional", "Optional"),
    ("Information", "Info"),
    ("Found at {path}", "Gefunden unter {path}"),
    ("Install with: {command}", "Installieren mit: {command}"),
    (
        "Install it with your distribution's package manager.",
        "Mit der Paketverwaltung der Distribution installieren.",
    ),
    (
        "tsh comes from Teleport (goteleport.com), not from the distribution.",
        "tsh kommt von Teleport (goteleport.com), nicht aus der Distribution.",
    ),
    // What needs a program
    (
        "ssh hosts, the file browser (SFTP over ssh), tmux on hosts, shared connections, tunnels, host cockpit",
        "ssh-Hosts, der Dateibrowser (SFTP über ssh), tmux auf Hosts, geteilte Verbindungen, Tunnel, Host-Cockpit",
    ),
    ("Teleport hosts", "Teleport-Hosts"),
    ("mosh hosts", "mosh-Hosts"),
    ("telnet hosts", "telnet-Hosts"),
    (
        "Git info in the pane header, team library",
        "Git-Info in der Pane-Kopfzeile, Team-Bibliothek",
    ),
    ("Opening links in the browser", "Links im Browser öffnen"),
    (
        "Following the desktop colour scheme",
        "Dem Farbschema des Desktops folgen",
    ),
    (
        "Desktop colour scheme without a portal, the desktop's animation setting",
        "Farbschema des Desktops ohne Portal, die Animationseinstellung des Desktops",
    ),
    (
        "Opening the scrollback in a pane when no editor is set",
        "Den Verlauf in einem Pane öffnen, wenn kein Editor gesetzt ist",
    ),
    (
        "Signing plugins (patina --plugin-tool)",
        "Plugins signieren (patina --plugin-tool)",
    ),
    (
        "Coding agent in a pane (information only, Patina does not start it)",
        "Coding-Agent in einem Pane (nur zur Info, Patina startet ihn nicht)",
    ),
];
