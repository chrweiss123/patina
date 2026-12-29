// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the team library source "Relay": shared folders, rights, folder keys
//! and objects over a relay). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("Too large for the relay.", "Zu groß für das Relay."),
    ("The relay's storage is full.", "Der Speicher des Relays ist voll."),
    (
        "This device has no key for this folder yet: somebody who manages the folder has to sync once to hand it over.",
        "Dieses Gerät hat noch keinen Schlüssel für diesen Ordner: Jemand, der den Ordner verwaltet, muss einmal synchronisieren, um ihn zu übergeben.",
    ),
    (
        "A member lost access to this folder: somebody who manages it has to renew its key before anything can be written.",
        "Ein Mitglied hat den Zugriff auf diesen Ordner verloren: Jemand, der ihn verwaltet, muss seinen Schlüssel erneuern, bevor etwas geschrieben werden kann.",
    ),
    ("Encrypting failed (too large?).", "Verschlüsseln fehlgeschlagen (zu groß?)."),
    (
        "A name has 1 to 64 characters and no control characters.",
        "Ein Name hat 1 bis 64 Zeichen und keine Steuerzeichen.",
    ),
    (
        "This device is no active member with sharing at this relay.",
        "Dieses Gerät ist an diesem Relay kein aktives Mitglied mit Teilen.",
    ),
    (
        "It was changed by somebody else meanwhile and was not deleted; look at the new version first.",
        "Es wurde inzwischen von jemand anderem geändert und nicht gelöscht; sieh dir zuerst die neue Version an.",
    ),
    ("In sync", "Synchron"),
    ("Conflict copy made", "Konfliktkopie angelegt"),
    ("Waiting for the key", "Wartet auf den Schlüssel"),
    ("No access", "Kein Zugriff"),
    ("Folder “{name}” created.", "Ordner „{name}“ angelegt."),
    ("Rights changed.", "Rechte geändert."),
    ("The folder key was handed over.", "Der Ordnerschlüssel wurde übergeben."),
    ("Shared “{name}”.", "„{name}“ geteilt."),
    (
        "“{name}” was changed by somebody else meanwhile. Nothing was overwritten: yours was stored as “{copy}”.",
        "„{name}“ wurde inzwischen von jemand anderem geändert. Nichts wurde überschrieben: Deine Fassung wurde als „{copy}“ gespeichert.",
    ),
    ("Deleted.", "Gelöscht."),
    ("Write", "Schreiben"),
    ("Read", "Lesen"),
    ("1 change", "1 Änderung"),
    ("{count} changes", "{count} Änderungen"),
    ("It could not be read.", "Es konnte nicht gelesen werden."),
    (
        "It could not be added to your own items.",
        "Es konnte nicht zu deinen eigenen Einträgen hinzugefügt werden.",
    ),
    (
        "Added to your own items as “{name}”.",
        "Als „{name}“ zu deinen eigenen Einträgen hinzugefügt.",
    ),
    ("The job broke off.", "Der Auftrag brach ab."),
    ("Folder {n}", "Ordner {n}"),
    ("(locked folder)", "(gesperrter Ordner)"),
    ("Item {n}", "Eintrag {n}"),
    ("Relay library: {name}", "Relay-Bibliothek: {name}"),
    (
        "Shared folders, end-to-end encrypted: the relay sees neither names nor contents.",
        "Geteilte Ordner, Ende-zu-Ende-verschlüsselt: Das Relay sieht weder Namen noch Inhalte.",
    ),
    ("New folder", "Neuer Ordner"),
    ("Sync", "Synchronisieren"),
    (
        "No shared folder yet. Admins create the first folders.",
        "Noch kein geteilter Ordner. Admins legen die ersten Ordner an.",
    ),
    ("Your rights: {rights}", "Deine Rechte: {rights}"),
    ("Share here", "Hier teilen"),
    ("Subfolder", "Unterordner"),
    ("Name of the subfolder", "Name des Unterordners"),
    ("Name of the folder, e.g. TOOC", "Name des Ordners, z. B. TOOC"),
    (
        "No own snippet or runbook to share.",
        "Kein eigenes Snippet und kein eigenes Runbook zum Teilen.",
    ),
    ("Inherit", "Erben"),
    (
        "Rights are inherited by the subfolders unless set there. Who loses read access keeps what they already fetched; new objects get a new key.",
        "Unterordner erben die Rechte, sofern dort nichts gesetzt ist. Wer das Leserecht verliert, behält, was schon abgerufen wurde; neue Objekte bekommen einen neuen Schlüssel.",
    ),
    ("No other member yet.", "Noch kein anderes Mitglied."),
    ("Admin: always everything", "Admin: immer alles"),
    (
        "Set here: {rights} (inherited: {inherited})",
        "Hier gesetzt: {rights} (geerbt: {inherited})",
    ),
    ("Inherited: {rights}", "Geerbt: {rights}"),
    (
        "Made admin with the relay's admin code — the relay's operator can do that. Patina never hands such an admin the folder key on its own: give it only if you know who this is.",
        "Mit dem Admin-Code des Relays zum Admin gemacht – das kann der Betreiber des Relays. Patina gibt einem solchen Admin den Ordnerschlüssel nie von selbst: Gib ihn nur, wenn du weißt, wer das ist.",
    ),
    ("Give folder key", "Ordnerschlüssel geben"),
    (
        "Delete it for everybody in this folder?",
        "Für alle in diesem Ordner löschen?",
    ),
    (
        "Unverified object: its writer no longer may write here. Not opened.",
        "Ungeprüftes Objekt: Wer es geschrieben hat, darf hier nicht mehr schreiben. Nicht geöffnet.",
    ),
    ("No key for this object yet.", "Noch kein Schlüssel für dieses Objekt."),
    ("Take into mine", "In meine übernehmen"),
    // The end-to-end trust anchor (`trust_page.rs`).
    ("unnamed device", "Gerät ohne Namen"),
    ("paired device {name}", "gekoppeltes Gerät {name}"),
    ("confirmed by {member}", "bestätigt von {member}"),
    ("not confirmed", "nicht bestätigt"),
    (
        "To share with others, pair your other devices or your colleagues' devices (Remote access → Devices, 8-digit comparison), then confirm them here.",
        "Um mit anderen zu teilen, kopple deine anderen Geräte oder die Geräte deiner Kolleginnen und Kollegen (Fernzugriff → Geräte, 8-stelliger Vergleich) und bestätige sie dann hier.",
    ),
    ("Confirm “{name}”?", "„{name}“ bestätigen?"),
    (
        "Compare this fingerprint with the device's owner out of band, by phone or in person, never over the relay or a message it could change:",
        "Vergleiche diesen Fingerabdruck mit der Person, der das Gerät gehört, auf einem anderen Weg – am Telefon oder persönlich, nie über das Relay oder eine Nachricht, die es verändern könnte:",
    ),
    (
        "Confirm only if it matches. Patina then hands this device the keys of the folders you manage, and other members see that you confirmed it.",
        "Bestätige nur, wenn er übereinstimmt. Patina gibt diesem Gerät dann die Schlüssel der Ordner, die du verwaltest, und andere Mitglieder sehen, dass du es bestätigt hast.",
    ),
    ("Confirm device", "Gerät bestätigen"),
    (
        "New device with access: {name} · {fingerprint}",
        "Neues Gerät mit Zugriff: {name} · {fingerprint}",
    ),
    (
        "It gets no folder key until a checked member confirms it.",
        "Es bekommt keinen Ordnerschlüssel, bis ein geprüftes Mitglied es bestätigt.",
    ),
    (
        "It gets no folder key until a checked member confirms it. Only a member who manages this folder and holds its key can do that.",
        "Es bekommt keinen Ordnerschlüssel, bis ein geprüftes Mitglied es bestätigt. Das kann nur ein Mitglied, das diesen Ordner verwaltet und seinen Schlüssel hat.",
    ),
];
