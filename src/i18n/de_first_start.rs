// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the first start of 3.0: the old folders are renamed).

pub const ENTRIES: &[(&str, &str)] = &[
    (
        "Nothing to do: the folders are those of Patina 3.0.",
        "Nichts zu tun: Die Ordner sind die von Patina 3.0.",
    ),
    (
        "Patina 3.0 starts new: the folders of your earlier version were renamed, nothing was deleted or copied: {list}",
        "Patina 3.0 beginnt neu: Die Ordner deiner früheren Version wurden umbenannt, nichts wurde gelöscht oder kopiert: {list}",
    ),
    (
        "Patina 3.0 could not rename the old folder {folder} ({reason}); rename it yourself, for example to {folder}.vor-3.0",
        "Patina 3.0 konnte den alten Ordner {folder} nicht umbenennen ({reason}); benenne ihn selbst um, zum Beispiel in {folder}.vor-3.0",
    ),
    (
        "it is a link that does not lie in your home folder",
        "er ist ein Link, der nicht in deinem Home-Ordner liegt",
    ),
    ("it belongs to another user", "er gehört einem anderen Benutzer"),
    (
        "Patina 3.0 did not rename the folders of your earlier version because a Patina still runs on them: close all its windows, then start Patina again",
        "Patina 3.0 hat die Ordner deiner früheren Version nicht umbenannt, weil noch ein Patina darauf läuft: Schließe alle seine Fenster und starte Patina dann neu",
    ),
    (
        "Patina 3.0 has not renamed the folders of your earlier version yet: start Patina or run patina --first-start",
        "Patina 3.0 hat die Ordner deiner früheren Version noch nicht umbenannt: Starte Patina oder führe patina --first-start aus",
    ),
];
