// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the meter's VPN item: tunnels by type, display names). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Settings, Performance meter, Sources
    ("Detect tunnels by type", "Tunnel am Typ erkennen"),
    (
        "Also counts tun/tap and WireGuard interfaces as VPN, whatever their name. tap devices on a bridge (virtual machines) are left out.",
        "Zählt auch tun/tap- und WireGuard-Schnittstellen als VPN, egal wie sie heißen. tap-Geräte an einer Bridge (virtuelle Maschinen) bleiben außen vor.",
    ),
    // Settings, Performance meter, VPN names
    ("VPN names", "VPN-Namen"),
    (
        "Shown in the meter instead of the interface name. The names belong to this computer and are not exported.",
        "Werden in der Anzeige statt des Schnittstellennamens gezeigt. Die Namen gehören zu diesem Computer und werden nicht exportiert.",
    ),
    ("Look again", "Erneut suchen"),
    ("No tunnel found on this computer.", "Kein Tunnel auf diesem Computer gefunden."),
    ("{kind} · connected", "{kind} · verbunden"),
    ("{kind} · not connected", "{kind} · nicht verbunden"),
    ("matches a pattern", "passt zu einem Muster"),
    ("Pattern for several interfaces", "Muster für mehrere Schnittstellen"),
    ("not present", "nicht vorhanden"),
    ("Display name", "Anzeigename"),
    (
        "At most {count} characters, no control characters.",
        "Höchstens {count} Zeichen, keine Steuerzeichen.",
    ),
    // config.toml: meter.vpn_names
    (
        "Setting '{name}': entries that cannot be used were left out ({count}).",
        "Einstellung '{name}': nicht verwendbare Einträge wurden weggelassen ({count}).",
    ),
];
