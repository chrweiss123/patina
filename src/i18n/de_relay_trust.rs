// SPDX-License-Identifier: GPL-3.0-or-later
//! German translations (the end-to-end trust anchor of relay sharing: bindings, confirmed
//! devices, untrusted keys). Key = English text exactly as passed to `tr()`.

pub const ENTRIES: &[(&str, &str)] = &[
    ("this device", "dieses Gerät"),
    ("paired device “{name}”", "gekoppeltes Gerät „{name}“"),
    ("confirmed by {who}", "bestätigt von {who}"),
    ("not confirmed", "nicht bestätigt"),
    (
        "This device is not confirmed end to end: pair with it (Remote access → Devices, with the 8-digit comparison) or ask a member who did to confirm it.",
        "Dieses Gerät ist nicht Ende-zu-Ende bestätigt: Koppeln Sie es (Fernzugriff → Geräte, mit dem 8-stelligen Vergleich) oder bitten Sie ein Mitglied, das es gekoppelt hat, es zu bestätigen.",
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
        "New device with access: {who} ({trust})",
        "Neues Gerät mit Zugriff: {who} ({trust})",
    ),
    ("Confirm device", "Gerät bestätigen"),
];
