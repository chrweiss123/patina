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
    ("Sidebars of its own", "Eigene Seitenleisten"),
    ("Sidebars", "Seitenleisten"),
    (
        "No plugin offers a sidebar.",
        "Kein Plugin bietet eine Seitenleiste an.",
    ),
    (
        "Plugin “{plugin}” cannot show this sidebar now.",
        "Plugin „{plugin}“ kann diese Seitenleiste gerade nicht zeigen.",
    ),
    (
        "This plugin is not installed.",
        "Dieses Plugin ist nicht installiert.",
    ),
    ("The plugin is not running.", "Das Plugin läuft nicht."),
    (
        "The system policy does not allow plugin sidebars.",
        "Die Systemrichtlinie erlaubt keine Plugin-Seitenleisten.",
    ),
    (
        "The plugin may no longer show sidebars (Settings → Plugins).",
        "Das Plugin darf keine Seitenleisten mehr zeigen (Einstellungen → Plugins).",
    ),
    ("Loading…", "Wird geladen …"),
    ("Filter", "Filtern"),
    ("Nothing to show.", "Nichts anzuzeigen."),
    ("Other", "Sonstige"),
    ("{shown} of {count}", "{shown} von {count}"),
    ("Esc terminal", "Esc Terminal"),
    (
        "↑↓ choose · F5 read again · Esc terminal",
        "↑↓ wählen · F5 neu lesen · Esc Terminal",
    ),
    // Checks of a sidebar's answer
    ("{problem} (at {place})", "{problem} (bei {place})"),
    (
        "the answer is larger than 16 MiB",
        "die Antwort ist größer als 16 MiB",
    ),
    (
        "the answer is not valid JSON",
        "die Antwort ist kein gültiges JSON",
    ),
    (
        "the answer is not a JSON object",
        "die Antwort ist kein JSON-Objekt",
    ),
    (
        "a list of elements was expected",
        "eine Liste von Elementen wurde erwartet",
    ),
    (
        "the elements nest deeper than 16 levels",
        "die Elemente sind tiefer als 16 Ebenen verschachtelt",
    ),
    ("an object was expected", "ein Objekt wurde erwartet"),
    ("a text was expected", "ein Text wurde erwartet"),
    (
        "a text is longer than 8192 characters",
        "ein Text ist länger als 8192 Zeichen",
    ),
    ("a required text is missing", "ein nötiger Text fehlt"),
    (
        "true or false was expected",
        "true oder false wurde erwartet",
    ),
    ("an unknown colour", "eine unbekannte Farbe"),
    ("an unknown style", "ein unbekannter Stil"),
    (
        "an id has 1 to 64 letters, digits or -_.:",
        "eine ID hat 1 bis 64 Buchstaben, Ziffern oder -_.:",
    ),
    ("the element needs an id", "das Element braucht eine ID"),
    (
        "two elements have the same id",
        "zwei Elemente haben dieselbe ID",
    ),
    (
        "the panel has more than 10000 elements",
        "die Seitenleiste hat mehr als 10000 Elemente",
    ),
    ("the element has no type", "das Element hat keinen Typ"),
    ("an unknown element type", "ein unbekannter Elementtyp"),
    ("a list was expected", "eine Liste wurde erwartet"),
    ("more than 200 properties", "mehr als 200 Eigenschaften"),
    (
        "a table has 1 to 32 columns",
        "eine Tabelle hat 1 bis 32 Spalten",
    ),
    (
        "two columns have the same id",
        "zwei Spalten haben dieselbe ID",
    ),
    (
        "a width is a number from 1 to 12",
        "eine Breite ist eine Zahl von 1 bis 12",
    ),
    ("an unknown alignment", "eine unbekannte Ausrichtung"),
    ("more than 32 row actions", "mehr als 32 Zeilenaktionen"),
    (
        "two actions have the same id",
        "zwei Aktionen haben dieselbe ID",
    ),
    (
        "the panel has more than 100000 rows",
        "die Seitenleiste hat mehr als 100000 Zeilen",
    ),
    (
        "two rows have the same key",
        "zwei Zeilen haben denselben Schlüssel",
    ),
    ("no column has this id", "keine Spalte hat diese ID"),
    (
        "a row needs a key of 1 to 512 bytes",
        "eine Zeile braucht einen Schlüssel aus 1 bis 512 Bytes",
    ),
    (
        "a row has more cells than the table has columns",
        "eine Zeile hat mehr Zellen als die Tabelle Spalten",
    ),
    (
        "a number or a text was expected",
        "eine Zahl oder ein Text wurde erwartet",
    ),
    (
        "the table has no action with this id",
        "die Tabelle hat keine Aktion mit dieser ID",
    ),
    ("more than 8 actions", "mehr als 8 Aktionen"),
    (
        "an unknown action or a field it does not know",
        "eine unbekannte Aktion oder ein Feld, das sie nicht kennt",
    ),
    (
        "a host connects with ssh or tsh",
        "ein Host verbindet sich mit ssh oder tsh",
    ),
    (
        "the host or the user is not valid",
        "der Host oder der Benutzer ist ungültig",
    ),
    (
        "the text for the input is empty, too long or holds control characters",
        "der Text für die Eingabe ist leer, zu lang oder enthält Steuerzeichen",
    ),
    (
        "the id is not a valid name",
        "die ID ist kein gültiger Name",
    ),
    (
        "Drawn by Patina in its own style. Hosts open the usual way (a live pane asks first), text goes to the input line without Enter.",
        "Von Patina im eigenen Stil gezeichnet. Hosts öffnen auf dem üblichen Weg (ein Live-Pane fragt vorher), Text kommt ohne Enter in die Eingabezeile.",
    ),
    // API 4
    ("an unknown variant", "eine unbekannte Variante"),
    ("more than 200 tiles", "mehr als 200 Kacheln"),
    (
        "a number from 1 to 4 was expected",
        "eine Zahl von 1 bis 4 wurde erwartet",
    ),
    (
        "a target is pane, split or tab",
        "ein Ziel ist pane, split oder tab",
    ),
    (
        "the text to copy is empty, larger than 64 KiB or holds control characters",
        "der Text zum Kopieren ist leer, größer als 64 KiB oder enthält Steuerzeichen",
    ),
    ("Copy text to the clipboard", "Text in die Zwischenablage kopieren"),
    ("Clipboard", "Zwischenablage"),
    (
        "Only after a click in its sidebar, through the clipboard history (which keeps no secrets).",
        "Nur nach einem Klick in seiner Seitenleiste, über den Zwischenablage-Verlauf (der keine Geheimnisse behält).",
    ),
];
