// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (tmux integration: palette entries, notices, the policy row). Key =
//! English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Palette
    ("Connect with tmux", "Mit tmux verbinden"),
    ("Reconnect tmux", "tmux neu verbinden"),
    ("New tmux window", "Neues tmux-Fenster"),
    ("Detach from tmux", "Von tmux trennen"),
    // Tabs
    ("{name} (tmux)", "{name} (tmux)"),
    // Toasts and notices
    (
        "Connecting to tmux on {host}…",
        "Verbinde mit tmux auf {host} …",
    ),
    ("Connected to tmux on {host}.", "Mit tmux auf {host} verbunden."),
    (
        "Already connected to tmux on {host}.",
        "Bereits mit tmux auf {host} verbunden.",
    ),
    (
        "tmux is not installed on {host}. Patina never installs anything on a host.",
        "tmux ist auf {host} nicht installiert. Patina installiert nie etwas auf einem Host.",
    ),
    (
        "tmux {version} on {host} is too old: the tmux integration needs tmux 3.2 or newer.",
        "tmux {version} auf {host} ist zu alt: Die tmux-Integration braucht tmux 3.2 oder neuer.",
    ),
    (
        "tmux on {host} did not answer. The tmux integration needs tmux 3.2 or newer.",
        "tmux auf {host} hat nicht geantwortet. Die tmux-Integration braucht tmux 3.2 oder neuer.",
    ),
    (
        "Could not connect with tmux to {host}: {error}",
        "Verbindung mit tmux auf {host} fehlgeschlagen: {error}",
    ),
    (
        "Could not connect with tmux to {host}.",
        "Verbindung mit tmux auf {host} fehlgeschlagen.",
    ),
    (
        "Connecting with tmux needs a key, an agent or a shared connection: Patina cannot ask for a password here.",
        "Die Verbindung mit tmux braucht einen Schlüssel, einen Agenten oder eine geteilte Verbindung: Patina kann hier nicht nach einem Passwort fragen.",
    ),
    (
        "Detached from tmux on {host}. The tmux session keeps running there.",
        "Von tmux auf {host} getrennt. Die tmux-Sitzung läuft dort weiter.",
    ),
    (
        "tmux on {host} closed the connection.",
        "tmux auf {host} hat die Verbindung beendet.",
    ),
    (
        "The connection to tmux on {host} was lost.",
        "Die Verbindung zu tmux auf {host} ist abgebrochen.",
    ),
    (
        "tmux on {host} sent data Patina cannot read; the connection was closed.",
        "tmux auf {host} hat Daten gesendet, die Patina nicht lesen kann; die Verbindung wurde getrennt.",
    ),
    (
        "The tmux integration works with ssh hosts only.",
        "Die tmux-Integration funktioniert nur mit ssh-Hosts.",
    ),
    (
        "Connect with tmux works from a pane opened for an ssh host.",
        "„Mit tmux verbinden“ geht aus einem Pane, das für einen ssh-Host geöffnet wurde.",
    ),
    (
        "The system policy does not allow the tmux integration.",
        "Die Systemrichtlinie erlaubt die tmux-Integration nicht.",
    ),
    ("Not available in tmux tabs.", "In tmux-Tabs nicht verfügbar."),
    (
        "Patina's pane limit is reached: not every tmux pane can be shown.",
        "Patinas Pane-Grenze ist erreicht: Nicht jedes tmux-Pane kann angezeigt werden.",
    ),
    (
        "tmux has more than {count} windows; the others are not shown.",
        "tmux hat mehr als {count} Fenster; die übrigen werden nicht angezeigt.",
    ),
    // Policy summary
    ("tmux integration", "tmux-Integration"),
];
