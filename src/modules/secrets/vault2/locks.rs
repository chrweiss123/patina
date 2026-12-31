// SPDX-License-Identifier: GPL-3.0-or-later
//! Locks: the ways the vault key is kept. Each lock holds its own copy of the vault key, sealed
//! (see `aead.rs`) under a key of its own (the "lock key"):
//!
//! * password lock: Argon2id of the password, then HKDF-SHA-512 over that and, if the lock has
//!   one, the secret of a second factor (so each of the two alone gives nothing);
//! * recovery lock: HKDF-SHA-512 over the 256-bit recovery code.
//!
//! The header of a lock (its id, label, parameters, factor) is authenticated by being part of
//! the associated data of its seal, together with the preamble of the vault.

use zeroize::Zeroizing;

use super::super::vault::{LockedBytes, Password};
use super::aead::{self, Cipher, Context};
use super::crypto::{hkdf_sha512, KEY_LEN};
use super::format::{FactorRef, Id, Preamble, SlotHeader, SlotKind};
use super::kdf::{self, Policy};
use super::recovery::RecoveryCode;
use super::Error;

const KEK_PREFIX: &[u8] = b"patina vault v2 lock key\0";

/// Why a second factor gave no secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorError {
    /// Not there (the key is not plugged in).
    Unavailable,
    /// The user refused or did not touch.
    Refused,
    /// Anything else (a wrong PIN, a device error).
    Failed,
}

/// The 32-byte secret of a second factor (for a FIDO2 key: its `hmac-secret` output), in
/// locked memory.
pub struct FactorSecret(pub LockedBytes);

impl FactorSecret {
    pub fn new(bytes: &[u8; KEY_LEN]) -> FactorSecret {
        FactorSecret(LockedBytes::from_slice(bytes))
    }
}

impl std::fmt::Debug for FactorSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FactorSecret(<hidden>)")
    }
}

/// A second factor to add to a vault: its public description and its secret. Made by the
/// code that talks to the device (enrolling a FIDO2 key gives both).
pub struct NewFactor {
    pub reference: FactorRef,
    pub secret: FactorSecret,
}

/// Where the secrets of second factors come from when a lock needs one. Implemented by the
/// device code (the FIDO2 part); [`NoFactors`] for vaults without one, and tests use fakes.
pub trait FactorSource {
    /// The secret of `factor`, asking the device (touch, PIN) if need be. Blocking.
    fn secret(&self, factor: &FactorRef) -> Result<FactorSecret, FactorError>;
}

/// No second factor is available.
pub struct NoFactors;

impl FactorSource for NoFactors {
    fn secret(&self, _: &FactorRef) -> Result<FactorSecret, FactorError> {
        Err(FactorError::Unavailable)
    }
}

fn lock_key(parts: &[&[u8]], purpose: &[u8], vault_id: &Id, id: &Id) -> LockedBytes {
    let mut ikm = LockedBytes::zeroed(parts.iter().map(|part| part.len()).sum());
    let mut at = 0;
    for part in parts {
        ikm.as_mut_slice()[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    let mut key = LockedBytes::zeroed(KEY_LEN);
    // The purpose is followed by a zero byte, so "password" is never a prefix of another purpose.
    hkdf_sha512(
        id,
        ikm.as_slice(),
        &[KEK_PREFIX, purpose, b"\0", vault_id, id],
        key.as_mut_slice(),
    );
    key
}

/// The lock key of a password (its Argon2id output) and the factor's secret, if any.
pub fn password_key(
    argon: &LockedBytes,
    factor: Option<&FactorSecret>,
    vault_id: &Id,
    id: &Id,
) -> LockedBytes {
    match factor {
        None => lock_key(&[argon.as_slice()], b"password", vault_id, id),
        Some(factor) => lock_key(
            &[argon.as_slice(), factor.0.as_slice()],
            b"password+factor",
            vault_id,
            id,
        ),
    }
}

/// The lock key of a recovery code.
pub fn recovery_key(code: &RecoveryCode, vault_id: &Id, id: &Id) -> LockedBytes {
    lock_key(&[code.bytes()], b"recovery", vault_id, id)
}

fn aad(preamble: &Preamble, header: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + 40);
    aad.extend_from_slice(&preamble.encode());
    aad.extend_from_slice(header);
    aad.extend_from_slice(b"lock");
    aad
}

/// Seals the vault key under a lock key.
pub fn wrap(
    preamble: &Preamble,
    header: &SlotHeader,
    key: &LockedBytes,
    vk: &LockedBytes,
) -> Result<Vec<u8>, Error> {
    let aad = aad(preamble, &header.encode());
    let ctx = Context {
        vault_id: &preamble.vault_id,
        id: &header.id,
        aad: &aad,
    };
    aead::seal(preamble.cipher, key.as_slice(), &ctx, vk.as_slice())
}

/// Opens a sealed vault key; [`Error::Unlock`] for a wrong key or any change.
pub fn unwrap(
    preamble: &Preamble,
    header_bytes: &[u8],
    id: &Id,
    key: &LockedBytes,
    sealed: &[u8],
) -> Result<LockedBytes, Error> {
    let aad = aad(preamble, header_bytes);
    let ctx = Context {
        vault_id: &preamble.vault_id,
        id,
        aad: &aad,
    };
    let plain: Zeroizing<Vec<u8>> = aead::open(preamble.cipher, key.as_slice(), &ctx, sealed)?;
    if plain.len() != KEY_LEN {
        return Err(Error::Unlock);
    }
    Ok(LockedBytes::from_slice(&plain))
}

/// A fresh password lock for `header` (its kind must be `Password`).
pub fn new_password_slot(
    preamble: &Preamble,
    header: &SlotHeader,
    argon: &LockedBytes,
    factor: Option<&FactorSecret>,
    vk: &LockedBytes,
) -> Result<Vec<u8>, Error> {
    let key = password_key(argon, factor, &preamble.vault_id, &header.id);
    wrap(preamble, header, &key, vk)
}

/// The Argon2id output for a password lock's parameters, checked against `policy`.
pub fn argon_for(
    password: &Password,
    kind: &SlotKind,
    policy: &Policy,
) -> Result<LockedBytes, Error> {
    match kind {
        SlotKind::Password {
            kdf: params, salt, ..
        } => kdf::derive(password, salt, *params, policy),
        SlotKind::Recovery => Err(Error::Unlock),
    }
}

/// The factor a header names.
pub fn factor_of(kind: &SlotKind) -> Option<&FactorRef> {
    match kind {
        SlotKind::Password { factor, .. } => factor.as_ref(),
        SlotKind::Recovery => None,
    }
}
