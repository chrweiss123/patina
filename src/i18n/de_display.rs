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
    // Broadcast comparison: select only outliers
    ("Select only outliers ({n})", "Nur Abweichler auswählen ({n})"),
    (
        "Checked: the pane outside the reference group. Applying makes it the broadcast; nothing is sent.",
        "Ausgewählt: das Pane außerhalb der Referenzgruppe. Beim Übernehmen wird es zum Broadcast; gesendet wird nichts.",
    ),
    (
        "Checked: the {n} panes outside the reference group. Applying makes them the broadcast; nothing is sent.",
        "Ausgewählt: die {n} Panes außerhalb der Referenzgruppe. Beim Übernehmen werden sie zum Broadcast; gesendet wird nichts.",
    ),
    ("No outlier is open any more.", "Kein Abweichler ist mehr offen."),
    // The user@host label in a pane's header row
    ("Click to copy the host name", "Klick kopiert den Hostnamen"),
    ("Copied: {host}", "Kopiert: {host}"),
    ("Software rendering", "Software-Rendering"),
    (
        "Draws without the graphics card: slower, but works without a suitable graphics driver. Takes effect after a restart of Patina.",
        "Zeichnet ohne Grafikkarte: langsamer, funktioniert aber auch ohne passenden Grafiktreiber. Wirkt nach einem Neustart von Patina.",
    ),
    ("In use now: graphics card.", "Derzeit in Gebrauch: Grafikkarte."),
    ("In use now: software.", "Derzeit in Gebrauch: Software."),
    (
        "Software rendering changes after a restart of Patina.",
        "Das Software-Rendering ändert sich nach einem Neustart von Patina.",
    ),
    (
        "No usable graphics driver was found: Patina draws in software, which is slower.",
        "Kein nutzbarer Grafiktreiber gefunden: Patina zeichnet in Software, das ist langsamer.",
    ),
    (
        "Patina did not draw its first picture last time and now draws in software. If this keeps happening, turn on Settings › Appearance › Advanced › Software rendering.",
        "Patina hat beim letzten Start kein erstes Bild gezeichnet und zeichnet jetzt in Software. Passiert das öfter: Einstellungen › Darstellung › Erweitert › Software-Rendering einschalten.",
    ),
];
