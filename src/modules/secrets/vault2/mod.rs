// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina Secrets, vault format 2: the vault of Patina 3.1. The description of the format, the
//! key hierarchy and the API for the code that uses it is docs/vault-format.md; this file lists
//! the parts and holds the error type.
//!
//! * `crypto.rs`: HKDF-SHA-512, HMAC-SHA-512, random bytes;
//! * `aead.rs`: the three ciphers, always with a key commitment (sealed blobs);
//! * `kdf.rs`: Argon2id, presets, floors, calibration;
//! * `format.rs`: the bytes of the file, parsed without a key (the fuzz target's entry);
//! * `entry.rs`, `image.rs`: the plaintext of an entry; building and opening whole files;
//! * `locks.rs`, `recovery.rs`: the ways the vault key is kept; the recovery code;
//! * `counter.rs`: the rollback counter (OS keyring); `harden.rs`: no core dumps;
//! * `vault.rs`, `store.rs`, `backup.rs`, `legacy.rs`: the vault (files), backups, the import of
//!   the version 1 vault.

#![allow(
    dead_code,
    reason = "API for the pages of the UI stage: restoring a backup, the presets and the timing of the key derivation, reading a typed recovery code, the status of the Protection page"
)]

pub mod aead;
#[cfg(not(fuzzing))]
mod backup;
pub mod counter;
pub mod crypto;
pub mod de;
pub mod entry;
pub mod format;
#[cfg(not(fuzzing))]
mod harden;
pub mod image;
#[cfg(test)]
mod kat;
#[cfg(test)]
mod kat_data;
pub mod kdf;
#[cfg(not(fuzzing))]
mod legacy;
pub mod locks;
pub mod recovery;
#[cfg(not(fuzzing))]
mod store;
#[cfg(test)]
mod tests;
#[cfg(not(fuzzing))]
mod vault;

use std::fmt;
use std::io;

pub use aead::Cipher;
#[allow(unused_imports, reason = "for the pages of the UI stage")]
#[cfg(not(fuzzing))]
pub use backup::{BackupLocks, RestoreOptions};
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
pub use counter::{CounterError, CounterStore, Mark, MemoryCounters};
pub use format::{FactorKind, FactorRef, Id};
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
#[cfg(not(fuzzing))]
pub use harden::Hardening;
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
pub use kdf::{calibrate, lanes_here, KdfParams, Policy, Preset};
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
#[cfg(not(fuzzing))]
pub use legacy::{inspect_legacy, migrate_legacy, LegacyInfo, Migrated};
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
pub use locks::{FactorError, FactorSecret, FactorSource, NewFactor, NoFactors};
pub use recovery::RecoveryCode;
#[cfg(all(test, not(fuzzing)))]
pub use vault::test_env;
#[allow(unused_imports, reason = "for the pages of the UI stage and the tests")]
#[cfg(not(fuzzing))]
pub use vault::{
    default_path, ChangeOptions, Credential, Env, KeyringState, LockInfo, LockType, MemoryLock,
    OpenOptions, Phase, Progress, RekeyReport, Status, Vault,
};

pub(crate) use super::vault::MAX_ENTRIES;

/// The shortest password.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// The parser of the file and the opening of its entries for the fuzz target `vault2`.
#[cfg(fuzzing)]
pub mod fuzzing {
    pub use super::super::vault::fuzzing::LockedBytes;
    pub use super::entry::{decode, encode};
    pub use super::format::{self, parse, MAX_RECORD_PLAINTEXT};
    pub use super::image::open_records;
    pub use super::kdf::{KdfParams, Policy};
}

