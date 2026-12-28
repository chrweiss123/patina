// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (VPN per pane: WireGuard profiles, the namespace helper, the settings
//! page, the pane header, export and policy). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Names
    ("VPN", "VPN"),
    ("VPN profiles (without keys)", "VPN-Profile (ohne Schlüssel)"),
    // Policy
    ("VPN for panes", "VPN pro Pane"),
    ("VPN profiles", "VPN-Profile"),
    ("Any profile", "Jedes Profil"),
    ("VPN endpoints", "VPN-Gegenstellen"),
    ("Any endpoint", "Jede Gegenstelle"),
    (
        "The system policy does not allow a VPN for panes.",
        "Die Systemrichtlinie erlaubt kein VPN pro Pane.",
    ),
    (
        "The system policy does not allow this VPN profile.",
        "Die Systemrichtlinie erlaubt dieses VPN-Profil nicht.",
    ),
    (
        "The system policy does not allow a VPN peer of this profile.",
        "Die Systemrichtlinie erlaubt eine Gegenstelle dieses Profils nicht.",
    ),
    // Reading a WireGuard .conf file
    ("The file is larger than 64 KB.", "Die Datei ist größer als 64 KB."),
    ("The line is too long.", "Die Zeile ist zu lang."),
    ("The line is not understood.", "Die Zeile ist unverständlich."),
    (
        "The setting is outside of [Interface] and [Peer].",
        "Die Einstellung steht außerhalb von [Interface] und [Peer].",
    ),
    ("Unknown section.", "Unbekannter Abschnitt."),
    ("Unknown setting.", "Unbekannte Einstellung."),
    ("The setting appears twice.", "Die Einstellung kommt doppelt vor."),
    (
        "The key is not a valid WireGuard key.",
        "Der Schlüssel ist kein gültiger WireGuard-Schlüssel.",
    ),
    (
        "The address or network is not valid.",
        "Die Adresse oder das Netz ist ungültig.",
    ),
    ("The number is not valid.", "Die Zahl ist ungültig."),
    (
        "The endpoint is not host:port.",
        "Die Gegenstelle hat nicht die Form host:port.",
    ),
    (
        "The DNS entry is neither an address nor a domain.",
        "Der DNS-Eintrag ist weder eine Adresse noch eine Domain.",
    ),
    ("Too many entries.", "Zu viele Einträge."),
    ("There is a second [Interface].", "Es gibt ein zweites [Interface]."),
    ("The file has no [Interface].", "Die Datei hat kein [Interface]."),
    ("[Interface] has no PrivateKey.", "[Interface] hat keinen PrivateKey."),
    ("The file has no [Peer].", "Die Datei hat keinen [Peer]."),
    ("A [Peer] has no PublicKey.", "Ein [Peer] hat keinen PublicKey."),
    (
        "A [Peer] has no Endpoint (Patina only connects to peers it can reach).",
        "Ein [Peer] hat keinen Endpoint (Patina verbindet sich nur mit erreichbaren Gegenstellen).",
    ),
    ("A [Peer] has no AllowedIPs.", "Ein [Peer] hat keine AllowedIPs."),
    (
        "Two [Peer] sections have the same PublicKey.",
        "Zwei [Peer]-Abschnitte haben denselben PublicKey.",
    ),
    (
        "The keys saved for this VPN profile are not valid.",
        "Die gespeicherten Schlüssel dieses VPN-Profils sind ungültig.",
    ),
    // The namespace helper
    (
        "This system does not allow user namespaces for normal users (kernel.unprivileged_userns_clone or user.max_user_namespaces).",
        "Dieses System erlaubt normalen Benutzern keine User-Namespaces (kernel.unprivileged_userns_clone oder user.max_user_namespaces).",
    ),
    (
        "AppArmor does not allow Patina to use user namespaces (kernel.apparmor_restrict_unprivileged_userns); the Patina package installs a profile for /usr/bin/patina that allows it.",
        "AppArmor erlaubt Patina keine User-Namespaces (kernel.apparmor_restrict_unprivileged_userns); das Patina-Paket installiert dafür ein Profil für /usr/bin/patina.",
    ),
    (
        "The user could not be mapped into the VPN namespace.",
        "Der Benutzer konnte nicht in den VPN-Namespace übernommen werden.",
    ),
    (
        "The kernel offers no TUN devices (/dev/net/tun is missing).",
        "Der Kernel bietet keine TUN-Geräte an (/dev/net/tun fehlt).",
    ),
    (
        "The tunnel device could not be created.",
        "Das Tunnelgerät konnte nicht angelegt werden.",
    ),
    (
        "An address of the profile could not be set on the tunnel device.",
        "Eine Adresse des Profils konnte nicht am Tunnelgerät gesetzt werden.",
    ),
    (
        "A route of the profile could not be set.",
        "Eine Route des Profils konnte nicht gesetzt werden.",
    ),
    (
        "The sockets of local name resolvers could not be hidden in the VPN namespace.",
        "Die Sockets der lokalen Namensauflösung konnten im VPN-Namespace nicht verborgen werden.",
    ),
    (
        "The sockets of tmux, screen, the session bus or Patina could not be hidden in the VPN namespace.",
        "Die Sockets von tmux, screen, dem Sitzungsbus oder Patina konnten im VPN-Namespace nicht verborgen werden.",
    ),
    (
        "VPN “{name}”: your ssh configuration shares connections (ControlMaster, ControlPath or ControlPersist). An ssh in this pane can use a connection that is open outside it and so go past the VPN; start it there with “ssh -o ControlPath=none”.",
        "VPN „{name}“: Deine ssh-Konfiguration teilt Verbindungen (ControlMaster, ControlPath oder ControlPersist). Ein ssh in diesem Pane kann eine außerhalb offene Verbindung nutzen und so am VPN vorbeigehen; starte es dort mit „ssh -o ControlPath=none“.",
    ),
    (
        "The VPN helper got arguments it does not understand.",
        "Der VPN-Helfer hat unverständliche Argumente bekommen.",
    ),
    (
        "The VPN helper did not report back.",
        "Der VPN-Helfer hat sich nicht zurückgemeldet.",
    ),
    (
        "The profile's DNS servers could not be set; host names are not resolved in this pane.",
        "Die DNS-Server des Profils konnten nicht gesetzt werden; Hostnamen werden in diesem Pane nicht aufgelöst.",
    ),
    (
        "The VPN for this pane could not be started; no shell was started.",
        "Das VPN für dieses Pane konnte nicht gestartet werden; es wurde keine Shell gestartet.",
    ),
    ("Press Enter to close.", "Zum Schließen Enter drücken."),
    // The pane and its header
    ("VPN: {name}", "VPN: {name}"),
    ("starting…", "startet …"),
    ("connecting…", "verbindet …"),
    ("no answer", "keine Antwort"),
    ("error", "Fehler"),
    (
        "Sent {sent}, received {received}.",
        "Gesendet {sent}, empfangen {received}.",
    ),
    (
        "Waiting for the handshake with the peer.",
        "Warte auf den Handshake mit der Gegenstelle.",
    ),
    (
        "Connected: the handshake with the peer succeeded.",
        "Verbunden: Der Handshake mit der Gegenstelle ist gelungen.",
    ),
    (
        "Handshake failed: the peer does not answer (wrong endpoint, blocked UDP or keys the peer does not know). Nothing leaves this pane meanwhile.",
        "Handshake fehlgeschlagen: Die Gegenstelle antwortet nicht (falscher Endpoint, gesperrtes UDP oder Schlüssel, die sie nicht kennt). Solange verlässt nichts dieses Pane.",
    ),
    (
        "The tunnel stopped; this pane has no network.",
        "Der Tunnel ist beendet; dieses Pane hat kein Netz.",
    ),
    ("WireGuard profile “{name}”", "WireGuard-Profil „{name}“"),
    ("VPN “{name}”: {reason}", "VPN „{name}“: {reason}"),
    (
        "Only a local shell can get a VPN, not a host pane or a console.",
        "Nur eine lokale Shell kann ein VPN bekommen, kein Host-Pane und keine Konsole.",
    ),
    (
        "A program is running in the pane: finish it first, the pane's shell is started anew.",
        "Im Pane läuft ein Programm: Beende es zuerst, die Shell des Panes wird neu gestartet.",
    ),
    ("The VPN could not be started.", "Das VPN konnte nicht gestartet werden."),
    (
        "The VPN shell could not be started.",
        "Die VPN-Shell konnte nicht gestartet werden.",
    ),
    (
        "No keys are saved for this profile; import its .conf file again.",
        "Für dieses Profil sind keine Schlüssel gespeichert; importiere seine .conf-Datei erneut.",
    ),
    (
        "The profile has a damaged key; import its .conf file again.",
        "Das Profil hat einen beschädigten Schlüssel; importiere seine .conf-Datei erneut.",
    ),
    (
        "The host name of a peer's endpoint could not be resolved.",
        "Der Hostname des Endpoints einer Gegenstelle konnte nicht aufgelöst werden.",
    ),
    // Menu and palette
    ("VPN for this pane…", "VPN für dieses Pane …"),
    ("Turn off VPN for this pane", "VPN für dieses Pane ausschalten"),
    ("VPN for this pane: “{name}”", "VPN für dieses Pane: „{name}“"),
    (
        "VPN for this pane or turn it off",
        "VPN für dieses Pane oder es ausschalten",
    ),
    (
        "Only with VPN profiles, in a local shell",
        "Nur mit VPN-Profilen, in einer lokalen Shell",
    ),
    // The settings page and the file
    (
        "vpn.toml could not be read: {error}",
        "vpn.toml konnte nicht gelesen werden: {error}",
    ),
    (
        "vpn.toml: 1 profile or line could not be read and is ignored.",
        "vpn.toml: 1 Profil oder Zeile konnte nicht gelesen werden und wird ignoriert.",
    ),
    (
        "vpn.toml: {count} profiles or lines could not be read and are ignored.",
        "vpn.toml: {count} Profile oder Zeilen konnten nicht gelesen werden und werden ignoriert.",
    ),
    (
        "Imported the profile “{name}”; its keys are in the keyring.",
        "Profil „{name}“ importiert; seine Schlüssel liegen im Schlüsselbund.",
    ),
    (
        "1 wg-quick setting was skipped (Patina never runs commands from a profile).",
        "1 wg-quick-Einstellung wurde übersprungen (Patina führt nie Befehle aus einem Profil aus).",
    ),
    (
        "{count} wg-quick settings were skipped (Patina never runs commands from a profile).",
        "{count} wg-quick-Einstellungen wurden übersprungen (Patina führt nie Befehle aus einem Profil aus).",
    ),
    (
        "The keys could not be removed from the keyring: {error}",
        "Die Schlüssel konnten nicht aus dem Schlüsselbund entfernt werden: {error}",
    ),
    (
        "There are too many VPN profiles; remove one first.",
        "Es gibt zu viele VPN-Profile; entferne zuerst eines.",
    ),
    (
        "The VPN profiles could not be saved: {error}",
        "Die VPN-Profile konnten nicht gespeichert werden: {error}",
    ),
    ("Removed the profile “{name}”.", "Profil „{name}“ entfernt."),
    ("The file does not exist.", "Die Datei gibt es nicht."),
    ("all traffic", "aller Verkehr"),
    ("own DNS", "eigenes DNS"),
    ("1 peer", "1 Gegenstelle"),
    ("{count} peers", "{count} Gegenstellen"),
    ("1 network", "1 Netz"),
    ("{count} networks", "{count} Netze"),
    (
        "A VPN profile gives one pane its own WireGuard tunnel: the shell of that pane reaches the network only through it. Right-click a pane and choose “VPN for this pane…”.",
        "Ein VPN-Profil gibt einem Pane einen eigenen WireGuard-Tunnel: Die Shell dieses Panes erreicht das Netz nur durch ihn. Klicke mit rechts in ein Pane und wähle „VPN für dieses Pane …“.",
    ),
    ("Import a WireGuard file", "WireGuard-Datei importieren"),
    (
        "The path of a .conf file. Its keys go into the keyring, the rest into vpn.toml; commands in it (PostUp …) are never run.",
        "Der Pfad einer .conf-Datei. Ihre Schlüssel kommen in den Schlüsselbund, der Rest in vpn.toml; Befehle darin (PostUp …) werden nie ausgeführt.",
    ),
    ("No VPN profiles yet.", "Noch keine VPN-Profile."),
    (
        "Remove the profile “{name}” and its keys?",
        "Profil „{name}“ und seine Schlüssel entfernen?",
    ),
    (
        "Keys are not part of an export: after an import on another computer, import the .conf file there again.",
        "Schlüssel gehören nicht zu einem Export: Importiere die .conf-Datei nach einem Import auf einem anderen Rechner dort erneut.",
    ),
    // Export and import
    (
        "There is no file for VPN profiles here.",
        "Hier gibt es keine Datei für VPN-Profile.",
    ),
    (
        "1 VPN profile or line could not be read.",
        "1 VPN-Profil oder Zeile konnte nicht gelesen werden.",
    ),
    (
        "{count} VPN profiles or lines could not be read.",
        "{count} VPN-Profile oder Zeilen konnten nicht gelesen werden.",
    ),
    (
        "1 VPN profile does not fit and is left out.",
        "1 VPN-Profil passt nicht mehr hinein und wird ausgelassen.",
    ),
    (
        "{count} VPN profiles do not fit and are left out.",
        "{count} VPN-Profile passen nicht mehr hinein und werden ausgelassen.",
    ),
    (
        "1 VPN profile is not allowed by the system policy and is left out.",
        "1 VPN-Profil ist von der Systemrichtlinie nicht erlaubt und wird ausgelassen.",
    ),
    (
        "{count} VPN profiles are not allowed by the system policy and are left out.",
        "{count} VPN-Profile sind von der Systemrichtlinie nicht erlaubt und werden ausgelassen.",
    ),
    (
        "VPN keys are not exported: import the profile's .conf file on this computer to use it.",
        "VPN-Schlüssel werden nicht exportiert: Importiere die .conf-Datei des Profils auf diesem Rechner, um es zu nutzen.",
    ),
];
