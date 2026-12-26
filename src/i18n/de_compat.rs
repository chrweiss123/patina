// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (compatibility: ligatures, the kitty keyboard protocol). Key = English
//! text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Ligatures", "Ligaturen"),
    (
        "Draws combinations such as -> and != as one symbol when the font has them (JetBrains Mono does). The cursor and selections still work per character.",
        "Stellt Folgen wie -> und != als ein Zeichen dar, wenn die Schrift sie enthält (JetBrains Mono tut das). Cursor und Auswahl arbeiten weiterhin zeichenweise.",
    ),
    ("Keyboard", "Tastatur"),
    ("Kitty keyboard protocol", "Kitty-Tastaturprotokoll"),
    (
        "Programs that ask for it (such as Neovim, Helix or fish 4) get every key with its modifiers unambiguously. Off: all programs get the classic xterm keys. Patina's shortcuts are not affected.",
        "Programme, die es anfordern (etwa Neovim, Helix oder fish 4), erhalten jede Taste mit ihren Modifikatoren eindeutig. Aus: Alle Programme erhalten die klassischen xterm-Tasten. Die Tastenkürzel von Patina sind davon nicht betroffen.",
    ),
];
