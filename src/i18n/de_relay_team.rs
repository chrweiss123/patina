// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (relay management: the "Management" section of a relay, its errors and
//! the readable rows of the verified log). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // Keyring and errors
    (
        "The management data saved for this relay is not valid.",
        "Die für dieses Relay gespeicherten Verwaltungsdaten sind ungültig.",
    ),
    (
        "The relay's management log does not verify ({error}); nothing of it was used.",
        "Das Verwaltungsprotokoll des Relays lässt sich nicht prüfen ({error}); nichts davon wurde übernommen.",
    ),
    (
        "The relay shows a different management log than the one pinned for it (another genesis). Nothing was used; ask the relay's operator.",
        "Das Relay zeigt ein anderes Verwaltungsprotokoll als das für es gemerkte (andere Genesis). Nichts wurde übernommen; frag den Betreiber des Relays.",
    ),
    (
        "The relay shows an older or forked management log than the one verified before. Nothing was used.",
        "Das Relay zeigt ein älteres oder abgezweigtes Verwaltungsprotokoll als das zuvor geprüfte. Nichts wurde übernommen.",
    ),
    (
        "The log kept changing while signing; try again.",
        "Das Protokoll hat sich beim Signieren ständig geändert; bitte noch einmal versuchen.",
    ),
    (
        "Somebody changed this meanwhile, so nothing was signed. Look at the current state and switch it again if it is still needed.",
        "Jemand hat das inzwischen geändert, deshalb wurde nichts signiert. Schau dir den aktuellen Stand an und schalte es noch einmal um, wenn du es weiterhin brauchst.",
    ),
    (
        "This is not an admin code: 25 letters and digits, as patina-relay printed it.",
        "Das ist kein Admin-Code: 25 Buchstaben und Ziffern, so wie patina-relay ihn ausgegeben hat.",
    ),
    // Job limits, log quota, forwarding off, removing a member
    (
        "The relay did not finish in time, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there.",
        "Das Relay ist nicht rechtzeitig fertig geworden, deshalb hat Patina abgebrochen. Nichts Ungeprüftes wurde übernommen, und das Geprüfte bleibt erhalten: Die nächste Synchronisierung macht dort weiter.",
    ),
    (
        "The relay sent more than {mib} MiB of management log at once, so Patina stopped. Nothing unverified was used, and what verified is kept: the next sync continues there.",
        "Das Relay hat auf einmal mehr als {mib} MiB Verwaltungsprotokoll geschickt, deshalb hat Patina abgebrochen. Nichts Ungeprüftes wurde übernommen, und das Geprüfte bleibt erhalten: Die nächste Synchronisierung macht dort weiter.",
    ),
    (
        "The relay accepts no more changes from this device for now: its daily budget for log entries is used up, or the log is nearly full and only admins can still block, remove or change roles and features. Patina does not try again on its own; try tomorrow or ask an admin.",
        "Das Relay nimmt von diesem Gerät vorerst keine Änderungen mehr an: Sein Tagesbudget für Protokolleinträge ist aufgebraucht, oder das Protokoll ist fast voll und nur Admins können noch sperren, entfernen oder Rollen und Funktionen ändern. Patina versucht es nicht von selbst erneut; bitte morgen noch einmal versuchen oder einen Admin fragen.",
    ),
    (
        "access denied: the relay does not know this device's access key, or its admin has not enabled remote access or session sharing for this device",
        "Zugriff verweigert: Das Relay kennt den Zugangsschlüssel dieses Geräts nicht, oder sein Admin hat weder Fernzugriff noch das Teilen von Sitzungen für dieses Gerät eingeschaltet",
    ),
    (
        "Your relay admin has not enabled remote access or session sharing for this device.",
        "Dein Relay-Admin hat weder Fernzugriff noch das Teilen von Sitzungen für dieses Gerät eingeschaltet.",
    ),
    ("Remove…", "Entfernen …"),
    ("Remove for good", "Endgültig entfernen"),
    (
        "Remove {device} for good? This is final and cannot be undone. The device keeps everything it has already downloaded.",
        "{device} endgültig entfernen? Das ist endgültig und lässt sich nicht rückgängig machen. Das Gerät behält alles, was es schon heruntergeladen hat.",
    ),
    (
        "Not authorized: your role does not allow this.",
        "Nicht berechtigt: Deine Rolle erlaubt das nicht.",
    ),
    (
        "This device is not an active member of the relay.",
        "Dieses Gerät ist kein aktives Mitglied des Relays.",
    ),
    (
        "The last admin cannot be demoted, blocked or removed.",
        "Der letzte Admin kann nicht herabgestuft, gesperrt oder entfernt werden.",
    ),
    ("That changes nothing.", "Das ändert nichts."),
    (
        "A limit of the team is reached (members, folders, folder depth), or this device changed its storage key less than a day ago.",
        "Ein Limit des Teams ist erreicht (Mitglieder, Ordner, Ordnertiefe), oder dieses Gerät hat seinen Speicherschlüssel vor weniger als einem Tag gewechselt.",
    ),
    (
        "The relay refused the values. If this device's clock is off by more than 10 minutes, set it right and try again.",
        "Das Relay hat die Werte abgelehnt. Geht die Uhr dieses Geräts um mehr als 10 Minuten falsch, stell sie richtig und versuch es noch einmal.",
    ),
    ("Refused by the rules: {error}", "Von den Regeln abgelehnt: {error}"),
    (
        "This device's access key is blocked at this relay.",
        "Der Zugangsschlüssel dieses Geräts ist bei diesem Relay gesperrt.",
    ),
    (
        "This device waits for approval by the relay's admins.",
        "Dieses Gerät wartet auf die Freigabe durch die Admins des Relays.",
    ),
    ("The admin code is wrong or used up.", "Der Admin-Code ist falsch oder schon verbraucht."),
    ("Too many attempts; try again later.", "Zu viele Versuche; bitte später noch einmal."),
    ("Management is not active at this relay.", "Die Verwaltung ist bei diesem Relay nicht aktiv."),
    // The section
    ("Management", "Verwaltung"),
    ("Close management", "Verwaltung schließen"),
    ("Device {n}", "Gerät {n}"),
    ("Syncing…", "Wird abgeglichen …"),
    (
        "Management log fingerprint (pinned on first contact): {fingerprint}",
        "Fingerabdruck des Verwaltungsprotokolls (beim ersten Kontakt gemerkt): {fingerprint}",
    ),
    ("Management of “{relay}”", "Verwaltung von „{relay}“"),
    ("Not synced yet.", "Noch nicht abgeglichen."),
    ("This device: {id}", "Dieses Gerät: {id}"),
    ("active, {role}; features: {features}", "aktiv, {role}; Funktionen: {features}"),
    (
        "waits for approval by the relay's admins",
        "wartet auf die Freigabe durch die Admins des Relays",
    ),
    ("removed", "entfernt"),
    ("not a member", "kein Mitglied"),
    ("Activate management…", "Verwaltung aktivieren …"),
    (
        "Enter an admin code from patina-relay admin-code to become an admin. Every member sees in the log that an admin code was used.",
        "Gib einen Admin-Code von patina-relay admin-code ein, um Admin zu werden. Jedes Mitglied sieht im Protokoll, dass ein Admin-Code verwendet wurde.",
    ),
    (
        "Enter the admin code patina-relay init printed. This device becomes the relay's first admin; other devices then need an approval. Approved devices get every feature by default; you can change that below.",
        "Gib den Admin-Code ein, den patina-relay init ausgegeben hat. Dieses Gerät wird der erste Admin des Relays; andere Geräte brauchen danach eine Freigabe. Freigegebene Geräte bekommen standardmäßig alle Funktionen; das lässt sich unten ändern.",
    ),
    ("Activate", "Aktivieren"),
    ("Waiting for approval", "Warten auf Freigabe"),
    ("No device is waiting.", "Kein Gerät wartet."),
    ("Approve", "Freigeben"),
    ("this device", "dieses Gerät"),
    (
        "Made admin with the relay's admin code: the relay's operator can do this.",
        "Mit dem Admin-Code des Relays zum Admin gemacht: Das kann der Betreiber des Relays.",
    ),
    ("remote access", "Fernzugriff"),
    ("session sharing", "Sitzung teilen"),
    ("sharing", "Teilen"),
    ("Every member may approve devices", "Jedes Mitglied darf Geräte freigeben"),
    ("Default features of approved devices", "Standardfunktionen freigegebener Geräte"),
    (
        "Admins always have every feature. A device's own switches override these.",
        "Admins haben immer alle Funktionen. Die eigenen Schalter eines Geräts gehen diesen vor.",
    ),
    ("Invitations", "Einladungen"),
    ("Uses: 1 to 1000; days: 1 to 365.", "Verwendungen: 1 bis 1000; Tage: 1 bis 365."),
    (
        "Give the invitation a label (up to 64 characters).",
        "Gib der Einladung eine Bezeichnung (bis zu 64 Zeichen).",
    ),
    (
        "The new invitation line is hidden while presentation mode is on.",
        "Die neue Einladungszeile ist verborgen, solange der Präsentationsmodus an ist.",
    ),
    (
        "Hand this line to the new device once (it adds the relay with it); Patina does not show it again.",
        "Gib diese Zeile einmal an das neue Gerät weiter (es fügt damit das Relay hinzu); Patina zeigt sie nicht noch einmal.",
    ),
    ("Label, e.g. Laptop of Sam", "Bezeichnung, z. B. Laptop von Sam"),
    ("Uses (1)", "Verwendungen (1)"),
    ("Days (7)", "Tage (7)"),
    ("Create invitation", "Einladung erstellen"),
    ("{count} uses", "{count} Verwendungen"),
    ("withdrawn", "zurückgezogen"),
    ("Withdraw", "Zurückziehen"),
    ("Log (verified, newest first)", "Protokoll (geprüft, neueste zuerst)"),
    ("(hidden while presenting)", "(beim Präsentieren verborgen)"),
    ("… and {count} older entries", "… und {count} ältere Einträge"),
    // Roles and features
    ("Admin", "Admin"),
    ("Approver", "Freigeber"),
    ("Member", "Mitglied"),
    ("no features", "keine Funktionen"),
    // Log rows
    ("activated management (first admin)", "hat die Verwaltung aktiviert (erster Admin)"),
    (
        "became admin with the relay's admin code (issued by the operator)",
        "wurde mit dem Admin-Code des Relays Admin (vom Betreiber ausgegeben)",
    ),
    ("approved {who} as “{name}”", "hat {who} als „{name}“ freigegeben"),
    ("made {who} {role}", "hat {who} zu {role} gemacht"),
    ("blocked {who}", "hat {who} gesperrt"),
    ("unblocked {who}", "hat {who} entsperrt"),
    ("removed {who}", "hat {who} entfernt"),
    ("set the features of {who}: {features}", "hat die Funktionen von {who} gesetzt: {features}"),
    ("set the default features: {features}", "hat die Standardfunktionen gesetzt: {features}"),
    ("changed the settings", "hat die Einstellungen geändert"),
    ("invited “{name}”", "hat „{name}“ eingeladen"),
    ("withdrew the invitation {id}", "hat die Einladung {id} zurückgezogen"),
    ("published its storage key", "hat seinen Speicherschlüssel veröffentlicht"),
    ("created or renamed a shared folder", "hat einen geteilten Ordner angelegt oder umbenannt"),
    ("changed the folder rights of {who}", "hat die Ordnerrechte von {who} geändert"),
    ("handed a folder key to {who}", "hat {who} einen Ordnerschlüssel übergeben"),
];
