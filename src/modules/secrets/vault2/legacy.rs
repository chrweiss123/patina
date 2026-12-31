// SPDX-License-Identifier: GPL-3.0-or-later
//! The import of the vault of Patina 3.0 (format version 1, `secrets/vault`) into the vault
//! format 2. The application asks the user first (`inspect_legacy` says what is there);
//! `migrate_legacy` then
//!
//! 1. keeps a copy of the old file next to it, mode 600, named `<file>.vor-3.1` (never
//!    overwritten; a different earlier copy gets a number behind it);
//! 2. opens the old vault with its password (and security key) without writing to it;
//! 3. makes the new vault at another path, with the same entries (times kept);
//! 4. reads the new file back from the disk and compares every entry with the old one.
//!
//! Only after all of it succeeded does the call return the new vault, and the caller may switch
//! over. A failure removes the new file and leaves the old vault as it was. The old file is
//! never deleted.

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::super::session::factors::Fido2Descriptor;
use super::super::vault::{self, Fido2, Password};
use super::aead::Cipher;
use super::format::FactorRef;
use super::kdf::KdfParams;
use super::locks::{FactorError, FactorSecret, FactorSource, NewFactor, NoFactors};
use super::store;
use super::vault::{open_bytes, same_entries, suffixed, Credential, Env, Progress, Vault};
use super::{Error, RecoveryCode};

/// What the old vault file says without opening it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyInfo {
    pub size: u64,
    /// The old Argon2id parameters (the new vault gets stronger ones).
    pub memory_kib: u32,
    pub passes: u32,
    /// Whether the old vault needs a security key (the import then needs it too).
    pub security_key: bool,
}

/// Looks at the file at `path`: [`Error::NotLegacy`] if it is no vault of version 1.
pub fn inspect_legacy(path: &Path) -> Result<LegacyInfo, Error> {
    let file = store::read_file(path)?;
    let header = vault::legacy_header(&file).ok_or(Error::NotLegacy)?;
    Ok(LegacyInfo {
        size: file.len() as u64,
        memory_kib: header.kdf.m_kib,
        passes: header.kdf.t,
        security_key: header.security_key,
    })
}

/// The result of an import.
pub struct Migrated {
    pub vault: Vault,
    pub recovery_code: RecoveryCode,
    /// The copy of the old file.
    pub backup: PathBuf,
}

fn free_backup_name(old: &Path, bytes: &[u8]) -> Result<(PathBuf, bool), Error> {
    for n in 0..100 {
        let suffix = if n == 0 {
            ".vor-3.1".to_owned()
        } else {
            format!(".vor-3.1.{n}")
        };
        let path = suffixed(old, &suffix);
        match store::read_file(&path) {
            Err(Error::NoVault) => return Ok((path, false)),
            // The same bytes are there already: that is the copy.
            Ok(existing) if existing == bytes => return Ok((path, true)),
            Ok(_) => continue,
            Err(err) => return Err(err),
        }
    }
    Err(Error::Exists)
}

/// Imports the vault at `old_path` into a new one at `new_path` (blocking: Argon2id twice, and
/// the security key if the old vault has one). `password` opens the old vault and becomes the
/// password of the new one; the new vault gets `cipher` and the key derivation `kdf`.
pub fn migrate_legacy(
    env: Env,
    old_path: &Path,
    new_path: &Path,
    password: &Password,
    fido: &dyn Fido2,
    (cipher, kdf): (Cipher, KdfParams),
    progress: &mut dyn FnMut(Progress),
) -> Result<Migrated, Error> {
    if std::fs::symlink_metadata(new_path).is_ok() {
        return Err(Error::Exists);
    }
    let bytes = store::read_file(old_path)?;
    vault::legacy_header(&bytes).ok_or(Error::NotLegacy)?;
    let (backup, exists) = free_backup_name(old_path, &bytes)?;
    if !exists {
        store::write_file(&backup, &bytes)?;
    }
    let old = vault::legacy_entries(&bytes, password, fido).map_err(legacy_error)?;
    // The security key of the old vault stays a requirement of the new one (same credential,
    // same salt, so the same answer): taking over never opens the vault to the password alone.
    let (factor, known) = match vault::legacy_factor(&bytes, fido).map_err(legacy_error)? {
        None => (None, None),
        Some((credential, salt, answer)) => {
            let secret: [u8; 32] = answer
                .as_slice()
                .try_into()
                .map_err(|_| Error::Factor(FactorError::Failed))?;
            let secret = Zeroizing::new(secret);
            let reference = Fido2Descriptor { credential, salt }.reference();
            let factor = NewFactor {
                reference,
                secret: FactorSecret::new(&secret),
            };
            (Some(factor), Some(Known(secret)))
        }
    };
    // Whether the file at `new_path` is this call's own: only then does a failure remove it
    // (another process may have made a vault there since the check above).
    let mut made = false;
    let result = (|| -> Result<(Vault, RecoveryCode), Error> {
        let (mut vault, code) =
            Vault::create(env.clone(), new_path, password, cipher, kdf, factor, "")?;
        made = true;
        vault.import(old.clone(), progress)?;
        // Read it back from the disk, not from memory.
        let file = store::read_file(new_path)?;
        let opened = open_bytes(
            &file,
            &env,
            &Credential::Password {
                password,
                factors: match &known {
                    Some(known) => known,
                    None => &NoFactors,
                },
            },
        )?;
        if !same_entries(&opened.entries, &vault.entries) || !same_fields(&old, &opened.entries) {
            return Err(Error::Corrupt);
        }
        Ok((vault, code))
    })();
    match result {
        Ok((vault, recovery_code)) => Ok(Migrated {
            vault,
            recovery_code,
            backup,
        }),
        Err(err) => {
            if made {
                let _ = std::fs::remove_file(new_path);
            }
            Err(err)
        }
    }
}

fn legacy_error(err: vault::Error) -> Error {
    match err {
        vault::Error::Unlock => Error::Unlock,
        vault::Error::Memory => Error::Memory {
            needed_mib: 0,
            available_mib: None,
        },
        vault::Error::Fido(_) => Error::Factor(FactorError::Failed),
        vault::Error::KdfLimit => Error::Params,
        _ => Error::Corrupt,
    }
}

/// The answer of the old vault's key, already known: the read-back after the import uses it
/// instead of asking for a third touch.
struct Known(Zeroizing<[u8; 32]>);

impl FactorSource for Known {
    fn secret(&self, _: &FactorRef) -> Result<FactorSecret, FactorError> {
        Ok(FactorSecret::new(&self.0))
    }
}

/// Whether the old entries and the new ones are the same in every field.
fn same_fields(
    old: &std::collections::BTreeMap<vault::SecretName, vault::Entry>,
    new: &super::image::Entries,
) -> bool {
    old.len() == new.len()
        && old.iter().zip(new).all(|((na, a), (nb, (_, b)))| {
            na == nb
                && vault::ct_eq(a.value().as_bytes(), b.value().as_bytes())
                && a.user() == b.user()
                && a.note() == b.note()
                && a.approval() == b.approval()
                && a.created() == b.created()
                && a.changed() == b.changed()
                && a.used_in() == b.used_in()
        })
}
