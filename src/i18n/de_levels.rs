// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the AI assistant's classification levels and redaction: settings, the
//! pane's level, the indicator, the gate's refusals, the policy). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The file
    (
        "ai-levels.toml, line {line}: the entry is left out.",
        "ai-levels.toml, Zeile {line}: Der Eintrag wird weggelassen.",
    ),
    (
        "ai-levels.toml, line {line}: not understood, ignored.",
        "ai-levels.toml, Zeile {line}: nicht verstanden, ignoriert.",
    ),
    (
        "ai-levels.toml, line {line}: the level names are not usable; the usual ones count.",
        "ai-levels.toml, Zeile {line}: Die Namen der Stufen sind nicht brauchbar; es gelten die üblichen.",
    ),
    (
        "ai-levels.toml is too large and was not read.",
        "ai-levels.toml ist zu groß und wurde nicht gelesen.",
    ),
    (
        "ai-levels.toml could not be read ({error}).",
        "ai-levels.toml konnte nicht gelesen werden ({error}).",
    ),
    (
        "The classification levels could not be saved: {error}",
        "Die Einstufungen konnten nicht gespeichert werden: {error}",
    ),
    // The gate
    (
        "The system policy does not allow this AI provider.",
        "Die Systemrichtlinie erlaubt diesen KI-Anbieter nicht.",
    ),
    (
        "Not sent: the data is classified “{data}”, this provider may only get data up to “{provider}”.",
        "Nicht gesendet: Die Daten sind als „{data}“ eingestuft, dieser Anbieter darf nur Daten bis „{provider}“ bekommen.",
    ),
    // The chat and the indicator
    ("AI mode • {level}", "KI-Modus • {level}"),
    (
        "1 place was redacted before sending.",
        "1 Stelle wurde vor dem Senden geschwärzt.",
    ),
    (
        "{count} places were redacted before sending.",
        "{count} Stellen wurden vor dem Senden geschwärzt.",
    ),
    ("AI level for this pane", "KI-Stufe dieses Panes"),
    ("AI level for this pane…", "KI-Stufe dieses Panes …"),
    (
        "Only with AI classification levels on",
        "Nur mit eingeschalteten KI-Einstufungen",
    ),
    ("No own level", "Keine eigene Stufe"),
    (
        "This pane counts as “{level}”.",
        "Dieses Pane gilt als „{level}“.",
    ),
    (
        "This pane is unclassified and counts as “{level}”.",
        "Dieses Pane ist nicht eingestuft und gilt als „{level}“.",
    ),
    // Settings
    ("Classification levels", "Einstufungen"),
    ("Use classification levels", "Einstufungen verwenden"),
    (
        "Each provider only gets data up to its own level. Data without a level counts as the highest.",
        "Jeder Anbieter bekommt nur Daten bis zu seiner eigenen Stufe. Daten ohne Stufe gelten als höchste.",
    ),
    ("Level names", "Namen der Stufen"),
    (
        "Lowest first. Levels are given by name: a level renamed here counts as unclassified.",
        "Die niedrigste zuerst. Stufen werden über den Namen vergeben: Eine hier umbenannte Stufe gilt als nicht eingestuft.",
    ),
    (
        "Give {min} to {max} different names, separated by commas, lowest first.",
        "Gib {min} bis {max} verschiedene Namen an, durch Kommas getrennt, die niedrigste zuerst.",
    ),
    (
        "Unclassified data counts as “{highest}” and only goes to a provider of that level. A provider without a level only gets “{lowest}” data.",
        "Nicht eingestufte Daten gelten als „{highest}“ und gehen nur an einen Anbieter dieser Stufe. Ein Anbieter ohne Stufe bekommt nur Daten der Stufe „{lowest}“.",
    ),
    ("No level (only “{lowest}”)", "Keine Stufe (nur „{lowest}“)"),
    ("Provider", "Anbieter"),
    ("Unclassified", "Nicht eingestuft"),
    ("Level", "Stufe"),
    (
        "Host name, e.g. db1.example.com",
        "Hostname, z. B. db1.example.com",
    ),
    ("Add host level", "Stufe für Host hinzufügen"),
    ("Enter a valid host name.", "Gib einen gültigen Hostnamen ein."),
    ("Choose a level for the host.", "Wähle eine Stufe für den Host."),
    ("Broadcast group", "Broadcast-Gruppe"),
    (
        "A pane gets its own level from its context menu, “AI level for this pane…”, until Patina ends. A pane counts as the highest level of its own, its host's, its broadcast groups' and the active workspace's.",
        "Ein Pane bekommt seine eigene Stufe über sein Kontextmenü, „KI-Stufe dieses Panes …“, bis Patina endet. Ein Pane gilt als die höchste Stufe aus seiner eigenen, der seines Hosts, seiner Broadcast-Gruppen und des aktiven Arbeitsbereichs.",
    ),
    ("Redaction", "Schwärzen"),
    ("Redact before sending", "Vor dem Senden schwärzen"),
    (
        "Replaces what is found in every text before it is sent, as the evidence log does (e.g. [IP-1]). The chat says how many places.",
        "Ersetzt Gefundenes in jedem Text, bevor er gesendet wird, wie das Nachweis-Protokoll (z. B. [IP-1]). Der Chat nennt die Zahl der Stellen.",
    ),
    (
        "Own patterns are those of the evidence log.",
        "Eigene Muster sind die des Nachweis-Protokolls.",
    ),
    (
        "not allowed by the system policy",
        "von der Systemrichtlinie nicht erlaubt",
    ),
    // The policy's summary
    ("Always on", "Immer an"),
    ("AI providers", "KI-Anbieter"),
    ("AI classification levels", "KI-Einstufungen"),
    ("AI level names", "Namen der KI-Stufen"),
    ("AI redaction", "KI-Schwärzen"),
    ("AI redaction covers", "KI-Schwärzen umfasst"),
];
