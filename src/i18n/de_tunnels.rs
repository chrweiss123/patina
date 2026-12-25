// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (SSH tunnels: profiles, the tunnels file, policy, runtime). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Kinds and summaries
    ("Local (-L)", "Lokal (-L)"),
    ("SOCKS (-D)", "SOCKS (-D)"),
    ("Remote (-R)", "Remote (-R)"),
    (
        "{flag} {from} → {to} via {host}",
        "{flag} {from} → {to} über {host}",
    ),
    ("{flag} {from} via {host}", "{flag} {from} über {host}"),
    // Problems of a tunnel
    ("The tunnel needs a name.", "Der Tunnel braucht einen Namen."),
    (
        "The name is longer than {count} characters.",
        "Der Name ist länger als {count} Zeichen.",
    ),
    (
        "The name has control characters or characters that are not shown.",
        "Der Name enthält Steuerzeichen oder unsichtbare Zeichen.",
    ),
    (
        "Another tunnel has the same name.",
        "Ein anderer Tunnel hat denselben Namen.",
    ),
    (
        "Unknown kind of tunnel; use local, socks or remote.",
        "Unbekannte Tunnelart; erlaubt sind local, socks oder remote.",
    ),
    (
        "The tunnel needs an SSH host.",
        "Der Tunnel braucht einen SSH-Host.",
    ),
    (
        "Ports are numbers from 1 to 65535.",
        "Ports sind Zahlen von 1 bis 65535.",
    ),
    (
        "Invalid jump host: {host} (use [user@]host[:port])",
        "Ungültiger Jump-Host: {host} (Form [benutzer@]host[:port])",
    ),
    ("At most {count} jump hosts.", "Höchstens {count} Jump-Hosts."),
    (
        "The listen address must be an IP address such as 127.0.0.1 or ::1: {bind}",
        "Die Lauschadresse muss eine IP-Adresse wie 127.0.0.1 oder ::1 sein: {bind}",
    ),
    (
        "Local and remote tunnels need a target host and port.",
        "Lokale und Remote-Tunnel brauchen Zielhost und Zielport.",
    ),
    (
        "A SOCKS tunnel has no target; leave the target host and port empty.",
        "Ein SOCKS-Tunnel hat kein Ziel; lass Zielhost und Zielport leer.",
    ),
    ("Invalid target host: {host}", "Ungültiger Zielhost: {host}"),
    (
        "The setting “{key}” has a value Patina cannot use or is given twice.",
        "Die Einstellung „{key}“ hat einen Wert, den Patina nicht verwenden kann, oder steht doppelt da.",
    ),
    (
        "Unknown setting “{key}” (perhaps from a newer Patina).",
        "Unbekannte Einstellung „{key}“ (vielleicht von einem neueren Patina).",
    ),
    // Warnings
    (
        "Others on the ssh host can reach this port if its server allows it (GatewayPorts). Keep 127.0.0.1 unless you need that.",
        "Andere auf dem SSH-Host können diesen Port erreichen, wenn dessen Server es erlaubt (GatewayPorts). Behalte 127.0.0.1, wenn du das nicht brauchst.",
    ),
    (
        "Other computers in your network can use this tunnel. Keep 127.0.0.1 unless you need that.",
        "Andere Rechner in deinem Netz können diesen Tunnel nutzen. Behalte 127.0.0.1, wenn du das nicht brauchst.",
    ),
    (
        "Ports below 1024 on the ssh host need a root login there; the ssh host will probably refuse it.",
        "Ports unter 1024 auf dem SSH-Host brauchen dort eine Root-Anmeldung; der SSH-Host lehnt sie vermutlich ab.",
    ),
    (
        "Ports below 1024 need administrator rights; ssh will probably not be able to listen.",
        "Ports unter 1024 brauchen Administratorrechte; ssh kann dort vermutlich nicht lauschen.",
    ),
    (
        "A remote tunnel opens a way from {host} into this computer. Anyone who can reach port {port} there reaches {target}:{tport} here. Use it only with hosts you trust.",
        "Ein Remote-Tunnel öffnet einen Weg von {host} in diesen Rechner. Wer dort Port {port} erreicht, erreicht hier {target}:{tport}. Nutze ihn nur mit Hosts, denen du vertraust.",
    ),
    // The tunnels file
    (
        "The tunnels file has lines that were not understood; they are ignored ({count}).",
        "Die Tunneldatei hat Zeilen, die nicht verstanden wurden; sie werden ignoriert ({count}).",
    ),
    (
        "The tunnels file has unknown sections or settings; they are ignored ({count}).",
        "Die Tunneldatei hat unbekannte Abschnitte oder Einstellungen; sie werden ignoriert ({count}).",
    ),
    (
        "Tunnels ignored because of problems in the tunnels file: {count} ({reasons}).",
        "Wegen Problemen in der Tunneldatei ignorierte Tunnel: {count} ({reasons}).",
    ),
    (
        "There are more than {count} tunnels; the rest is ignored.",
        "Es gibt mehr als {count} Tunnel; der Rest wird ignoriert.",
    ),
    (
        "Tunnels that cannot start because of problems: {count}. See Settings → Tunnels.",
        "Tunnel, die wegen Problemen nicht starten können: {count}. Siehe Einstellungen → Tunnel.",
    ),
    (
        "The tunnels file could not be read: {error}",
        "Die Tunneldatei konnte nicht gelesen werden: {error}",
    ),
    (
        "The tunnels file is too large and was ignored.",
        "Die Tunneldatei ist zu groß und wurde ignoriert.",
    ),
    (
        "The tunnels file is not valid UTF-8 text and was ignored.",
        "Die Tunneldatei ist kein gültiger UTF-8-Text und wurde ignoriert.",
    ),
    (
        "The tunnels file could not be understood; the tunnels stay as they are.",
        "Die Tunneldatei konnte nicht verstanden werden; die Tunnel bleiben, wie sie sind.",
    ),
    // System policy
    (
        "The system policy does not allow SSH tunnels.",
        "Die Systemrichtlinie erlaubt keine SSH-Tunnel.",
    ),
    (
        "The system policy does not allow {kind} tunnels.",
        "Die Systemrichtlinie erlaubt keine Tunnel vom Typ {kind}.",
    ),
    (
        "The system policy allows tunnels only on 127.0.0.1 or ::1.",
        "Die Systemrichtlinie erlaubt Tunnel nur auf 127.0.0.1 oder ::1.",
    ),
    ("Only these kinds: {list}", "Nur diese Arten: {list}"),
    ("Only 127.0.0.1 and ::1", "Nur 127.0.0.1 und ::1"),
    ("Any address", "Jede Adresse"),
    ("SSH tunnels", "SSH-Tunnel"),
    ("Tunnel listen addresses", "Lauschadressen von Tunneln"),
];
