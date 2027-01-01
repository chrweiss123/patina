// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (Patina Secrets: the "Secrets" settings page, the vault in the app, the
//! password filler's vault entries, the secret card). Key = English text exactly as passed to
//! `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The page (settings_secrets.rs)
    ("Secrets", "Geheimnisse"),
    (
        "Patina Secrets keeps passwords and tokens in one encrypted vault on this computer. Scripts get them with “patina secret”, the password filler offers them at password prompts, and presentation mode masks their values on the screen.",
        "Patina Secrets bewahrt Passwörter und Tokens in einem verschlüsselten Tresor auf diesem Computer auf. Skripte holen sie mit „patina secret“, das Passwort-Ausfüllen bietet sie an Passwortabfragen an, und der Präsentationsmodus maskiert ihre Werte auf dem Bildschirm.",
    ),
    (
        "Patina has no data folder here, so there can be no vault.",
        "Patina hat hier keinen Datenordner, deshalb kann es keinen Tresor geben.",
    ),
    ("Create a vault", "Tresor anlegen"),
    ("Vault password", "Tresorpasswort"),
    (
        "At least 8 characters; a passphrase of several words is best.",
        "Mindestens 8 Zeichen; am besten ein Satz aus mehreren Wörtern.",
    ),
    ("Repeat the password", "Passwort wiederholen"),
    (
        "A YubiKey or another FIDO2 key as second factor: the vault opens only with the password and a touch of this key (needs the package fido2-tools).",
        "Ein YubiKey oder ein anderer FIDO2-Schlüssel als zweiter Faktor: Der Tresor öffnet sich nur mit dem Passwort und einer Berührung dieses Schlüssels (braucht das Paket fido2-tools).",
    ),
    ("Use a security key", "Sicherheitsschlüssel verwenden"),
    (
        "PIN of the security key (if it has one)",
        "PIN des Sicherheitsschlüssels (falls er eine hat)",
    ),
    (
        "There is no way back: if you lose the password (or the security key), the vault and everything in it is lost. Nobody can open it, Patina neither. Keep the password somewhere safe.",
        "Es gibt keinen Weg zurück: Wenn du das Passwort (oder den Sicherheitsschlüssel) verlierst, ist der Tresor mit allem darin verloren. Niemand kann ihn öffnen, auch Patina nicht. Bewahre das Passwort an einem sicheren Ort auf.",
    ),
    (
        "I understand that a lost password or key cannot be recovered",
        "Ich weiß, dass ein verlorenes Passwort oder ein verlorener Schlüssel nicht wiederherzustellen ist",
    ),
    ("Create vault", "Tresor anlegen"),
    (
        "Touch the security key when it blinks.",
        "Berühre den Sicherheitsschlüssel, wenn er blinkt.",
    ),
    ("Too short: at least 8 characters.", "Zu kurz: mindestens 8 Zeichen."),
    (
        "Weak: a longer password or a passphrase of several words is better.",
        "Schwach: Ein längeres Passwort oder ein Satz aus mehreren Wörtern ist besser.",
    ),
    (
        "Fair: a few more characters make it strong.",
        "Mittel: Ein paar Zeichen mehr machen es stark.",
    ),
    ("Strong.", "Stark."),
    ("The two passwords differ.", "Die beiden Passwörter sind verschieden."),
    (
        "Tick that you know a lost password cannot be recovered.",
        "Hake an, dass du weißt: Ein verlorenes Passwort ist nicht wiederherzustellen.",
    ),
    ("Unlocking…", "Wird entsperrt …"),
    (
        "The vault is locked. Its password opens it; with a security key, touch the key when it blinks.",
        "Der Tresor ist gesperrt. Sein Passwort öffnet ihn; mit Sicherheitsschlüssel berühre den Schlüssel, wenn er blinkt.",
    ),
    (
        "Unlocked · {count} · with security key",
        "Entsperrt · {count} · mit Sicherheitsschlüssel",
    ),
    ("Unlocked · {count}", "Entsperrt · {count}"),
    ("Vault", "Tresor"),
    ("New secret", "Neues Geheimnis"),
    ("Edit secret", "Geheimnis bearbeiten"),
    ("Change password", "Passwort ändern"),
    ("Lock", "Sperren"),
    ("Current password", "Aktuelles Passwort"),
    ("New password", "Neues Passwort"),
    ("Repeat the new password", "Neues Passwort wiederholen"),
    ("Type the current password.", "Gib das aktuelle Passwort ein."),
    ("Keep the security key", "Sicherheitsschlüssel behalten"),
    ("Another security key", "Anderer Sicherheitsschlüssel"),
    ("No security key", "Kein Sicherheitsschlüssel"),
    ("Add a security key", "Sicherheitsschlüssel hinzufügen"),
    (
        "Changing the password… With a security key, touch it when it blinks.",
        "Passwort wird geändert … Mit Sicherheitsschlüssel berühre ihn, wenn er blinkt.",
    ),
    ("Value", "Wert"),
    ("Where used (optional)", "Wo verwendet (optional)"),
    (
        "Hosts as user@host (separated by commas): the password filler offers the secret at their password prompts.",
        "Hosts als benutzer@host (durch Kommas getrennt): Das Passwort-Ausfüllen bietet das Geheimnis an ihren Passwortabfragen an.",
    ),
    ("Note (optional)", "Notiz (optional)"),
    ("Scripts", "Skripte"),
    ("Free", "Frei"),
    ("Ask", "Fragen"),
    ("Ask + touch", "Fragen + Berühren"),
    ("Never", "Nie"),
    (
        "How a script gets this secret: freely, after you agree, after you agree and touch the security key, or never.",
        "Wie ein Skript dieses Geheimnis bekommt: frei, nach deiner Zustimmung, nach deiner Zustimmung und einer Berührung des Sicherheitsschlüssels, oder nie.",
    ),
    (
        "A secret with this name exists already.",
        "Ein Geheimnis mit diesem Namen gibt es schon.",
    ),
    ("used in {places}", "verwendet in {places}"),
    ("scripts: {level}", "Skripte: {level}"),
    (
        "Delete the secret “{name}”? It cannot be brought back.",
        "Das Geheimnis „{name}“ löschen? Es lässt sich nicht zurückholen.",
    ),
    ("{count} more: narrow the search.", "{count} weitere: Grenze die Suche ein."),
    (
        "Presentation mode is on: values stay hidden.",
        "Der Präsentationsmodus ist an: Werte bleiben verborgen.",
    ),
    // The vault in the app (secrets_app.rs)
    ("The vault is locked.", "Der Tresor ist gesperrt."),
    ("The secret is deleted.", "Das Geheimnis ist gelöscht."),
    ("The secret is saved.", "Das Geheimnis ist gespeichert."),
    ("The password is changed.", "Das Passwort ist geändert."),
    (
        "The vault is created and unlocked.",
        "Der Tresor ist angelegt und entsperrt.",
    ),
    ("The vault is unlocked.", "Der Tresor ist entsperrt."),
    (
        "The vault locked itself after the idle time.",
        "Der Tresor hat sich nach der Leerlaufzeit gesperrt.",
    ),
    (
        "The vault locked itself because the screen locked.",
        "Der Tresor hat sich gesperrt, weil der Bildschirm gesperrt wurde.",
    ),
    (
        "This value is no text; it cannot be copied.",
        "Dieser Wert ist kein Text; er lässt sich nicht kopieren.",
    ),
    (
        "Copied. The clipboard history does not keep values of the vault.",
        "Kopiert. Der Zwischenablage-Verlauf behält keine Werte aus dem Tresor.",
    ),
    // The password filler (password.rs, password_app.rs)
    ("Vault: {name}", "Tresor: {name}"),
    (
        "The vault no longer holds this entry.",
        "Der Tresor enthält diesen Eintrag nicht mehr.",
    ),
    // The secret card and the palette (secret_card.rs, secrets_app.rs)
    ("Secret details…", "Secret-Details …"),
    ("Secret details", "Secret-Details"),
    ("Secret", "Geheimnis"),
    ("Where used", "Wo verwendet"),
    (
        "Unlock the vault first (Settings → Password manager → Vault).",
        "Entsperre zuerst den Tresor (Einstellungen → Passwortmanager → Tresor).",
    ),
    (
        "The vault holds no secrets yet.",
        "Der Tresor enthält noch keine Geheimnisse.",
    ),
    // Lock rules, notices, quick unlock, factors (session/)
    ("Lock when the screen locks", "Sperren, wenn der Bildschirm sperrt"),
    ("Lock after being idle", "Sperren nach Untätigkeit"),
    ("Lock when the machine goes to sleep", "Sperren beim Ruhezustand des Rechners"),
    ("Lock when Patina quits", "Sperren, wenn Patina beendet wird"),
    ("Unlock again after at most", "Spätestens neu entsperren nach"),
    ("Notice after an automatic lock", "Hinweis nach automatischem Sperren"),
    ("Pending accesses expire after", "Wartende Zugriffe verfallen nach"),
    ("Quick unlock", "Schnell entsperren"),
    ("Clear a copied secret after", "Kopiertes Geheimnis löschen nach"),
    (
        "Without this, the vault stays open behind a locked screen until the idle time ends. Turn it off only on a machine nobody else can reach.",
        "Ohne das bleibt der Tresor hinter einem gesperrten Bildschirm offen, bis die Untätigkeitszeit abläuft. Schalte es nur auf einem Rechner aus, an den niemand sonst kommt.",
    ),
    (
        "Quick unlock opens the vault without the password after the idle lock. Anyone at your unlocked session can use it until it expires.",
        "Schnell entsperren öffnet den Tresor nach dem Sperren wegen Untätigkeit ohne Passwort. Jeder an deiner entsperrten Sitzung kann es nutzen, bis es abläuft.",
    ),
    (
        "The vault locked itself because the machine went to sleep.",
        "Der Tresor hat sich gesperrt, weil der Rechner in den Ruhezustand ging.",
    ),
    (
        "The vault locked itself: the longest time unlocked was reached.",
        "Der Tresor hat sich gesperrt: Die längste Zeit im entsperrten Zustand ist erreicht.",
    ),
    ("idle time", "Untätigkeit"),
    ("screen lock", "Bildschirmsperre"),
    ("sleep", "Ruhezustand"),
    ("age limit", "Zeitgrenze"),
    (
        "The key file cannot be used: it must be a readable, non-empty file of at most 256 MiB.",
        "Die Schlüsseldatei ist nicht brauchbar: Sie muss eine lesbare, nicht leere Datei von höchstens 256 MiB sein.",
    ),
    ("There is no unlocked system keyring.", "Es gibt keinen entsperrten System-Schlüsselbund."),
    (
        "No usable TPM 2.0: it needs access to /dev/tpmrm0 (group tss) and the tpm2-tools package.",
        "Kein nutzbares TPM 2.0: Es braucht Zugriff auf /dev/tpmrm0 (Gruppe tss) und das Paket tpm2-tools.",
    ),
    ("There is no private runtime folder.", "Es gibt keinen privaten Laufzeitordner."),
    ("The vault was locked while it worked.", "Der Tresor wurde gesperrt, während er arbeitete."),
    (
        "The vault was locked while it worked, after the change was saved. Write the new recovery code down, then unlock the vault again.",
        "Der Tresor wurde gesperrt, während er arbeitete, nachdem die Änderung gespeichert war. Schreibe den neuen Wiederherstellungscode auf und entsperre den Tresor dann erneut.",
    ),
    (
        "The screen was locked meanwhile, after the vault was made. Write the recovery code down, then unlock the vault again.",
        "Der Bildschirm wurde zwischenzeitlich gesperrt, nachdem der Tresor angelegt war. Schreibe den Wiederherstellungscode auf und entsperre den Tresor dann erneut.",
    ),
    ("The change is saved.", "Die Änderung ist gespeichert."),
    ("The vault has a new key.", "Der Tresor hat einen neuen Schlüssel."),
    (
        "The password is changed and the vault has a new key.",
        "Das Passwort ist geändert und der Tresor hat einen neuen Schlüssel.",
    ),
    (
        "The lock is added and the vault has a new key.",
        "Das Schloss ist hinzugefügt und der Tresor hat einen neuen Schlüssel.",
    ),
    (
        "The lock is removed and the vault has a new key.",
        "Das Schloss ist entfernt und der Tresor hat einen neuen Schlüssel.",
    ),
    (
        "The vault has a new recovery code and a new key.",
        "Der Tresor hat einen neuen Wiederherstellungscode und einen neuen Schlüssel.",
    ),
    (
        "The change is saved, but the vault could not get a new key: {error} Until it gets one, a copy of the vault from before unlocks its entries with the old password, code or key. Use \"New cipher or new key\" once every key and key file is at hand.",
        "Die Änderung ist gespeichert, aber der Tresor konnte keinen neuen Schlüssel bekommen: {error} Bis er einen hat, öffnet eine Kopie des Tresors von vorher seine Einträge mit dem alten Passwort, Code oder Schlüssel. Nutze „Neue Verschlüsselung oder neuer Schlüssel“, sobald jeder Schlüssel und jede Schlüsseldatei zur Hand ist.",
    ),
    (
        "The vault has a new key, but the copy of the old vault next to it (the file ending in .prev) could not be removed. It still opens with the old password: delete it yourself.",
        "Der Tresor hat einen neuen Schlüssel, aber die Kopie des alten Tresors daneben (die Datei mit der Endung .prev) konnte nicht entfernt werden. Sie öffnet sich noch mit dem alten Passwort: Lösche sie selbst.",
    ),
    (
        "The vault has a new key, but the keys of the KeePass files could not be moved to it and were removed. Unlock those files by hand and switch on \"Unlock with the vault\" again.",
        "Der Tresor hat einen neuen Schlüssel, aber die Schlüssel der KeePass-Dateien konnten nicht darauf umgestellt werden und wurden entfernt. Entsperre diese Dateien von Hand und schalte „Mit dem Tresor entsperren“ erneut ein.",
    ),
    ("The backup is written: {name}", "Die Sicherung ist geschrieben: {name}"),
    (
        "The password is changed. {count} lock(s) without their key were removed.",
        "Das Passwort ist geändert. {count} Schloss/Schlösser ohne ihren Schlüssel wurden entfernt.",
    ),
    (
        "The vault has a new key. {count} lock(s) without their key were removed.",
        "Der Tresor hat einen neuen Schlüssel. {count} Schloss/Schlösser ohne ihren Schlüssel wurden entfernt.",
    ),
    (
        "The vault of the earlier version is taken over.",
        "Der Tresor der früheren Version ist übernommen.",
    ),
    (
        "Copied. It could not be set to leave the clipboard by itself: clear the clipboard yourself.",
        "Kopiert. Es konnte nicht so eingestellt werden, dass es von selbst aus der Zwischenablage verschwindet: Leere die Zwischenablage selbst.",
    ),
    (
        "Copied. It leaves the clipboard after {seconds} s if it is still there.",
        "Kopiert. Nach {seconds} s verschwindet es aus der Zwischenablage, wenn es noch dort steht.",
    ),
    (
        "The copied secret was removed from the clipboard.",
        "Das kopierte Geheimnis wurde aus der Zwischenablage entfernt.",
    ),
    ("The length is outside the allowed range.", "Die Länge liegt außerhalb des erlaubten Bereichs."),
    ("Choose at least one kind of character.", "Wähle mindestens eine Zeichenart."),
];
