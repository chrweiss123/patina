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
];
