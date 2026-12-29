// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (plugin layouts of API 5: the checks of a layout tree and its updates).
//! Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "an answer has only one of panel, layout and update",
        "eine Antwort hat nur eines von panel, layout und update",
    ),
    ("the node has no type", "der Knoten hat keinen Typ"),
    (
        "the layout has more than 100000 nodes",
        "das Layout hat mehr als 100000 Knoten",
    ),
    (
        "the layout has more than 100000 list items",
        "das Layout hat mehr als 100000 Listeneinträge",
    ),
    (
        "the layout nests deeper than 24 levels",
        "das Layout ist tiefer als 24 Ebenen verschachtelt",
    ),
    (
        "the orders of an update name more than 100000 keys",
        "die orders eines Updates nennen mehr als 100000 Schlüssel",
    ),
    (
        "the layout weighs more than 16 MiB (its texts, plus 64 bytes for each part of a table or form)",
        "das Layout wiegt mehr als 16 MiB (seine Texte, dazu 64 Bytes je Teil einer Tabelle oder eines Formulars)",
    ),
    (
        "two nodes of one list item have the same id",
        "zwei Knoten eines Listeneintrags haben dieselbe ID",
    ),
    (
        "no list, table or form inside a list item",
        "keine Liste, Tabelle und kein Formular in einem Listeneintrag",
    ),
    (
        "a list of nodes was expected",
        "eine Liste von Knoten wurde erwartet",
    ),
    (
        "a size is \"fill\", a fill share of 1 to 12, \"content\" or 0 to 4096 pixels",
        "eine Größe ist \"fill\", ein fill-Anteil von 1 bis 12, \"content\" oder 0 bis 4096 Pixel",
    ),
    (
        "a size is 0 to 4096 pixels",
        "eine Größe ist 0 bis 4096 Pixel",
    ),
    (
        "the minimum is larger than the maximum",
        "das Minimum ist größer als das Maximum",
    ),
    (
        "a spacing is 0 to 64 pixels",
        "ein Abstand ist 0 bis 64 Pixel",
    ),
    (
        "a padding is a number or a pair of numbers from 0 to 64",
        "ein Innenabstand ist eine Zahl oder ein Zahlenpaar von 0 bis 64",
    ),
    ("an unknown frame", "ein unbekannter Rahmen"),
    (
        "a grid has 1 to 12 columns",
        "ein Raster hat 1 bis 12 Spalten",
    ),
    (
        "a minimum column width is 40 to 1200 pixels",
        "eine kleinste Spaltenbreite ist 40 bis 1200 Pixel",
    ),
    (
        "a scroll needs one child node",
        "ein Scrollbereich braucht einen Kindknoten",
    ),
    (
        "a text has either text or spans",
        "ein Text hat entweder text oder spans",
    ),
    (
        "a text has 1 to 64 spans",
        "ein Text hat 1 bis 64 Abschnitte",
    ),
    (
        "small and large exclude each other",
        "small und large schließen sich aus",
    ),
    ("an unknown wrap", "ein unbekannter Umbruch"),
    ("a line count is 1 to 100", "eine Zeilenzahl ist 1 bis 100"),
    (
        "an icon Patina does not have",
        "ein Symbol, das Patina nicht hat",
    ),
    ("an unknown size", "eine unbekannte Größe"),
    (
        "a button needs a label or an icon",
        "eine Schaltfläche braucht eine Beschriftung oder ein Symbol",
    ),
    (
        "a time is unix seconds at most 100 years from now",
        "eine Zeit ist in Unix-Sekunden höchstens 100 Jahre von jetzt entfernt",
    ),
    (
        "a pause is 0 to 5000 milliseconds",
        "eine Pause ist 0 bis 5000 Millisekunden lang",
    ),
    (
        "a select or multi has 1 to 1000 options",
        "eine Auswahl hat 1 bis 1000 Optionen",
    ),
    (
        "a segment has 2 to 12 options",
        "ein Segment hat 2 bis 12 Optionen",
    ),
    (
        "an option value has 1 to 512 bytes",
        "ein Optionswert hat 1 bis 512 Bytes",
    ),
    (
        "two options have the same value",
        "zwei Optionen haben denselben Wert",
    ),
    ("no option has this value", "keine Option hat diesen Wert"),
    (
        "a value is a list of option values",
        "ein Wert ist eine Liste von Optionswerten",
    ),
    (
        "a tri-state value maps option values to on or off",
        "ein Dreifach-Wert ordnet Optionswerten on oder off zu",
    ),
    ("a value is named twice", "ein Wert ist doppelt genannt"),
    (
        "a list item needs a key of 1 to 512 bytes",
        "ein Listeneintrag braucht einen Schlüssel von 1 bis 512 Bytes",
    ),
    (
        "two items have the same key",
        "zwei Einträge haben denselben Schlüssel",
    ),
    (
        "an item height is 24 to 400 pixels",
        "eine Eintragshöhe ist 24 bis 400 Pixel",
    ),
    (
        "a list item needs a node",
        "ein Listeneintrag braucht einen Knoten",
    ),
    (
        "an update has at most 1000 operations",
        "ein Update hat höchstens 1000 Operationen",
    ),
    (
        "an operation is either replace or list",
        "eine Operation ist entweder replace oder list",
    ),
    (
        "no node outside list items has this id",
        "kein Knoten außerhalb von Listeneinträgen hat diese ID",
    ),
    ("no list has this id", "keine Liste hat diese ID"),
    (
        "order names every key of the list exactly once",
        "order nennt jeden Schlüssel der Liste genau einmal",
    ),
    ("update without a layout", "update ohne Layout"),
];
