// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the file preview). Key = English text exactly as passed to `tr()`.
//!
//! Not listed here because another catalog translates it already: "Search", "Copy", "Preview",
//! "Text", "Loading…", "Follow", "No preview for this kind of file." and "Only the first {size}
//! are shown.".

pub const ENTRIES: &[(&str, &str)] = &[
    ("Reload", "Neu laden"),
    ("Path of a file", "Pfad einer Datei"),
    (
        "Type the path of a file above and press Enter.",
        "Gib oben den Pfad einer Datei ein und drücke Enter.",
    ),
    ("Source", "Quelltext"),
    ("Rendered", "Darstellung"),
    ("Wrap", "Umbrechen"),
    ("No wrap", "Nicht umbrechen"),
    ("Following", "Folgt"),
    ("Fit", "Einpassen"),
    ("Actual size", "Originalgröße"),
    ("Expand all", "Alle aufklappen"),
    ("Collapse all", "Alle zuklappen"),
    ("Binary", "Binär"),
    ("UTF-8", "UTF-8"),
    ("UTF-8 (lossy)", "UTF-8 (verlustbehaftet)"),
    ("UTF-16", "UTF-16"),
    ("UTF-16 (lossy)", "UTF-16 (verlustbehaftet)"),
    ("No match", "Kein Treffer"),
    ("{n} lines", "{n} Zeilen"),
    ("{n} rows", "{n} Zeilen"),
    ("{n} values", "{n} Werte"),
    ("{w} × {h} px", "{w} × {h} px"),
    ("{n} long lines were cut.", "{n} lange Zeilen wurden gekürzt."),
    ("Showing the end of the file.", "Das Ende der Datei wird angezeigt."),
    (
        "More lines than the limit are not shown.",
        "Weitere Zeilen über der Grenze werden nicht angezeigt.",
    ),
    (
        "Parts of the file are not shown (limit).",
        "Teile der Datei werden nicht angezeigt (Grenze).",
    ),
    ("Only the first document is shown.", "Nur das erste Dokument wird angezeigt."),
    (
        "Binary file: the first {n} bytes as hex.",
        "Binärdatei: die ersten {n} Bytes als Hex.",
    ),
    ("The file could not be read.", "Die Datei konnte nicht gelesen werden."),
    ("This is not a usable path.", "Das ist kein verwendbarer Pfad."),
    (
        "{format} images are not shown: only PNG images can be shown.",
        "{format}-Bilder werden nicht angezeigt: nur PNG-Bilder können angezeigt werden.",
    ),
    (
        "The image is too large to show (at most {side} × {side} pixels).",
        "Das Bild ist zu groß für die Anzeige (höchstens {side} × {side} Pixel).",
    ),
    (
        "The image is damaged or cut off.",
        "Das Bild ist beschädigt oder abgeschnitten.",
    ),
    (
        "{what} is not valid (line {line}); shown as text.",
        "{what} ist ungültig (Zeile {line}); als Text angezeigt.",
    ),
    (
        "{what} is nested too deeply (line {line}); shown as text.",
        "{what} ist zu tief verschachtelt (Zeile {line}); als Text angezeigt.",
    ),
    (
        "{what} has too many values (line {line}); shown as text.",
        "{what} hat zu viele Werte (Zeile {line}); als Text angezeigt.",
    ),
    (
        "YAML anchors, aliases and tags are not followed (line {line}); shown as text.",
        "YAML-Anker, -Aliase und -Tags werden nicht aufgelöst (Zeile {line}); als Text angezeigt.",
    ),
    (
        "This YAML uses a feature that is not shown as a tree (line {line}); shown as text.",
        "Dieses YAML nutzt etwas, das nicht als Baum angezeigt wird (Zeile {line}); als Text angezeigt.",
    ),
    ("Preview file", "Datei in der Vorschau zeigen"),
    ("Open preview…", "Vorschau öffnen …"),
    (
        "Only with a selection that reads as the path of a file",
        "Nur mit einer Auswahl, die wie der Pfad einer Datei aussieht",
    ),
    (
        "The selection is not the path of a file.",
        "Die Auswahl ist nicht der Pfad einer Datei.",
    ),
    (
        "This path cannot be shown.",
        "Dieser Pfad kann nicht angezeigt werden.",
    ),
    (
        "Not connected. Reload to connect to the host.",
        "Nicht verbunden. Neu laden, um die Verbindung zum Host aufzubauen.",
    ),
    (
        "The connection could not be made.",
        "Die Verbindung konnte nicht aufgebaut werden.",
    ),
    ("File preview", "Dateivorschau"),
    (
        "Most a preview reads of a file",
        "Höchstens so viel liest die Vorschau von einer Datei",
    ),
    (
        "The first part of a file the preview pane shows, in MiB (a log: the last part). Never more than 8 MiB, 100000 lines.",
        "Der erste Teil einer Datei, den die Vorschau zeigt, in MiB (bei einem Log: der letzte Teil). Nie mehr als 8 MiB und 100000 Zeilen.",
    ),
    (
        "A preview of a log follows its end",
        "Die Vorschau eines Logs folgt dem Ende",
    ),
    ("Preview wraps long lines", "Die Vorschau bricht lange Zeilen um"),
    ("Read the previewed file again", "Die angezeigte Datei neu lesen"),
    ("Search in the preview", "In der Vorschau suchen"),
    ("Copy from the preview", "Aus der Vorschau kopieren"),
    (
        "Preview: show the text or the formatted view",
        "Vorschau: Text oder formatierte Ansicht zeigen",
    ),
    ("Preview: wrap long lines", "Vorschau: lange Zeilen umbrechen"),
    (
        "Preview: follow the end of the file",
        "Vorschau: dem Ende der Datei folgen",
    ),
];
