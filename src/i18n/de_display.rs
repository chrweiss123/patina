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
];
