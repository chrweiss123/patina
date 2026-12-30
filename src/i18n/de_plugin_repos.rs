// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin repositories: the list format, the repository client and the
//! author tool `patina --plugin-tool`). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Addresses and requests
    // The list
    // Plugin files
    // Managing repositories
    // The system policy
    (
        "The system policy does not allow plugin repositories.",
        "Die Systemrichtlinie erlaubt keine Plugin-Repositorys.",
    ),
    (
        "The system policy no longer lists this repository.",
        "Die Systemrichtlinie führt dieses Repository nicht mehr.",
    ),
    (
        "The system policy does not allow repositories of your own.",
        "Die Systemrichtlinie erlaubt keine eigenen Repositorys.",
    ),
    (
        "The system policy does not allow repositories with this key.",
        "Die Systemrichtlinie erlaubt keine Repositorys mit diesem Schlüssel.",
    ),
    (
        "Repositories set by the administrator",
        "Von der Administration vorgegebene Repositorys",
    ),
    (
        "Line {line}: plugin repository without a valid name, address or key, or given twice (left out).",
        "Zeile {line}: Plugin-Repository ohne gültigen Namen, gültige Adresse oder gültigen Schlüssel oder doppelt angegeben (ausgelassen).",
    ),
    // The author tool (patina --plugin-tool)
];
