// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations of the extras of the Secrets page (health check, generator, rotation,
//! access log). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Generator
    ("space", "Leerzeichen"),
    ("none", "keins"),
    ("Generate a password", "Passwort erzeugen"),
    ("about {bits} bits", "etwa {bits} Bit"),
        ("Passphrase", "Passphrase"),
    ("Length", "Länge"),
    ("a–z", "a–z"),
    ("A–Z", "A–Z"),
    ("0–9", "0–9"),
    ("Symbols", "Sonderzeichen"),
    (
        "No look-alike characters (0 O 1 l I)",
        "Keine verwechselbaren Zeichen (0 O 1 l I)",
    ),
    ("Words", "Wörter"),
    ("Separator", "Trennzeichen"),
    ("Capital letters", "Großbuchstaben"),
    ("A digit at the end", "Eine Ziffer am Ende"),
    ("Generate another", "Neu erzeugen"),
    ("Use this value", "Diesen Wert verwenden"),
    ("Password generator", "Passwort-Generator"),
    (
        "The value is made here from the system's random numbers and is not kept.",
        "Der Wert entsteht hier aus den Zufallszahlen des Systems und wird nicht gespeichert.",
    ),
    // Health check
    ("share one value", "haben denselben Wert"),
    ("changed {days} ago", "vor {days} geändert"),
    ("not read for {days}", "seit {days} nicht gelesen"),
    (
        "scripts and the filler cannot find it",
        "Skripte und das Ausfüllen finden es nicht",
    ),
    ("Duplicates", "Doppelte"),
    ("Old", "Alte"),
    ("Unused", "Ungenutzte"),
    ("Without “Used at”", "Ohne „Genutzt bei“"),
        (
        "Old-secret reminders are off. Set a maximum age under Settings → Password manager → Locking & notices, or per secret in its editor.",
        "Die Erinnerung an alte Secrets ist aus. Ein Höchstalter lässt sich unter Einstellungen → Passwortmanager → Sperren & Hinweise setzen oder je Secret im Editor.",
    ),
    (
        "Reminder after {days}. A secret can have its own limit in its editor.",
        "Erinnerung nach {days}. Jedes Secret kann im Editor eine eigene Grenze haben.",
    ),
            (
        "Looks for secrets that share a value, are old or unused, or have no “Used at”. It never shows a value.",
        "Sucht Secrets mit gleichem Wert, alte oder ungenutzte und solche ohne „Genutzt bei“. Ein Wert wird nie angezeigt.",
    ),
    ("Nothing to fix.", "Nichts zu beheben."),
        (
        "Unused secrets are not judged yet: the access log does not reach back {days} days.",
        "Ungenutzte Secrets lassen sich noch nicht beurteilen: Das Zugriffsprotokoll reicht keine {days} Tage zurück.",
    ),
    ("Health check", "Gesundheits-Check"),
        ("{count} days", "{count} Tage"),
    // Rotation
    ("Global (off)", "Allgemein (aus)"),
    ("Global ({days} d)", "Allgemein ({days} T)"),
    ("Own limit", "Eigene Grenze"),
            // Access log
                    ("Hide access log", "Zugriffsprotokoll ausblenden"),
    ("Show access log", "Zugriffsprotokoll zeigen"),
    (
        "Every request of a script for a secret: when, which secret, who asked and what came of it. Never a value.",
        "Jede Anfrage eines Skripts nach einem Secret: wann, welches Secret, wer gefragt hat und was daraus wurde. Nie ein Wert.",
    ),
    ("No line fits the filters.", "Keine Zeile passt zu den Filtern."),
    (
        "{count} more: narrow the filters.",
        "{count} weitere: Filter enger fassen.",
    ),
    ("Access log", "Zugriffsprotokoll"),
        ("Program", "Programm"),
    ("Read the log again", "Protokoll neu lesen"),
];
