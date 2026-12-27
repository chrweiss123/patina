// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin API 3: the key-value store of a plugin and its host functions).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "The plugin imports “{name}”, which Patina does not offer.",
        "Das Plugin importiert „{name}“, das Patina nicht anbietet.",
    ),
    (
        "the plugin passed memory outside the module",
        "das Plugin hat Speicher außerhalb des Moduls übergeben",
    ),
];
