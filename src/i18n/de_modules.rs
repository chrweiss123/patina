// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the modules: the settings page "Modules", the notices of `modules.toml`
//! and what is said when a module is switched). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Modules", "Module"),
    ("Built-in modules", "Eingebaute Module"),
    (
        "A module that is off adds nothing: no menu entries, palette entries, shortcuts, settings or bars, and its background work stops. What it stored stays, so switching it on again brings everything back.",
        "Ein ausgeschaltetes Modul fügt nichts hinzu: keine Menüeinträge, Paletteneinträge, Kürzel, Einstellungen oder Leisten, und seine Arbeit im Hintergrund endet. Was es gespeichert hat, bleibt; beim Einschalten ist alles wieder da.",
    ),
    ("Needs: {list}.", "Braucht: {list}."),
    ("Switch on first: {list}.", "Zuerst einschalten: {list}."),
    ("Adds: {list}", "Fügt hinzu: {list}"),
    (
        "Switching off “{name}” also switches off: {list}.",
        "Beim Ausschalten von „{name}“ werden auch ausgeschaltet: {list}.",
    ),
    (
        "modules.toml could not be read; it was kept as modules.toml.broken. Patina starts with the default modules.",
        "modules.toml konnte nicht gelesen werden; sie bleibt als modules.toml.broken erhalten. Patina startet mit den Standard-Modulen.",
    ),
    (
        "{count} entries of modules.toml were not taken over.",
        "{count} Einträge der modules.toml wurden nicht übernommen.",
    ),
    (
        "The module {name} stays off: a module it needs is off.",
        "Das Modul {name} bleibt aus: ein Modul, das es braucht, ist aus.",
    ),
    ("{name} is on.", "{name} ist eingeschaltet."),
    ("{name} is off.", "{name} ist ausgeschaltet."),
    (
        "{name} is off, and so are: {list}.",
        "{name} ist ausgeschaltet, ebenso: {list}.",
    ),
    (
        "The choice could not be saved to modules.toml.",
        "Die Wahl konnte nicht in modules.toml gespeichert werden.",
    ),
    ("There is no such module.", "Dieses Modul gibt es nicht."),
    (
        "The system policy does not allow “{title}”.",
        "Die Systemrichtlinie erlaubt „{title}“ nicht.",
    ),
];