/// Why an operation failed. Texts name no secret, no value and no password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NoVault,
    Exists,
    /// Wrong password, code or factor, or the file was changed: never told apart.
    Unlock,
    /// Not a vault file of this format.
    Format,
    TooLarge,
    /// A file that is cut off, padded or ill-formed.
    Corrupt,
    /// Key derivation parameters outside the floor and the ceiling.
    Params,
    /// A lock with weaker parameters than the vault has had (without the user's say-so).
    Downgrade,
    /// The file is older than the counter in the keyring.
    Rollback {
        file: u64,
        keyring: u64,
    },
    /// Not enough memory for the key derivation.
    Memory {
        needed_mib: u32,
        available_mib: Option<u32>,
    },
    Random,
    /// A cipher refused its input (never reached with checked sizes).
    Crypto,
    PasswordTooShort,
    RecoveryCode,
    Name(super::vault::NameError),
    NameTaken,
    Entry(super::vault::EntryError),
    /// Too many entries, or too large together.
    Full,
    Io(io::ErrorKind),
    /// The file changed since this vault read or wrote it (another Patina): nothing was written.
    ChangedElsewhere,
    Factor(FactorError),
    /// A lock of this id does not exist.
    NoSuchLock,
    /// The last lock, or the last password lock, cannot be removed.
    LastLock,
    /// More locks than the format holds.
    TooManyLocks,
    /// This needs the password (the vault was opened with the recovery code).
    PasswordNeeded,
    /// Locks whose factor was not available (they would be lost): ids.
    FactorsUnavailable(Vec<Id>),
    /// A backup or import that fails its checks.
    BackupInvalid,
    NotLegacy,
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err.kind())
    }
}

impl From<FactorError> for Error {
    fn from(err: FactorError) -> Self {
        Error::Factor(err)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::tr;
        let text = match self {
            Error::NoVault => tr("There is no vault yet."),
            Error::Exists => tr("A vault exists already."),
            Error::Unlock => tr(
                "The vault did not open: wrong password, recovery code or security key, or the vault file was changed.",
            ),
            Error::Format => tr("This is not a vault file this version of Patina can read."),
            Error::TooLarge => tr("The vault file is too large."),
            Error::Corrupt => tr("The vault file is damaged."),
            Error::Params => tr(
                "The key derivation settings are outside the allowed range (at least 64 MiB and 3 passes, at most 4 GiB and 16 passes).",
            ),
            Error::Downgrade => tr(
                "These settings are weaker than the vault has had. Confirm to lower the protection on purpose.",
            ),
            Error::Rollback { .. } => tr(
                "The vault file is older than the last one this computer saw. Someone may have put an old copy in its place. Open it only if you restored it on purpose.",
            ),
            Error::Memory { needed_mib, available_mib } => {
                return match available_mib {
                    Some(available) => write!(
                        f,
                        "{} ({needed_mib} MiB / {available} MiB)",
                        tr("Not enough free memory for this key derivation setting")
                    ),
                    None => write!(
                        f,
                        "{} ({needed_mib} MiB)",
                        tr("Not enough free memory for this key derivation setting")
                    ),
                };
            }
            Error::Random => tr("The system could not give random numbers."),
            Error::Crypto => tr("The encryption failed."),
            Error::PasswordTooShort => tr("The vault password needs at least 8 characters."),
            Error::RecoveryCode => tr("The recovery code is not valid. Check it for typing mistakes."),
            Error::Name(err) => return err.fmt(f),
            Error::NameTaken => tr("A secret with this name in another case exists already."),
            Error::Entry(err) => return err.fmt(f),
            Error::Full => tr("The vault is full (4096 entries or 16 MiB)."),
            Error::Io(kind) => {
                return write!(f, "{} ({kind})", tr("The vault file could not be read or written"))
            }
            Error::ChangedElsewhere => tr(
                "The vault file was changed elsewhere meanwhile; nothing was saved. Lock the vault and unlock it again.",
            ),
            Error::Factor(_) => tr("The second factor (security key) did not answer."),
            Error::NoSuchLock => tr("There is no such lock."),
            Error::LastLock => tr("The last way into the vault cannot be removed."),
            Error::TooManyLocks => tr("The vault holds at most 16 locks."),
            Error::PasswordNeeded => tr("Enter the vault password for this."),
            Error::FactorsUnavailable(_) => tr(
                "Some security keys are not available; their locks would be lost.",
            ),
            Error::BackupInvalid => tr("This file is not a valid, intact vault backup."),
            Error::NotLegacy => tr("This is not a vault of the version before 3.1."),
        };
        f.write_str(text)
    }
}
