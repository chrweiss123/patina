// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (one Patina for all windows, the dropdown window). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("One Patina for all windows", "Ein Patina für alle Fenster"),
    (
        "Starting Patina again opens a window in the running one (patina --toggle always reaches the Patina with the dropdown window). Applies from the next start.",
        "Ein erneuter Start von Patina öffnet ein Fenster im laufenden (patina --toggle erreicht immer das Patina mit dem Dropdown-Fenster). Gilt ab dem nächsten Start.",
    ),
    ("Dropdown window", "Dropdown-Fenster"),
    ("Follow", "Folgen"),
    ("Primary", "Hauptbildschirm"),
    (
        "On Wayland the desktop decides this.",
        "Unter Wayland entscheidet das der Desktop.",
    ),
    (
        "patina --toggle shows and hides it; in GNOME add a custom keyboard shortcut for that command (Settings → Keyboard). On GNOME (Wayland) it opens as a normal window of this size where the desktop puts it; Super+Up or Alt+Space (Always on Top) help.",
        "patina --toggle blendet es ein und aus; lege in GNOME dafür ein eigenes Tastenkürzel an (Einstellungen → Tastatur). Unter GNOME (Wayland) öffnet es als normales Fenster dieser Größe dort, wo der Desktop es hinlegt; Super+Pfeil hoch oder Alt+Leertaste (Immer im Vordergrund) helfen.",
    ),
    ("Height", "Höhe"),
    ("Width", "Breite"),
    ("Screen", "Bildschirm"),
    (
        "Follow: the screen of the last Patina window.",
        "Folgen: der Bildschirm des letzten Patina-Fensters.",
    ),
    ("Always on top", "Immer im Vordergrund"),
    (
        "Hide when another app is focused",
        "Ausblenden, wenn eine andere App den Fokus bekommt",
    ),
];
