// SPDX-License-Identifier: GPL-3.0-or-later
//! Second factors of the vault: a FIDO2 security key (`hmac-secret`) and a key file. Either is
//! mixed into the password lock's key (`vault2/locks.rs`), so the password and the factor are
//! both needed.
//!
//! **Security key.** The device work is `vault/fido.rs`: the libfido2 command line tools, which
//! are already used for "confirm + touch", with every assertion checked here (relying party,
//! user presence, signature). No second CTAP2 stack was added. Enrolling makes a non-resident
//! ES256 credential with `hmac-secret` and a random 32-byte salt per lock; the lock's descriptor
//! holds the credential id, its public key and the salt (nothing secret: the key's answer to
//! the salt is the secret, and it needs a touch). Each key has a lock of its own, so a second
//! key is a spare: [`needs_spare_key`] says when the page should recommend one.
//!
//! **Key file.** Any file. The secret is HKDF-SHA-512 over the SHA-512 of its contents with a
//! random per-lock salt. The descriptor holds that salt only: no hash or id of the file is
//! stored, because it would let anyone with the vault file test guesses of the key file without
//! the password. The path is never stored; the page asks for the file at every unlock. Nothing
//! of the file is ever printed or logged.

use std::io::Read;
use std::path::{Path, PathBuf};

use aws_lc_rs::digest::{Context, SHA512};
use zeroize::Zeroizing;

use super::super::vault::{Credential, Fido2, FidoError, Password};
use super::super::vault2::crypto::{hkdf_sha512, random};
use super::super::vault2::{
    FactorError, FactorKind, FactorRef, FactorSecret, FactorSource, NewFactor,
};

const VERSION: u8 = 1;
const SALT_LEN: usize = 32;
const PUBLIC_LEN: usize = 65;
/// Longest credential id kept (a lock's descriptor holds at most 1100 bytes; keys give 64 to 128).
const ID_MAX: usize = 900;
/// Largest key file read (a larger one is refused, not cut: the same file must always give the
/// same secret).
pub const MAX_KEY_FILE: u64 = 256 << 20;
const KEY_FILE_INFO: &[u8] = b"patina vault v2 key file\0";

/// The descriptor of a FIDO2 factor, as it is stored in a lock's header.
#[derive(Clone, PartialEq, Eq)]
pub struct Fido2Descriptor {
    pub credential: Credential,
    pub salt: [u8; SALT_LEN],
}

impl std::fmt::Debug for Fido2Descriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fido2Descriptor(..)")
    }
}

impl Fido2Descriptor {
    /// `version | u16 id length | id | [65] public key | [32] salt`.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + self.credential.id.len() + PUBLIC_LEN + SALT_LEN);
        out.push(VERSION);
        out.extend_from_slice(&(self.credential.id.len() as u16).to_be_bytes());
        out.extend_from_slice(&self.credential.id);
        out.extend_from_slice(&self.credential.public);
        out.extend_from_slice(&self.salt);
        out
    }

    /// Strict: one encoding only, nothing after it, the id within the limit, an uncompressed
    /// P-256 point.
    pub fn decode(bytes: &[u8]) -> Option<Fido2Descriptor> {
        let (&version, rest) = bytes.split_first()?;
        if version != VERSION || rest.len() < 2 {
            return None;
        }
        let len = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
        let rest = &rest[2..];
        if len == 0 || len > ID_MAX {
            return None;
        }
        if rest.len() != len + PUBLIC_LEN + SALT_LEN {
            return None;
        }
        let (id, rest) = rest.split_at(len);
        let (public, salt) = rest.split_at(PUBLIC_LEN);
        if public[0] != 0x04 {
            return None;
        }
        Some(Fido2Descriptor {
            credential: Credential {
                id: id.to_vec(),
                public: public.try_into().ok()?,
            },
            salt: salt.try_into().ok()?,
        })
    }

    pub fn reference(&self) -> FactorRef {
        FactorRef {
            kind: FactorKind::Fido2HmacSecret,
            descriptor: self.encode(),
        }
    }
}

/// Why a factor could not be set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnrollError {
    Fido(FidoError),
    /// The key file cannot be read, is empty, too large or not a regular file.
    KeyFile,
    Random,
}

impl std::fmt::Display for EnrollError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::i18n::tr;
        match self {
            EnrollError::Fido(err) => err.fmt(f),
            EnrollError::KeyFile => f.write_str(tr(
                "The key file cannot be used: it must be a readable, non-empty file of at most 256 MiB.",
            )),
            EnrollError::Random => f.write_str(tr("The system could not give random numbers.")),
        }
    }
}

