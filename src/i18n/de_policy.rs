// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the system policy `/etc/patina/policy.toml`). Key = English text exactly
//! as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Enforcement
    (
        "The system policy does not allow plugins.",
        "Die Systemrichtlinie erlaubt keine Plugins.",
    ),
    (
        "The system policy does not allow this plugin (its name or signing key is not listed).",
        "Die Systemrichtlinie erlaubt dieses Plugin nicht (Name oder Signierschlüssel nicht freigegeben).",
    ),
    (
        "The system policy does not allow installing updates.",
        "Die Systemrichtlinie erlaubt keine Installation von Updates.",
    ),
    (
        "Your administrator installs updates of Patina (system policy).",
        "Updates für Patina installiert die Administration (Systemrichtlinie).",
    ),
    (
        "Set by the system policy.",
        "Durch die Systemrichtlinie festgelegt.",
    ),
    // Problems in the file
    (
        "Line {line}: unknown setting “{key}” (ignored).",
        "Zeile {line}: unbekannte Einstellung „{key}“ (ignoriert).",
    ),
    (
        "Line {line}: invalid value for “{key}”; the strictest value applies.",
        "Zeile {line}: ungültiger Wert für „{key}“; der strengste Wert gilt.",
    ),
    (
        "Line {line}: “{key}” is given twice; the strictest value applies.",
        "Zeile {line}: „{key}“ steht doppelt; der strengste Wert gilt.",
    ),
    (
        "Line {line}: “{entry}” is not a valid server (left out).",
        "Zeile {line}: „{entry}“ ist kein gültiger Server (weggelassen).",
    ),
    (
        "Line {line}: plugin entry without a valid name or key (left out).",
        "Zeile {line}: Plugin-Eintrag ohne gültigen Namen oder Schlüssel (weggelassen).",
    ),
    (
        "More than {count} entries in “{key}”; the rest is left out.",
        "Mehr als {count} Einträge in „{key}“; der Rest wird weggelassen.",
    ),
    (
        "The policy was written for a newer Patina (version {version}); settings it does not know are ignored.",
        "Die Richtlinie ist für ein neueres Patina geschrieben (Version {version}); unbekannte Einstellungen werden ignoriert.",
    ),
    (
        "line {line} is not understood",
        "Zeile {line} ist nicht verständlich",
    ),
    // Why a file is ignored
    ("it is not owned by root", "sie gehört nicht root"),
    (
        "users other than root can change it",
        "nicht nur root kann sie ändern",
    ),
    (
        "it or a folder above it is a symbolic link",
        "sie oder ein Ordner darüber ist ein symbolischer Link",
    ),
    (
        "a folder above it is not owned by root or others can change it",
        "ein Ordner darüber gehört nicht root oder andere können ihn ändern",
    ),
    ("it is not a regular file", "sie ist keine normale Datei"),
    // Start notices
    (
        "The system policy has problems; see Settings → Policy.",
        "Die Systemrichtlinie enthält Fehler; siehe Einstellungen → Richtlinie.",
    ),
    (
        "The system policy {path} is ignored: {reason}. Ask your administrator.",
        "Die Systemrichtlinie {path} wird ignoriert: {reason}. Wende dich an die Administration.",
    ),
    (
        "The system policy {path} cannot be used ({reason}). Patina uses its strictest settings until it is fixed.",
        "Die Systemrichtlinie {path} kann nicht verwendet werden ({reason}). Patina nutzt die strengsten Einstellungen, bis sie korrigiert ist.",
    ),
    // Settings → Policy and the controls the policy holds
    ("Policy", "Richtlinie"),
    (
        "No system policy is in effect. Administrators can set one in {path}. Guide: /usr/share/doc/patina/docs/policy.md or https://github.com/chrweiss123/patina/blob/main/docs/policy.md",
        "Es gilt keine Systemrichtlinie. Die Administration kann eine in {path} festlegen. Anleitung: /usr/share/doc/patina/docs/policy.md oder https://github.com/chrweiss123/patina/blob/main/docs/policy.md",
    ),
    (
        "Your administrator set these rules in {path}. They win over your settings and apply from the next start of Patina.",
        "Die Administration hat diese Regeln in {path} festgelegt. Sie haben Vorrang vor deinen Einstellungen und gelten ab dem nächsten Start von Patina.",
    ),
    ("What applies", "Was gilt"),
    ("Problems in the file", "Fehler in der Datei"),
    ("Allowed", "Erlaubt"),
    ("Not allowed", "Nicht erlaubt"),
    ("Only these: {list}", "Nur diese: {list}"),
    ("key …{key}", "Schlüssel …{key}"),
    ("Any server you approve", "Jeder Server, den du freigibst"),
    (
        "Checked and installed by Patina",
        "Von Patina gesucht und installiert",
    ),
    (
        "Shown; your administrator installs them",
        "Angezeigt; die Administration installiert sie",
    ),
    ("Not checked", "Keine Suche"),
    ("Plugin rights never granted", "Nie gewährte Plugin-Rechte"),
    (
        "Servers plugins may reach",
        "Server, die Plugins erreichen dürfen",
    ),
    (
        "Run rule commands without asking",
        "Regel-Befehle ohne Rückfrage ausführen",
    ),
    (
        "Rules suggested by plugins",
        "Von Plugins vorgeschlagene Regeln",
    ),
    ("Updates", "Updates"),
    (
        "The system policy allows only some plugins (Settings → Policy).",
        "Die Systemrichtlinie erlaubt nur bestimmte Plugins (Einstellungen → Richtlinie).",
    ),
    (
        "Not allowed by the system policy",
        "Von der Systemrichtlinie nicht erlaubt",
    ),
    (
        "Set by the system policy: Patina does not check for updates.",
        "Durch die Systemrichtlinie festgelegt: Patina sucht nicht nach Updates.",
    ),
    (
        "Set by the system policy: Patina shows new versions, your administrator installs them.",
        "Durch die Systemrichtlinie festgelegt: Patina zeigt neue Versionen, die Administration installiert sie.",
    ),
    // patina --check-policy
    ("System policy: {path}", "Systemrichtlinie: {path}"),
    ("Status: {status}", "Status: {status}"),
    (
        "none, nothing is restricted",
        "keine, nichts ist eingeschränkt",
    ),
    ("in effect", "in Kraft"),
    ("ignored: {reason}", "ignoriert: {reason}"),
    (
        "strictest settings: {reason}",
        "strengste Einstellungen: {reason}",
    ),
    ("Problems:", "Fehler:"),
    (
        "File: {path} (only its text is checked: not its owner, and nothing is applied)",
        "Datei: {path} (nur der Text wird geprüft, nicht der Besitzer; nichts wird angewendet)",
    ),
    ("the file does not exist", "die Datei existiert nicht"),
];
