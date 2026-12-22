// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (colour schemes and their files). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Palette
    ("Color scheme: {name}", "Farbschema: {name}"),
    ("in use", "aktiv"),
    // Notices about the scheme files
    ("Color scheme file {file}: {reasons}.", "Farbschema-Datei {file}: {reasons}."),
    ("The folder with color scheme files could not be read.", "Der Ordner mit den Farbschema-Dateien konnte nicht gelesen werden."),
    (
        "There are more than {limit} color scheme files; {count} of them are ignored.",
        "Es gibt mehr als {limit} Farbschema-Dateien; {count} davon werden ignoriert.",
    ),
    ("The color scheme '{name}' was not found and is not used.", "Das Farbschema „{name}“ wurde nicht gefunden und wird nicht verwendet."),
    (
        "The color scheme '{name}' was not found; Patina Dark is shown until it is back.",
        "Das Farbschema „{name}“ wurde nicht gefunden; bis es wieder da ist, wird Patina Dunkel angezeigt.",
    ),
    (
        "The color scheme '{name}' is gone; Patina Dark or the global scheme is used.",
        "Das Farbschema „{name}“ gibt es nicht mehr; stattdessen gilt Patina Dunkel oder das globale Schema.",
    ),
    // Reasons
    ("could not be read", "konnte nicht gelesen werden"),
    ("is larger than 32 KB", "ist größer als 32 KB"),
    ("is not valid UTF-8 text", "ist kein gültiger UTF-8-Text"),
    ("is a link or not a regular file", "ist ein Link oder keine normale Datei"),
    (
        "has a file name with unsupported characters (use letters, digits, - and _)",
        "hat einen Dateinamen mit nicht unterstützten Zeichen (nur Buchstaben, Ziffern, - und _)",
    ),
    ("has lines that were not understood", "enthält Zeilen, die nicht verstanden wurden"),
    ("has no name", "hat keinen Namen"),
    ("has an unusable name (1 to 40 characters, no control characters)", "hat einen unbrauchbaren Namen (1 bis 40 Zeichen, keine Steuerzeichen)"),
    ("uses a name that another color scheme already has", "verwendet einen Namen, den schon ein anderes Farbschema hat"),
    ("has an unknown section", "enthält einen unbekannten Abschnitt"),
    ("has an unknown setting '{key}'", "enthält die unbekannte Einstellung „{key}“"),
    ("has '{key}' more than once", "enthält „{key}“ mehrfach"),
    ("'{key}' has the wrong type", "„{key}“ hat den falschen Typ"),
    ("'{key}' is not a valid color (use #RRGGBB or #RRGGBBAA)", "„{key}“ ist keine gültige Farbe (nimm #RRGGBB oder #RRGGBBAA)"),
    ("'ansi' needs exactly 16 colors", "„ansi“ braucht genau 16 Farben"),
    ("'extends' names no built-in color scheme", "„extends“ nennt kein eingebautes Farbschema"),
    ("has low contrast (under 4.5:1): {what}", "hat zu wenig Kontrast (unter 4,5:1): {what}"),
    ("changed too often in this session; restart Patina to load it", "wurde in dieser Sitzung zu oft geändert; starte Patina neu, um es zu laden"),
    // Parts of the contrast warning
    ("text on window", "Text auf dem Fenster"),
    ("text on pane", "Text auf dem Terminalbereich"),
    ("text on card", "Text auf Karten"),
    ("secondary text", "Zweittext"),
    ("accent text", "Akzenttext"),
    ("warning text", "Warntext"),
    ("terminal text", "Terminaltext"),
    ("terminal colours", "Terminalfarben"),
];
