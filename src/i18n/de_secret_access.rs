// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (Patina Secrets for scripts: the approval card). Key = English text
//! exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    // The approval card (secret_access/card.rs, secret_access/app.rs)
    (
        "A program asks for a secret",
        "Ein Programm fragt nach einem Geheimnis",
    ),
    (
        "A program asks for {count} secrets",
        "Ein Programm fragt nach {count} Geheimnissen",
    ),
    (
        "The vault is locked: unlock it to answer. Denied in {seconds} s.",
        "Der Tresor ist gesperrt: Entsperre ihn, um zu antworten. Abgelehnt in {seconds} s.",
    ),
    (
        "The screen was locked meanwhile: unlock the vault again.",
        "Der Bildschirm wurde inzwischen gesperrt: entsperre den Tresor noch einmal.",
    ),
    (
        "Touch your security key now.",
        "Berühre jetzt deinen Sicherheitsschlüssel.",
    ),
    (
        "The details come from the system and can be faked by the program: allow only what you expect. Denied in {seconds} s.",
        "Die Angaben kommen vom System und können vom Programm vorgetäuscht sein: Erlaube nur, was du erwartest. Abgelehnt in {seconds} s.",
    ),
    (
        "After “Allow once”, touch your security key.",
        "Berühre nach „Einmal erlauben“ deinen Sicherheitsschlüssel.",
    ),
    ("Vault password", "Tresorpasswort"),
    (
        "Unlocking … (touch your security key if it blinks)",
        "Wird entsperrt … (berühre deinen Sicherheitsschlüssel, wenn er blinkt)",
    ),
    (
        "{count} more requests are waiting.",
        "{count} weitere Anfragen warten.",
    ),
    ("Allow once", "Einmal erlauben"),
    ("Program: {value}", "Programm: {value}"),
    ("Command: {value}", "Befehl: {value}"),
    ("Started by: {value}", "Gestartet von: {value}"),
    ("Folder: {value}", "Ordner: {value}"),
    ("process", "Prozess"),
];
