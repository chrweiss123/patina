// SPDX-License-Identifier: GPL-3.0-or-later
//! The keys of the KeePass files that unlock with the vault: one small file next to the vault
//! (`<vault>.kdbx-keys`), never a record of the vault itself, so a Patina 3.1 opens the vault and
//! every backup as it did before. See docs/secrets.md and docs/security-review-3.2.md.
//!
//! ```text
//! header   "PTNKKEYS" | u16 1 | [16] vault id
//! sealed   one sealed blob (aead.rs), XChaCha20-Poly1305, of the plaintext below
//! plain    u16 count | per key: u8 id length | id ("kdbx:" and 1 to 32 lowercase hex) | [32] key
//!          ascending by id, then zeros up to a multiple of 256 bytes
//! ```
//!
//! The blob's master key is `HKDF-SHA-512(salt = vault id, ikm = vault key, info = "patina vault
//! v2 kdbx key file\0")`: a sub-key no other part of the format uses. Every write gets a fresh
//! salt and nonce. The header, a label and (through the key derivation) the vault id are the
//! associated data, so the file opens for this vault only, with this vault key only.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use zeroize::Zeroizing;

use super::super::vault::LockedBytes;
use super::aead::{self, Cipher, Context};
use super::crypto::{hkdf_sha512, KEY_LEN};
use super::format::Id;
use super::store;
use super::vault::{suffixed, Vault};
use super::Error;
use crate::i18n::tr;

const MAGIC: &[u8; 8] = b"PTNKKEYS";
const VERSION: u16 = 1;
const HEADER_LEN: usize = 8 + 2 + 16;
const BLOB_ID: Id = *b"kdbx key file\0\0\0";
const LABEL: &[u8] = b"kdbx keys";
const KEY_INFO: &[u8] = b"patina vault v2 kdbx key file\0";
const PAD: usize = 256;
const CIPHER: Cipher = Cipher::XChaCha20Poly1305;

/// Most keys (one per KeePass file Patina lists, see `sources::MAX_FILES`).
pub const MAX_KEYS: usize = 16;
/// The longest id: `kdbx:` and 32 hex digits.
const MAX_ID: usize = 37;
/// Larger than any file this module writes (16 keys: about 1.5 KiB).
pub const MAX_FILE: usize = 4096;

/// Source id to composite key of the KeePass file.
pub type Keys = BTreeMap<String, Zeroizing<[u8; 32]>>;

/// Why the keys could not be had. The texts name no key and no path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysError {
    /// Not this vault's file, a changed or damaged file, or one of another format version.
    Unusable,
    Io(io::ErrorKind),
}

