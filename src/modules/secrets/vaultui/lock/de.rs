// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations of the vault screens (lock). Key = English text exactly as passed to
//! `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Page and category.
    ("Locking & notices", "Sperren & Hinweise"),
    (
        "When the vault locks, the notice after it and waiting accesses.",
        "Wann der Tresor sperrt, der Hinweis danach und wartende Zugriffe.",
    ),
    ("Locking and notices", "Sperren und Hinweise"),
    ("with warning", "mit Warnung"),
    ("fixed", "fest"),
    (
        "A coloured dot marks the kind of each rule.",
        "Ein farbiger Punkt zeigt die Art jeder Regel.",
    ),
    ("on", "an"),
    ("off", "aus"),
    ("{count} min", "{count} Min."),
    ("{count} h", "{count} Std."),
    ("never", "nie"),
    ("{count} s", "{count} s"),
    ("always", "immer"),
    ("Off", "Aus"),
    ("Keyring", "Schlüsselbund"),
    ("TPM 2.0", "TPM 2.0"),
    (
        "Fixed: the key is wiped at once, nothing can turn this off.",
        "Fest: Der Schlüssel wird sofort gelöscht, nichts kann das abschalten.",
    ),
    (
        "At most 24 h, even if nothing else locks.",
        "Höchstens 24 Std., auch wenn sonst nichts sperrt.",
    ),
    (
        "Turning it off needs a warning and a confirmation.",
        "Zum Abschalten gehören eine Warnung und eine Bestätigung.",
    ),
    (
        "{mode}: not available here. {why}",
        "{mode}: hier nicht verfügbar. {why}",
    ),
    (
        "Only after the idle lock. After a screen lock, sleep and restart the vault always needs the full unlock.",
        "Nur nach der Sperre bei Leerlauf. Nach Bildschirmsperre, Ruhezustand und Neustart braucht der Tresor immer die volle Entsperrung.",
    ),
    (
        "Patina sets the limits. A system policy (/etc/patina/policy.toml) can narrow them, never loosen them.",
        "Patina setzt die Grenzen. Eine Systemrichtlinie (/etc/patina/policy.toml) kann sie verengen, nie lockern.",
    ),
    (
        "Counts only while quick unlock is on.",
        "Gilt nur, solange das Schnellentsperren an ist.",
    ),
    // Warning dialog.
    (
        "Turn off the lock with the screen?",
        "Die Sperre mit dem Bildschirm abschalten?",
    ),
    ("Turn it off anyway", "Trotzdem abschalten"),
    ("Turn it on", "Einschalten"),
    ("Turn on quick unlock?", "Schnellentsperren einschalten?"),
    ("Cancel", "Abbrechen"),
    (
        "Nothing changes until you press “Apply” on the page.",
        "Erst „Übernehmen“ auf der Seite ändert etwas.",
    ),
    // Notice bar and pending accesses.
    ("just now", "gerade eben"),
    ("{count} min ago", "vor {count} Min."),
    ("waits for the unlock", "wartet auf die Entsperrung"),
    ("asks for your answer", "wartet auf Ihre Antwort"),
    ("waits for the key", "wartet auf den Schlüssel"),
    ("Script", "Skript"),
    ("expires in {time}", "läuft in {time} ab"),
    (
        "Vault locked at {time} · {cause}",
        "Tresor um {time} gesperrt · {cause}",
    ),
    ("The vault is locked.", "Der Tresor ist gesperrt."),
    (
        "Accesses wait for your answer.",
        "Zugriffe warten auf Ihre Antwort.",
    ),
    ("Close", "Schließen"),
    ("Release", "Freigeben"),
    ("Deny", "Ablehnen"),
    ("Unlock", "Entsperren"),
    ("1 access waits", "1 Zugriff wartet"),
    ("{count} accesses wait", "{count} Zugriffe warten"),
    (
        "Release works only after the unlock and asks once for each access. An access that is not answered expires after {minutes} min.",
        "Freigeben geht erst nach der Entsperrung und fragt bei jedem Zugriff einmal nach. Ein unbeantworteter Zugriff läuft nach {minutes} Min. ab.",
    ),
    // Status bar pill.
    (
        "The vault is open and locks itself in {minutes} min. Click to open the Secrets page.",
        "Der Tresor ist offen und sperrt sich in {minutes} Min. Klicken öffnet die Seite „Geheimnisse“.",
    ),
    (
        "The vault is open. Click to open the Secrets page.",
        "Der Tresor ist offen. Klicken öffnet die Seite „Geheimnisse“.",
    ),
    (
        "The vault is locked. Click to unlock it on the Secrets page.",
        "Der Tresor ist gesperrt. Klicken entsperrt ihn auf der Seite „Geheimnisse“.",
    ),
];
