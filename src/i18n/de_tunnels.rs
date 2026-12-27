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
        "Others who can reach the ssh host can reach this port if its server allows it (GatewayPorts).",
        "Andere, die den SSH-Host erreichen, können diesen Port erreichen, wenn dessen Server es erlaubt (GatewayPorts).",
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
        "A remote tunnel opens a way from {host} into this computer. Anyone who can reach port {port} there reaches {target}:{tport} here. If the server has GatewayPorts yes, the port is open to everyone who can reach the ssh host, whatever listen address you choose. Use it only with hosts you trust.",
        "Ein Remote-Tunnel öffnet einen Weg von {host} in diesen Rechner. Wer dort Port {port} erreicht, erreicht hier {target}:{tport}. Hat der Server GatewayPorts yes, ist der Port für alle offen, die den SSH-Host erreichen, egal welche Adresse du zum Lauschen wählst. Nutze ihn nur mit Hosts, denen du vertraust.",
    ),
    (
        "A line of this tunnel in tunnels.toml could not be read. Fix the file.",
        "Eine Zeile dieses Tunnels in tunnels.toml konnte nicht gelesen werden. Korrigiere die Datei.",
    ),
    (
        "An IPv6 address works only as the last jump host: {host}. Use a name from ~/.ssh/config for the others.",
        "Eine IPv6-Adresse geht nur als letzter Jump-Host: {host}. Nimm für die anderen einen Namen aus ~/.ssh/config.",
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
    // Settings page
    ("Tunnels", "Tunnel"),
    ("New tunnel", "Neuer Tunnel"),
    ("Add tunnel", "Tunnel hinzufügen"),
    (
        "Tunnels start only when you click Start: in the header bar, the command palette or the context menu. ssh reads your ~/.ssh/config as usual.",
        "Tunnel starten nur, wenn du auf „Starten“ klickst: in der Kopfleiste, der Befehlspalette oder dem Kontextmenü. ssh liest wie gewohnt deine ~/.ssh/config.",
    ),
    (
        "No tunnels yet. Add one with “Add tunnel”.",
        "Noch keine Tunnel. Lege einen mit „Tunnel hinzufügen“ an.",
    ),
    ("cannot start", "kann nicht starten"),
    ("Delete this tunnel?", "Diesen Tunnel löschen?"),
    (
        "Shown in the list, the header bar and the command palette.",
        "Erscheint in der Liste, der Kopfleiste und der Befehlspalette.",
    ),
    ("e.g. Postgres prod", "z. B. Postgres prod"),
    ("Kind of tunnel", "Tunnelart"),
    (
        "Local: a port here leads to a target seen from the SSH host. SOCKS: a proxy here. Remote: a port on the SSH host leads to a target seen from here.",
        "Lokal: ein Port hier führt zu einem Ziel, wie es der SSH-Host sieht. SOCKS: ein Proxy hier. Remote: ein Port auf dem SSH-Host führt zu einem Ziel, wie es dieser Rechner sieht.",
    ),
    ("SSH host", "SSH-Host"),
    (
        "An alias of your ~/.ssh/config, a host name or an IP address.",
        "Ein Alias aus deiner ~/.ssh/config, ein Hostname oder eine IP-Adresse.",
    ),
    ("Choose from your hosts", "Aus deinen Hosts wählen"),
    ("SSH port (optional)", "SSH-Port (optional)"),
    ("Jump hosts (optional)", "Jump-Hosts (optional)"),
    (
        "[user@]host[:port], in order, separated by commas.",
        "[benutzer@]host[:port], in dieser Reihenfolge, durch Kommas getrennt.",
    ),
    (
        "On the SSH host. 127.0.0.1 unless others there need it.",
        "Auf dem SSH-Host. 127.0.0.1, außer andere dort brauchen ihn.",
    ),
    (
        "On this computer. 127.0.0.1 unless other computers need it.",
        "Auf diesem Rechner. 127.0.0.1, außer andere Rechner brauchen ihn.",
    ),
    ("Listen address", "Lauschadresse"),
    ("Listen port", "Lauschport"),
    (
        "Seen from this computer, e.g. localhost.",
        "So, wie dieser Rechner es sieht, z. B. localhost.",
    ),
    (
        "Seen from the SSH host, e.g. db.internal or localhost.",
        "So, wie der SSH-Host es sieht, z. B. db.internal oder localhost.",
    ),
    ("Target host", "Zielhost"),
    ("Target port", "Zielport"),
    ("Tunnel “{name}”", "Tunnel „{name}“"),
    // Saving and reading the file
    (
        "The tunnels file is full: 1 tunnel was not saved.",
        "Die Tunneldatei ist voll: 1 Tunnel wurde nicht gespeichert.",
    ),
    (
        "The tunnels file is full: {count} tunnels were not saved.",
        "Die Tunneldatei ist voll: {count} Tunnel wurden nicht gespeichert.",
    ),
    (
        "The tunnels file was changed on disk and has been reloaded. Please repeat your change.",
        "Die Tunneldatei wurde auf der Festplatte geändert und neu geladen. Bitte wiederhole deine Änderung.",
    ),
    (
        "The tunnels file had content Patina could not keep; the previous version was saved as {path}.",
        "Die Tunneldatei hatte Inhalt, den Patina nicht übernehmen konnte; die vorherige Fassung wurde als {path} gesichert.",
    ),
    (
        "Tunnels could not be saved: {error}",
        "Tunnel konnten nicht gespeichert werden: {error}",
    ),
    (
        "Tunnels were not saved: the tunnels file has content Patina could not keep, and {path} already holds an earlier backup. Fix the file or move the backup away.",
        "Tunnel wurden nicht gespeichert: Die Tunneldatei hat Inhalt, den Patina nicht übernehmen kann, und {path} enthält schon eine frühere Sicherung. Korrigiere die Datei oder verschiebe die Sicherung.",
    ),
    // Export and import
    (
        "{count} tunnels use hosts of lists marked “Only on this device” and are left out.",
        "{count} Tunnel nutzen Hosts aus Listen mit „Nur auf diesem Gerät“ und werden weggelassen.",
    ),
    (
        "1 tunnel uses hosts of lists marked “Only on this device” and is left out.",
        "1 Tunnel nutzt Hosts aus Listen mit „Nur auf diesem Gerät“ und wird weggelassen.",
    ),
    (
        "{count} tunnels do not fit and are left out.",
        "{count} Tunnel passen nicht mehr hinein und werden weggelassen.",
    ),
    (
        "1 tunnel does not fit and is left out.",
        "1 Tunnel passt nicht mehr hinein und wird weggelassen.",
    ),
    (
        "Imported tunnels start only when you click Start.",
        "Importierte Tunnel starten erst, wenn du auf „Starten“ klickst.",
    ),
    // Running tunnels
    (
        "{address} is already in use by another program.",
        "{address} wird schon von einem anderen Programm benutzt.",
    ),
    (
        "Port {port} can only be used with administrator rights; choose a port from 1024 up.",
        "Port {port} geht nur mit Administratorrechten; wähle einen Port ab 1024.",
    ),
    (
        "{address} is not an address of this computer.",
        "{address} ist keine Adresse dieses Computers.",
    ),
    (
        "The tunnel “{name}” already listens on this address.",
        "Der Tunnel „{name}“ lauscht schon auf dieser Adresse.",
    ),
    (
        "The login was refused: check the user, the key or the password.",
        "Die Anmeldung wurde abgelehnt: Prüfe Benutzer, Schlüssel oder Passwort.",
    ),
    (
        "The host key could not be verified; see the console and ~/.ssh/known_hosts.",
        "Der Host-Schlüssel konnte nicht bestätigt werden; siehe Konsole und ~/.ssh/known_hosts.",
    ),
    (
        "The host name could not be resolved.",
        "Der Hostname konnte nicht aufgelöst werden.",
    ),
    ("The host cannot be reached.", "Der Host ist nicht erreichbar."),
    (
        "The SSH host refused to listen on the remote port.",
        "Der SSH-Host hat abgelehnt, auf dem entfernten Port zu lauschen.",
    ),
    ("The connection was lost.", "Die Verbindung ist abgebrochen."),
    (
        "ssh could not be started: {error}",
        "ssh konnte nicht gestartet werden: {error}",
    ),
    (
        "ssh ended with exit code {code}.",
        "ssh wurde mit Exit-Code {code} beendet.",
    ),
    ("ssh was ended by a signal.", "ssh wurde durch ein Signal beendet."),
    (
        "Tunnel “{name}” failed: {reason}",
        "Tunnel „{name}“ ist fehlgeschlagen: {reason}",
    ),
    (
        "Tunnel “{name}” is active: {forward}",
        "Tunnel „{name}“ ist aktiv: {forward}",
    ),
    (
        "Tunnel “{name}” lost its connection.",
        "Tunnel „{name}“ hat die Verbindung verloren.",
    ),
    // The tunnel list, the console bar, the header pill, the palette, the quit question
    ("Stopped", "Gestoppt"),
    ("Starting…", "Startet …"),
    ("Active", "Aktiv"),
    ("Stopping…", "Stoppt …"),
    ("SSH tunnels via {host}", "SSH-Tunnel über {host}"),
    ("Start", "Starten"),
    ("Stop", "Stoppen"),
    ("Console", "Konsole"),
    ("Hide", "Ausblenden"),
    ("Show all", "Alle zeigen"),
    ("No longer in the settings", "Nicht mehr in den Einstellungen"),
    ("No tunnels via this host.", "Keine Tunnel über diesen Host."),
    (
        "No tunnels yet. Add them under Settings → Tunnels.",
        "Noch keine Tunnel. Unter Einstellungen → Tunnel anlegen.",
    ),
    (
        "Tunnel “{name}”: log in above if asked.",
        "Tunnel „{name}“: oben anmelden, falls gefragt.",
    ),
    ("Tunnel “{name}” is active.", "Tunnel „{name}“ ist aktiv."),
    (
        "Tunnel “{name}” is stopping…",
        "Tunnel „{name}“ wird gestoppt …",
    ),
    ("Tunnel “{name}”: {reason}", "Tunnel „{name}“: {reason}"),
    ("Tunnels {count}", "Tunnel {count}"),
    (
        "{active} of 1 SSH tunnel active – click for the list",
        "{active} von 1 SSH-Tunnel aktiv – Klick zeigt die Liste",
    ),
    (
        "{active} of {total} SSH tunnels active – click for the list",
        "{active} von {total} SSH-Tunneln aktiv – Klick zeigt die Liste",
    ),
    ("Tunnel", "Tunnel"),
    ("SSH tunnels…", "SSH-Tunnel …"),
    ("Start tunnel “{name}”", "Tunnel „{name}“ starten"),
    ("Stop tunnel “{name}”", "Tunnel „{name}“ stoppen"),
    (
        "Reconnect tunnel “{name}”",
        "Tunnel „{name}“ neu verbinden",
    ),
    (
        "An SSH tunnel is active. Quit Patina and stop it?",
        "Ein SSH-Tunnel ist aktiv. Patina beenden und ihn stoppen?",
    ),
    (
        "{n} SSH tunnels are active. Quit Patina and stop them?",
        "{n} SSH-Tunnel sind aktiv. Patina beenden und sie stoppen?",
    ),
    ("Quit Patina", "Patina beenden"),
    (
        "Patina ends: the SSH tunnels that run stop too ({count}).",
        "Patina endet: Die laufenden SSH-Tunnel werden auch gestoppt ({count}).",
    ),
    (
        "Running: changes apply when you start it again.",
        "Läuft: Änderungen gelten beim nächsten Start.",
    ),
    // Connection loss
    (
        "The network connection was lost.",
        "Die Netzwerkverbindung ist weg.",
    ),
    ("The VPN “{name}” went down.", "Das VPN „{name}“ ist getrennt."),
    (
        "{cause} The connection may be broken.",
        "{cause} Die Verbindung ist womöglich unterbrochen.",
    ),
    (
        "{cause} The tunnel may be broken.",
        "{cause} Der Tunnel ist womöglich unterbrochen.",
    ),
    (
        "{cause} SSH tunnels and connections may be broken.",
        "{cause} SSH-Tunnel und Verbindungen sind womöglich unterbrochen.",
    ),
];