/// Makes a credential on the one plugged-in key (a touch, the PIN if it has one), asks it once
/// for its secret (a second touch) and gives both as a new factor for a lock.
pub fn enroll_security_key(
    fido: &dyn Fido2,
    pin: Option<&Password>,
) -> Result<NewFactor, EnrollError> {
    let credential = fido.make_credential(pin).map_err(EnrollError::Fido)?;
    let salt: [u8; SALT_LEN] = random().map_err(|_| EnrollError::Random)?;
    let answer = fido
        .hmac_secret(&credential, &salt)
        .map_err(EnrollError::Fido)?;
    let secret: [u8; 32] = answer
        .as_slice()
        .try_into()
        .map_err(|_| EnrollError::Fido(FidoError::Invalid))?;
    if credential.id.is_empty() || credential.id.len() > ID_MAX {
        return Err(EnrollError::Fido(FidoError::Invalid));
    }
    let descriptor = Fido2Descriptor { credential, salt };
    let secret = Zeroizing::new(secret);
    Ok(NewFactor {
        reference: descriptor.reference(),
        secret: FactorSecret::new(&secret),
    })
}

/// Whether the page should recommend a spare key: the vault has a security key lock but fewer
/// than two. (A lost only key with the password lost is the end of the vault; the recovery code
/// is the other way in.)
#[cfg(test)]
pub fn needs_spare_key(locks: &[super::super::vault2::LockInfo]) -> bool {
    use super::super::vault2::LockType;
    let keys = locks
        .iter()
        .filter(|lock| lock.kind == LockType::PasswordWithFactor(FactorKind::Fido2HmacSecret))
        .count();
    keys == 1
}

fn key_file_secret(path: &Path, salt: &[u8; SALT_LEN]) -> Result<FactorSecret, EnrollError> {
    use std::os::unix::fs::OpenOptionsExt;
    // Not blocking: opening a FIFO would wait for a writer before the check below.
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| EnrollError::KeyFile)?;
    let meta = file.metadata().map_err(|_| EnrollError::KeyFile)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_KEY_FILE {
        return Err(EnrollError::KeyFile);
    }
    let mut hash = Context::new(&SHA512);
    let mut buf = Zeroizing::new(vec![0u8; 64 * 1024]);
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|_| EnrollError::KeyFile)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_KEY_FILE {
            return Err(EnrollError::KeyFile);
        }
        hash.update(&buf[..n]);
    }
    if total == 0 {
        return Err(EnrollError::KeyFile);
    }
    let digest = hash.finish();
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf_sha512(salt, digest.as_ref(), &[KEY_FILE_INFO], &mut *out);
    Ok(FactorSecret::new(&out))
}

/// A key file as a new factor for a lock (a fresh salt).
pub fn enroll_key_file(path: &Path) -> Result<NewFactor, EnrollError> {
    let salt: [u8; SALT_LEN] = random().map_err(|_| EnrollError::Random)?;
    let secret = key_file_secret(path, &salt)?;
    let mut descriptor = vec![VERSION];
    descriptor.extend_from_slice(&salt);
    Ok(NewFactor {
        reference: FactorRef {
            kind: FactorKind::KeyFile,
            descriptor,
        },
        secret,
    })
}

fn key_file_salt(descriptor: &[u8]) -> Option<[u8; SALT_LEN]> {
    match descriptor.split_first() {
        Some((&VERSION, salt)) => salt.try_into().ok(),
        _ => None,
    }
}

/// The factors available at an unlock: the security keys (any plugged in) and, if the user
/// chose one, a key file.
pub struct Factors<'a> {
    pub fido: &'a dyn Fido2,
    pub key_file: Option<PathBuf>,
}

impl FactorSource for Factors<'_> {
    fn secret(&self, factor: &FactorRef) -> Result<FactorSecret, FactorError> {
        match factor.kind {
            FactorKind::Fido2HmacSecret => {
                let descriptor =
                    Fido2Descriptor::decode(&factor.descriptor).ok_or(FactorError::Failed)?;
                let answer = self
                    .fido
                    .hmac_secret(&descriptor.credential, &descriptor.salt)
                    .map_err(|err| match err {
                        FidoError::NoKey | FidoError::ToolsMissing => FactorError::Unavailable,
                        FidoError::NotConfirmed => FactorError::Refused,
                        _ => FactorError::Failed,
                    })?;
                let secret: [u8; 32] = answer
                    .as_slice()
                    .try_into()
                    .map_err(|_| FactorError::Failed)?;
                Ok(FactorSecret::new(&Zeroizing::new(secret)))
            }
            FactorKind::KeyFile => {
                let path = self.key_file.as_ref().ok_or(FactorError::Unavailable)?;
                let salt = key_file_salt(&factor.descriptor).ok_or(FactorError::Failed)?;
                key_file_secret(path, &salt).map_err(|_| FactorError::Failed)
            }
        }
    }
}

/// The security key credential of a descriptor (for the "confirm + touch" level).
pub fn credential_of(factor: &FactorRef) -> Option<Credential> {
    (factor.kind == FactorKind::Fido2HmacSecret)
        .then(|| Fido2Descriptor::decode(&factor.descriptor))
        .flatten()
        .map(|descriptor| descriptor.credential)
}