impl std::fmt::Display for KeysError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeysError::Unusable => f.write_str(tr(
                "The file with the KeePass keys next to the vault does not belong to this vault or is damaged. KeePass files stay locked until you unlock them and switch on \"Unlock with the vault\" again.",
            )),
            KeysError::Io(kind) => write!(
                f,
                "{} ({kind})",
                tr("The file with the KeePass keys could not be read or written")
            ),
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID
        && id.strip_prefix("kdbx:").is_some_and(|hash| {
            (1..=32).contains(&hash.len())
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// The plaintext of `keys` (`None`: too many, or an id that is no source id).
pub fn encode(keys: &Keys) -> Option<Zeroizing<Vec<u8>>> {
    if keys.len() > MAX_KEYS {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(PAD));
    out.extend_from_slice(&u16::try_from(keys.len()).ok()?.to_be_bytes());
    for (id, key) in keys {
        if !valid_id(id) {
            return None;
        }
        out.push(u8::try_from(id.len()).ok()?);
        out.extend_from_slice(id.as_bytes());
        out.extend_from_slice(&key[..]);
    }
    let padded = out.len().div_ceil(PAD) * PAD;
    out.resize(padded, 0);
    Some(out)
}

/// The keys of a plaintext: one encoding only (ascending ids, the least padding, zeros).
pub fn decode(plain: &[u8]) -> Option<Keys> {
    let (count, mut rest) = plain.split_first_chunk::<2>()?;
    let count = usize::from(u16::from_be_bytes(*count));
    if count > MAX_KEYS || !plain.len().is_multiple_of(PAD) {
        return None;
    }
    let mut keys = Keys::new();
    let mut last: Option<&str> = None;
    for _ in 0..count {
        let (&len, tail) = rest.split_first()?;
        let len = usize::from(len);
        if len > MAX_ID || tail.len() < len + KEY_LEN {
            return None;
        }
        let id = std::str::from_utf8(&tail[..len]).ok()?;
        if !valid_id(id) || last.is_some_and(|last| last >= id) {
            return None;
        }
        last = Some(id);
        let key: [u8; KEY_LEN] = tail[len..len + KEY_LEN].try_into().ok()?;
        keys.insert(id.to_owned(), Zeroizing::new(key));
        rest = &tail[len + KEY_LEN..];
    }
    let used = plain.len() - rest.len();
    (plain.len() == used.div_ceil(PAD) * PAD && rest.iter().all(|&b| b == 0)).then_some(keys)
}

fn master(vk: &LockedBytes, vault_id: &Id) -> Zeroizing<[u8; KEY_LEN]> {
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    hkdf_sha512(vault_id, vk.as_slice(), &[KEY_INFO], &mut *key);
    key
}

fn aad(header: &[u8]) -> Vec<u8> {
    [header, LABEL].concat()
}

/// The bytes of the file for `keys`, sealed for this vault.
pub fn seal(keys: &Keys, vault_id: &Id, vk: &LockedBytes) -> Result<Vec<u8>, KeysError> {
    let plain = encode(keys).ok_or(KeysError::Unusable)?;
    let mut file = Vec::with_capacity(HEADER_LEN + CIPHER.sealed_len(plain.len()));
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&VERSION.to_be_bytes());
    file.extend_from_slice(vault_id);
    let aad = aad(&file);
    let ctx = Context {
        vault_id,
        id: &BLOB_ID,
        aad: &aad,
    };
    let sealed = aead::seal(CIPHER, &*master(vk, vault_id), &ctx, &plain)
        .map_err(|_| KeysError::Unusable)?;
    file.extend_from_slice(&sealed);
    Ok(file)
}

/// Opens the bytes of a key file of the vault `vault_id` with its key. Any failure (another
/// vault, another key, a changed byte, a malformed plaintext) is [`KeysError::Unusable`].
pub fn open(file: &[u8], vault_id: &Id, vk: &LockedBytes) -> Result<Keys, KeysError> {
    if file.len() > MAX_FILE || file.len() < HEADER_LEN + CIPHER.sealed_len(0) {
        return Err(KeysError::Unusable);
    }
    let (header, sealed) = file.split_at(HEADER_LEN);
    if &header[..8] != MAGIC
        || header[8..10] != VERSION.to_be_bytes()
        || header[10..] != vault_id[..]
    {
        return Err(KeysError::Unusable);
    }
    let aad = aad(header);
    let ctx = Context {
        vault_id,
        id: &BLOB_ID,
        aad: &aad,
    };
    let plain = aead::open(CIPHER, &*master(vk, vault_id), &ctx, sealed)
        .map_err(|_| KeysError::Unusable)?;
    decode(&plain).ok_or(KeysError::Unusable)
}

impl Vault {
    fn kdbx_keys_path(&self) -> PathBuf {
        suffixed(&self.path, ".kdbx-keys")
    }

    /// The keys sealed for the new vault key before a rekey writes the vault (`rekey`).
    pub(super) fn kdbx_keys_next_path(&self) -> PathBuf {
        suffixed(&self.path, ".kdbx-keys.next")
    }

    /// The keys of the copy a rekey sealed for this vault key before it wrote the vault: after a
    /// crash between the vault write and the new seal of the file, the file still has the old
    /// key and this copy has the keys under the key of the vault on the disk.
    fn next_kdbx_keys(&self) -> Option<Keys> {
        let bytes = store::read_file_max(&self.kdbx_keys_next_path(), MAX_FILE).ok()?;
        open(&bytes, &self.preamble.vault_id, &self.vk).ok()
    }

    /// Whether the key file `bytes` of this vault's id (that does not open with this vault key)
    /// was written by another Patina that gave the vault a new key meanwhile: the vault on the
    /// disk is no longer the one this vault read or wrote. Its keys are not this vault's to drop.
    fn rekeyed_elsewhere(&self, bytes: &[u8]) -> bool {
        let this_vault = bytes.get(10..HEADER_LEN) == Some(&self.preamble.vault_id[..]);
        let on_disk = store::read_file(&self.path).ok().map(|b| store::sha256(&b));
        this_vault && on_disk != self.digest
    }

    /// The keys of the KeePass files that unlock with this vault: none if there is no file.
    /// Read again each time; nothing stays in memory but what the caller keeps.
    pub fn kdbx_keys(&self) -> Result<Keys, KeysError> {
        match store::read_file_max(&self.kdbx_keys_path(), MAX_FILE) {
            Err(Error::NoVault) => Ok(Keys::new()),
            Err(Error::Io(kind)) => Err(KeysError::Io(kind)),
            Err(_) => Err(KeysError::Unusable),
            Ok(bytes) => open(&bytes, &self.preamble.vault_id, &self.vk)
                .or_else(|err| self.next_kdbx_keys().ok_or(err)),
        }
    }

    /// Changes the keys under the writer lock of the vault (two Patinas do not lose each
    /// other's change) and writes the file atomically (600, in the vault's 700 folder). A file
    /// that does not open for this vault is kept beside it as `<file>.old` and replaced.
    pub fn update_kdbx_keys(&self, change: impl FnOnce(&mut Keys)) -> Result<(), KeysError> {
        let io_error = |err: Error| match err {
            Error::Io(kind) => KeysError::Io(kind),
            _ => KeysError::Unusable,
        };
        let path = self.kdbx_keys_path();
        let _lock = store::writer_lock(&self.path).map_err(io_error)?;
        let (mut keys, existed) = match store::read_file_max(&path, MAX_FILE) {
            Err(Error::NoVault) => (Keys::new(), false),
            // A link, a folder or a file too large: not ours to replace.
            Err(err) => return Err(io_error(err)),
            // Too large to be ours, and only its start was read: not ours to replace either.
            Ok(bytes) if bytes.len() > MAX_FILE => return Err(KeysError::Unusable),
            Ok(bytes) => match open(&bytes, &self.preamble.vault_id, &self.vk) {
                Ok(keys) => (keys, true),
                Err(_) => match self.next_kdbx_keys() {
                    // A rekey that did not finish: the file is sealed under the old vault key.
                    Some(keys) => (keys, true),
                    None => {
                        if self.rekeyed_elsewhere(&bytes) {
                            return Err(KeysError::Unusable);
                        }
                        store::keep_copy(&suffixed(&path, ".old"), &bytes, true)
                            .map_err(io_error)?;
                        (Keys::new(), true)
                    }
                },
            },
        };
        change(&mut keys);
        let file = seal(&keys, &self.preamble.vault_id, &self.vk)?;
        if existed {
            store::write_file(&path, &file)
        } else {
            store::write_file_new(&path, &file)
        }
        .map_err(io_error)?;
        // The copy of an unfinished rekey is in the file now (or of no use: another key).
        let _ = std::fs::remove_file(self.kdbx_keys_next_path());
        Ok(())
    }

    /// Moves the keys an earlier development build kept inside the vault into the file (keys
    /// that are in the file stay as they are). Failing is only logged: the keys are then gone
    /// from the vault's next write, and the files are unlocked by hand once more.
    pub(super) fn adopt_kdbx_keys(&self, legacy: Keys) {
        if legacy.is_empty() {
            return;
        }
        let result = self.update_kdbx_keys(|keys| {
            for (id, key) in legacy {
                keys.entry(id).or_insert(key);
            }
        });
        if let Err(err) = result {
            log::warn!("secrets: keys of KeePass files could not be moved to their file ({err:?})");
        }
    }

    /// The same keys sealed under `new_vk` (a new vault key: `rekey`); whether it worked.
    pub(super) fn reseal_kdbx_keys(&self, keys: Keys, new_vk: &LockedBytes) -> bool {
        if keys.is_empty() {
            return true;
        }
        let path = self.kdbx_keys_path();
        let result = store::writer_lock(&self.path)
            .map_err(|_| KeysError::Unusable)
            .and_then(|_lock| {
                let file = seal(&keys, &self.preamble.vault_id, new_vk)?;
                store::write_file(&path, &file).map_err(|_| KeysError::Unusable)
            });
        if result.is_err() {
            log::warn!(
                "secrets: the keys of KeePass files could not be sealed for the new vault key"
            );
        }
        result.is_ok()
    }
}

#[cfg(test)]
mod tests;
