// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the notice when a long command ends out of sight, and its desktop
//! notification switch). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The notice at the bottom of the window
    (
        "Command finished in {pane} (exit {code}) · {duration}",
        "Befehl in {pane} beendet (Exit {code}) · {duration}",
    ),
    (
        "Command failed in {pane} (exit {code}) · {duration}",
        "Befehl in {pane} fehlgeschlagen (Exit {code}) · {duration}",
    ),
    ("Command finished in {pane} · {duration}", "Befehl in {pane} beendet · {duration}"),
    (
        "{count} commands finished · {failed} failed",
        "{count} Befehle beendet · {failed} fehlgeschlagen",
    ),
    ("{count} commands finished", "{count} Befehle beendet"),
    ("tab {number}", "Tab {number}"),
    ("Show pane", "Pane zeigen"),
    ("The pane is in another Patina window.", "Das Pane ist in einem anderen Patina-Fenster."),
    // Settings → Terminal → Notifications
    (
        "Shows a short notice with the exit code and marks the tab when a command ends where you cannot see it (another tab or window, a maximised pane, the hidden dropdown); a click on the notice shows the pane. Commands are recognised by the shell integration, or by a prompt with user@host coming back.",
        "Zeigt einen kurzen Hinweis mit dem Exit-Code und markiert den Tab, wenn ein Befehl endet, den du gerade nicht siehst (anderer Tab oder anderes Fenster, ein maximiertes Pane, das ausgeblendete Dropdown); ein Klick auf den Hinweis zeigt das Pane. Erkannt werden Befehle über die Shell-Integration oder daran, dass ein Prompt mit user@host zurückkommt.",
    ),
    ("Also as a desktop notification", "Zusätzlich als Desktop-Benachrichtigung"),
    (
        "Off by default. Sent with notify-send, also while the window is in the background: program name, exit code and duration, nothing else. Only for local panes with the shell integration.",
        "Standardmäßig aus. Wird mit notify-send gesendet, auch wenn das Fenster im Hintergrund ist: Programmname, Exit-Code und Dauer, sonst nichts. Nur für lokale Panes mit Shell-Integration.",
    ),
];
