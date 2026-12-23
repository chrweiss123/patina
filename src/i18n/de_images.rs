// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (images in the terminal, transparency). Key = English text exactly as
//! passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Images", "Bilder"),
    (
        "Show images in the terminal (kitty graphics, Sixel)",
        "Bilder im Terminal anzeigen (Kitty-Grafik, Sixel)",
    ),
    (
        "Only direct transfer; files and shared memory are refused. Limits: 4096×4096-pixel images (16 MP), 128 MiB per pane.",
        "Nur direkte Übertragung; Dateien und Shared Memory werden abgelehnt. Grenzen: Bilder bis 4096×4096 Pixel (16 MP), 128 MiB je Pane.",
    ),
    ("Also in ssh panes", "Auch in ssh-Panes"),
    (
        "Panes of a host and panes with ssh or tsh in the foreground. Output from other machines is trusted less, so this is off unless you turn it on.",
        "Panes eines Hosts und Panes, in denen ssh oder tsh im Vordergrund läuft. Ausgaben anderer Rechner sind weniger vertrauenswürdig, daher ist das aus, bis du es einschaltest.",
    ),
    ("Transparency", "Transparenz"),
    ("Background opacity", "Deckkraft des Hintergrunds"),
    (
        "Below 100 % the desktop shows through the terminal area; tabs, bars and menus stay opaque. Light schemes stay more readable with a higher opacity.",
        "Unter 100 % scheint der Desktop durch den Terminalbereich; Tabs, Leisten und Menüs bleiben deckend. Helle Schemata bleiben mit höherer Deckkraft besser lesbar.",
    ),
    ("Blur behind the terminal", "Unschärfe hinter dem Terminal"),
    ("Available on this desktop.", "Auf diesem Desktop verfügbar."),
    (
        "Not offered by this desktop (for example GNOME or X11); only KDE Plasma on Wayland offers it.",
        "Von diesem Desktop nicht angeboten (zum Beispiel GNOME oder X11); nur KDE Plasma unter Wayland bietet sie an.",
    ),
    (
        "See-through windows and blur take effect after a restart of Patina.",
        "Durchscheinende Fenster und Unschärfe wirken nach einem Neustart von Patina.",
    ),
];
