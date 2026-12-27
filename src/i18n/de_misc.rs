// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (images hidden in presentation mode, keys of VPN profiles an import
//! removed). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Image hidden (presentation mode)",
        "Bild ausgeblendet (Präsentationsmodus)",
    ),
    (
        "The keys of 1 VPN profile that is no longer there are removed from the keyring.",
        "Die Schlüssel von 1 VPN-Profil, das es nicht mehr gibt, werden aus dem Schlüsselbund entfernt.",
    ),
    (
        "The keys of {count} VPN profiles that are no longer there are removed from the keyring.",
        "Die Schlüssel von {count} VPN-Profilen, die es nicht mehr gibt, werden aus dem Schlüsselbund entfernt.",
    ),
];
