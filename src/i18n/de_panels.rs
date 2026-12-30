// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin sidebars: the panel, the palette entries, the shortcut, the
//! right `panel` and the checks of a sidebar's answer).
//! Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Read again", "No row
//! matches the filter.", "The plugin reported an error.".

pub const ENTRIES: &[(&str, &str)] = &[
    // Panel, palette, shortcut, right
    ("Plugin sidebar", "Plugin-Seitenleiste"),
    ("Plugin sidebar: {plugin}", "Plugin-Seitenleiste: {plugin}"),
    (
        "Show or hide a plugin sidebar",
        "Plugin-Seitenleiste zeigen oder ausblenden",
    ),
    (
        "No plugin offers a sidebar.",
        "Kein Plugin bietet eine Seitenleiste an.",
    ),
    ("Nothing to show.", "Nichts anzuzeigen."),
    ("Other", "Sonstige"),
    ("Esc terminal", "Esc Terminal"),
    // Checks of a sidebar's answer
    // API 4
];
