// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin forms, API 3). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because other catalogs translate them already: "Save", "Cancel", "Add",
//! "Remove", "Move up", "Move down", "Invert", "too many entries", "This field must not be
//! empty.", "Too long: at most …", "Too many entries: at most {max}.".

pub const ENTRIES: &[(&str, &str)] = &[
    // Problems of a form a plugin sends
    ("field {field}: {problem}", "Feld {field}: {problem}"),
    (
        "a form is no JSON object",
        "ein Formular ist kein JSON-Objekt",
    ),
    (
        "a form needs \"type\": \"form\"",
        "ein Formular braucht \"type\": \"form\"",
    ),
    (
        "a form needs an id of 1 to 64 characters",
        "ein Formular braucht eine ID aus 1 bis 64 Zeichen",
    ),
    (
        "a button label is no text of at most 64 characters",
        "eine Knopfbeschriftung ist kein Text von höchstens 64 Zeichen",
    ),
    (
        "the fields are no JSON array",
        "die Felder sind kein JSON-Array",
    ),
    (
        "a form holds at most {max} fields",
        "ein Formular hat höchstens {max} Felder",
    ),
    ("the id is used twice", "die ID kommt zweimal vor"),
    ("a field is no JSON object", "ein Feld ist kein JSON-Objekt"),
    (
        "a field needs an id of 1 to 64 characters",
        "ein Feld braucht eine ID aus 1 bis 64 Zeichen",
    ),
    (
        "a label or hint is no text of at most 1,000 characters",
        "eine Beschriftung oder ein Hinweis ist kein Text von höchstens 1.000 Zeichen",
    ),
    (
        "max_length is no number from 1 to 65,536",
        "max_length ist keine Zahl von 1 bis 65.536",
    ),
    (
        "min is above max, or step is not above 0",
        "min liegt über max, oder step ist nicht größer als 0",
    ),
    ("unknown field type", "unbekannter Feldtyp"),
    (
        "a select needs 1 to 1,000 options, each value once",
        "eine Auswahl braucht 1 bis 1.000 Optionen, jeden Wert einmal",
    ),
    (
        "lists nest at most {max} deep",
        "Listen sind höchstens {max} Ebenen tief verschachtelt",
    ),
    (
        "a list needs either \"item\" or \"fields\"",
        "eine Liste braucht entweder \"item\" oder \"fields\"",
    ),
    (
        "max_items is no number from 1 to 5,000",
        "max_items ist keine Zahl von 1 bis 5.000",
    ),
    (
        "the value does not fit the field",
        "der Wert passt nicht zum Feld",
    ),
    // Checks of the values the user types
    ("Not a number.", "Keine Zahl."),
    ("At least {min}.", "Mindestens {min}."),
    ("At most {max}.", "Höchstens {max}."),
    ("Use the format {format}.", "Bitte im Format {format}."),
    // List entries
    ("Switch this entry off", "Diesen Eintrag ausschalten"),
    ("Switch this entry on", "Diesen Eintrag einschalten"),
];
