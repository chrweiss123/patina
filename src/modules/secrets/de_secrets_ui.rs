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
    ("1 secret", "1 Geheimnis"),
    ("{count} secrets", "{count} Geheimnisse"),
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
    ("Search names, users, places", "Namen, Benutzer, Orte suchen"),
    (
        "No secrets yet. “New secret” adds one.",
        "Noch keine Geheimnisse. „Neues Geheimnis“ legt eins an.",
    ),
    (
        "No secret matches the search.",
        "Kein Geheimnis passt zur Suche.",
    ),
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
        "Unlock the vault first (Settings → Secrets).",
        "Entsperre zuerst den Tresor (Einstellungen → Geheimnisse).",
    ),
    (
        "The vault holds no secrets yet.",
        "Der Tresor enthält noch keine Geheimnisse.",
    ),
];
