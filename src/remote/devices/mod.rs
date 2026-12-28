// SPDX-License-Identifier: GPL-3.0-or-later
//! Paired devices: this device's identity, pairing, trust levels and rights, the target-side
//! decision about incoming connections, the device management page and the evidence of it.
//!
//! - [`keys`]: the secrets in the system keyring (identity seeds, pair secrets), never in files.
//! - [`book`]: `devices.toml`, the paired devices and this device's public identity.
//! - [`pairing`]: showing or entering a code, comparing the digits ([`pairing::Rendezvous`] is
//!   the connection layer's part).
//! - [`access`]: the [`access::Registry`] – the decision for incoming handshakes
//!   ([`access::AccessGate`]), running connections and their rights, blocking and expiry
//!   ([`access::ConnectionControl`] is what the connection layer and the sharing implement).
//! - [`brake`]: repeated failed attempts are slowed down, in bounded memory.
//! - [`policy`]: the `[remote]` keys of the system policy about devices.
//! - [`fido`]: the optional security key touch before a connection with a device (`hid`: USB).
//! - [`evidence`]: every pairing, connection and rights change in the evidence log.
//! - [`page`], [`confirm`], [`qr`]: the settings page "Remote access", the confirmation card,
//!   the QR code; [`app`]: all of it in the running application.

// The connection layer (relay client, direct path, session service) and the live sharing call
// the registry; until they are wired in, only the tests and the page use all of it.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "the interface of the connection layer and the sharing"
    )
)]
pub mod access;
// The application side (not in the fuzz crate, which has no `App`).
#[cfg(not(fuzzing))]
pub mod app;
pub mod book;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "used through the access gate of the connection layer"
    )
)]
pub mod brake;
#[cfg(not(fuzzing))]
pub mod confirm;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "connections are logged through the access gate")
)]
pub mod evidence;
pub mod fido;
// USB access to security keys (not in the fuzz crate); the tests use software keys.
#[cfg(not(fuzzing))]
#[cfg_attr(test, allow(dead_code, reason = "the tests use software keys"))]
mod hid;
pub mod keys;
pub mod page;
pub mod pairing;
pub mod policy;
pub mod qr;
