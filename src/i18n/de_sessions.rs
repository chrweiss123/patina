// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (persistent sessions: shells kept in the background). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Persistent sessions", "Persistente Sitzungen"),
    (
        "Keep shells running in the background",
        "Shells im Hintergrund weiterlaufen lassen",
    ),
    (
        "When you close Patina, it asks whether your shells and ssh connections keep running. The next start brings them back with their tabs and output. Applies to shells opened from now on.",
        "Beim Schließen fragt Patina, ob deine Shells und ssh-Verbindungen weiterlaufen sollen. Der nächste Start holt sie mit ihren Tabs und ihrer Ausgabe zurück. Gilt für Shells, die du ab jetzt öffnest.",
    ),
    ("Keep your shells running?", "Shells weiterlaufen lassen?"),
    (
        "Your shells can keep running in the background, ssh connections included. The next start of Patina brings them back with their tabs and output.",
        "Deine Shells können im Hintergrund weiterlaufen, ssh-Verbindungen eingeschlossen. Der nächste Start von Patina holt sie mit ihren Tabs und ihrer Ausgabe zurück.",
    ),
    ("End all", "Alle beenden"),
    ("Keep running", "Weiterlaufen lassen"),
    (
        "Another window is open now: this window stays open and its shells keep running.",
        "Inzwischen ist ein weiteres Fenster offen: Dieses Fenster bleibt offen und seine Shells laufen weiter.",
    ),
    (
        "A shell kept in the background is back.",
        "Eine im Hintergrund gehaltene Shell ist zurück.",
    ),
    (
        "Shells kept in the background are back ({count}).",
        "Im Hintergrund gehaltene Shells sind zurück ({count}).",
    ),
    (
        "A shell kept in the background could not be shown. It keeps running until you choose End all.",
        "Eine im Hintergrund gehaltene Shell konnte nicht angezeigt werden. Sie läuft weiter, bis du „Alle beenden“ wählst.",
    ),
    (
        "{count} shells kept in the background could not be shown. They keep running until you choose End all.",
        "{count} im Hintergrund gehaltene Shells konnten nicht angezeigt werden. Sie laufen weiter, bis du „Alle beenden“ wählst.",
    ),
    (
        "The background service for kept shells could not be started; new shells run in this window only.",
        "Der Hintergrunddienst für gehaltene Shells konnte nicht gestartet werden; neue Shells laufen nur in diesem Fenster.",
    ),
    (
        "Shells kept by another Patina version are still running in the background; they end when you log out.",
        "Von einer anderen Patina-Version gehaltene Shells laufen noch im Hintergrund; sie enden, wenn du dich abmeldest.",
    ),
];
