// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the end-to-end trust anchor of relay sharing: bindings, confirmed
//! devices, untrusted keys). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("paired device “{name}”", "gekoppeltes Gerät „{name}“"),
    ("confirmed by {who}", "bestätigt von {who}"),
    ("not confirmed", "nicht bestätigt"),
    (
        "This device is not confirmed end to end: pair with it (Remote access → Devices, with the 8-digit comparison) or ask a member who did to confirm it.",
        "Dieses Gerät ist nicht Ende-zu-Ende bestätigt: Kopple es (Fernzugriff → Geräte, mit dem 8-stelligen Vergleich) oder bitte ein Mitglied, das es gekoppelt hat, es zu bestätigen.",
    ),
    (
        "The folder's current key comes from a device nobody here confirmed: it is not used. Somebody who manages the folder has to renew its key.",
        "Der aktuelle Schlüssel des Ordners stammt von einem Gerät, das hier niemand bestätigt hat: Er wird nicht verwendet. Jemand, der den Ordner verwaltet, muss seinen Schlüssel erneuern.",
    ),
    ("Key from an unconfirmed device", "Schlüssel von einem unbestätigten Gerät"),
    (
        "The device was confirmed and got the folder key.",
        "Das Gerät wurde bestätigt und hat den Ordnerschlüssel erhalten.",
    ),
    ("bound itself to its paired device", "hat sich an sein gekoppeltes Gerät gebunden"),
    ("confirmed the device {who}", "hat das Gerät {who} bestätigt"),
    (
        "withdrew its confirmation of the device {who}",
        "hat seine Bestätigung des Geräts {who} zurückgezogen",
    ),
    (
        "New device with access: {who} ({trust})",
        "Neues Gerät mit Zugriff: {who} ({trust})",
    ),
    ("Confirm device", "Gerät bestätigen"),
    // The pages (`trust_page.rs`).
    ("unnamed device", "Gerät ohne Namen"),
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
        "Confirm only if it matches. Patina then hands this device the keys of this folder and of its subfolders that it may read and you manage, and other members see that you confirmed it.",
        "Bestätige nur, wenn er übereinstimmt. Patina gibt diesem Gerät dann die Schlüssel dieses Ordners und seiner Unterordner, die es lesen darf und du verwaltest, und andere Mitglieder sehen, dass du es bestätigt hast.",
    ),
    (
        "It gets no folder key from this device. Pair with it first (Remote access → Devices, 8-digit comparison), or ask a member who did to confirm it.",
        "Es bekommt von diesem Gerät keinen Ordnerschlüssel. Kopple es zuerst (Fernzugriff → Geräte, 8-stelliger Vergleich) oder bitte ein Mitglied, das es gekoppelt hat, es zu bestätigen.",
    ),
    (
        "Confirm it to hand it the folder key. Keys never go out on their own.",
        "Bestätige es, um ihm den Ordnerschlüssel zu geben. Schlüssel gehen nie von selbst hinaus.",
    ),
    (
        "Only a member who manages this folder and holds its key can hand it the key.",
        "Nur ein Mitglied, das diesen Ordner verwaltet und seinen Schlüssel hat, kann ihm den Schlüssel geben.",
    ),
];
