// SPDX-License-Identifier: GPL-3.0-or-later
//! KeePass database files (KDBX 4.0 and 4.1) as a read-only provider, read by Patina itself.
//!
//! Unlocking takes a password and/or a key file ([`keyfile`]); Patina keeps only the composite
//! key (SHA-256 of the parts, wiped when locked or dropped) and the key derived from it for
//! the KDF parameters it was derived for. Every list and every value reads the file again,
//! so what KeePassXC saved meanwhile is seen (a save picks new KDF parameters: then the key
//! is derived again, which takes as long as unlocking).
//!
//! The file is untrusted. The order: size limit, outer header ([`header`], every size checked
//! before use), KDF parameters within caps ([`kdf`]), header hash and HMAC, every block's HMAC
//! ([`payload`]), only then decryption, decompression within a cap, inner header, XML
//! ([`xml`]) with depth, count and size caps. No step panics on any input (fuzz target
//! `kdbx` in `fuzz/`).
//!
//! KDBX 3.1 and older, Twofish, the Salsa20 inner stream and challenge-response keys
//! (YubiKey) are not supported and say so.

pub mod base64;
pub mod header;
pub mod kdf;
pub mod keyfile;
pub mod payload;
pub mod xml;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use aws_lc_rs::digest;
use zeroize::Zeroizing;

use super::{
    EntryRef, Listing, OtpCode, ProviderEntry, ProviderError, ProviderState, Secret, SecretProvider,
};

/// The largest database file read (attachments included).
pub const MAX_FILE: u64 = 128 << 20;

/// What unlocking keeps: the composite key and the last derived key with the KDF parameters
/// it belongs to.
struct Unlocked {
    composite: Zeroizing<[u8; 32]>,
    derived: Option<(Vec<u8>, Zeroizing<[u8; 32]>)>,
}

/// A KDBX file.
pub struct KdbxProvider {
    path: PathBuf,
    unlocked: Mutex<Option<Unlocked>>,
    /// Tests: runs inside a read, after the key derivation, without the lock on the state.
    #[cfg(test)]
    pause: Mutex<Option<Box<dyn Fn() + Send>>>,
}

/// The composite key: SHA-256 over SHA-256 of the password (UTF-8) and the key file's key,
/// in this order, each only when given. At least one is needed.
pub fn composite_key(
    password: Option<&[u8]>,
    key_file: Option<&[u8; 32]>,
) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    if password.is_none() && key_file.is_none() {
        return Err(ProviderError::WrongKey);
    }
    let mut context = digest::Context::new(&digest::SHA256);
    if let Some(password) = password {
        context.update(digest::digest(&digest::SHA256, password).as_ref());
    }
    if let Some(key) = key_file {
        context.update(key);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    out.copy_from_slice(context.finish().as_ref());
    Ok(out)
}

/// Reads the file (at most [`MAX_FILE`] bytes) into a buffer that is wiped when dropped (it
/// holds the plaintext once decrypted in place).
fn read_file(path: &Path) -> Result<Zeroizing<Vec<u8>>, ProviderError> {
    let missing = |_| ProviderError::Unavailable("The database file cannot be read.");
    let file = keyfile::open_regular(path).map_err(missing)?;
    let meta = file.metadata().map_err(missing)?;
    if !meta.is_file() {
        return Err(ProviderError::Unavailable(
            "The database file cannot be read.",
        ));
    }
    if meta.len() > MAX_FILE {
        return Err(ProviderError::TooLarge("file size"));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len() as usize + 1));
    file.take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(missing)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(ProviderError::TooLarge("file size"));
    }
    Ok(bytes)
}

/// Opens a file's bytes with its derived key: everything after the KDF (also the entry point
/// of the fuzz target, which skips the KDF). `want`: the entry whose password is read.
#[cfg(any(test, fuzzing))]
pub fn open_derived(
    file: Zeroizing<Vec<u8>>,
    header: &header::Header,
    derived: &[u8; 32],
    want: Option<[u8; 16]>,
) -> Result<xml::Document, ProviderError> {
    open_derived_field(
        file,
        header,
        derived,
        want.map(|uuid| (uuid, xml::Field::Password)),
    )
}

/// [`open_derived`] that reads `want`'s password or its one-time code's fields.
pub fn open_derived_field(
    mut file: Zeroizing<Vec<u8>>,
    header: &header::Header,
    derived: &[u8; 32],
    want: Option<([u8; 16], xml::Field)>,
) -> Result<xml::Document, ProviderError> {
    let keys = payload::Keys::new(&header.master_seed, derived);
    let start = payload::check_header(&file, header, &keys)?;
    payload::unblock(&mut file, start, &keys)?;
    payload::decrypt(&mut file, header, &keys)?;
    let inner = payload::inner(&file, header.gzip)?;
    drop(file);
    xml::parse_field(&inner.xml, &inner.stream, want)
}

/// The derived key for `header`, from the cache when its KDF parameters are the same.
fn derived_key(
    unlocked: &mut Unlocked,
    header: &header::Header,
) -> Result<Zeroizing<[u8; 32]>, ProviderError> {
    if let Some((params, key)) = &unlocked.derived {
        if *params == header.kdf_raw {
            return Ok(key.clone());
        }
    }
    let kdf = kdf::Kdf::from_params(&header.kdf)?;
    let key = kdf.derive(&unlocked.composite)?;
    unlocked.derived = Some((header.kdf_raw.clone(), key.clone()));
    Ok(key)
}

/// An entry reference: the UUID as 32 lowercase hex digits.
fn reference(uuid: &[u8; 16]) -> EntryRef {
    EntryRef::new(uuid.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

fn parse_reference(entry: &EntryRef) -> Option<[u8; 16]> {
    let text = entry.as_str().as_bytes();
    if text.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        let digit = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        *byte = (digit(text[2 * i])? << 4) | digit(text[2 * i + 1])?;
    }
    Some(out)
}

impl KdbxProvider {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        KdbxProvider {
            path: path.into(),
            unlocked: Mutex::new(None),
            #[cfg(test)]
            pause: Mutex::new(None),
        }
    }

    /// Unlocks the file with a password and/or a key file (at least one). Runs the key
    /// derivation (up to about a minute for the largest parameters allowed) and checks the
    /// header's HMAC: a wrong password or key file is [`ProviderError::WrongKey`] and nothing
    /// is kept.
    pub fn unlock(
        &self,
        password: Option<&[u8]>,
        key_file: Option<&Path>,
    ) -> Result<(), ProviderError> {
        let key = key_file.map(keyfile::load).transpose()?;
        let composite = composite_key(password, key.as_deref())?;
        self.unlock_with_key(composite)
    }

    /// Unlocks the file with its composite key (as kept in Patina's vault, see
    /// [`KdbxProvider::composite`]); the same checks as [`KdbxProvider::unlock`].
    pub fn unlock_with_key(&self, composite: Zeroizing<[u8; 32]>) -> Result<(), ProviderError> {
        let file = read_file(&self.path)?;
        let header = header::parse(&file)?;
        let mut unlocked = Unlocked {
            composite,
            derived: None,
        };
        let derived = derived_key(&mut unlocked, &header)?;
        let keys = payload::Keys::new(&header.master_seed, &derived);
        payload::check_header(&file, &header, &keys)?;
        *self.lock_state() = Some(unlocked);
        Ok(())
    }

    /// A copy of the composite key while the file is unlocked (to keep it in the vault when
    /// the user asks for "Unlock with the vault"); wiped when dropped.
    pub fn composite(&self) -> Option<Zeroizing<[u8; 32]>> {
        self.lock_state()
            .as_ref()
            .map(|unlocked| unlocked.composite.clone())
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, Option<Unlocked>> {
        // A panic while the lock was held leaves nothing half-written that matters here.
        self.unlocked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Reads the file with the kept key. The lock on the state is not held while the file is
    /// read, derived and parsed (up to a minute): a lock of the vault wipes the key at once,
    /// and a result that comes after it is dropped (and wiped) here.
    fn open(&self, want: Option<([u8; 16], xml::Field)>) -> Result<xml::Document, ProviderError> {
        let mut local = {
            let state = self.lock_state();
            let unlocked = state.as_ref().ok_or(ProviderError::Locked)?;
            Unlocked {
                composite: unlocked.composite.clone(),
                derived: unlocked.derived.clone(),
            }
        };
        let file = read_file(&self.path)?;
        let header = header::parse(&file)?;
        let derived = derived_key(&mut local, &header)?;
        #[cfg(test)]
        if let Some(pause) = &*self.pause.lock().unwrap() {
            pause();
        }
        let result = open_derived_field(file, &header, &derived, want);
        let mut state = self.lock_state();
        match state.as_mut() {
            // Still unlocked with the same key.
            Some(unlocked) if unlocked.composite[..] == local.composite[..] => {
                if result.as_ref().err() == Some(&ProviderError::WrongKey) {
                    // The master key was changed: what is kept no longer opens the file.
                    *state = None;
                } else {
                    unlocked.derived = local.derived.take();
                }
                result
            }
            // Locked (or unlocked anew) meanwhile: nothing of this read is kept.
            _ => Err(ProviderError::Locked),
        }
    }
}

impl SecretProvider for KdbxProvider {
    fn id(&self) -> String {
        let hash = digest::digest(&digest::SHA256, self.path.as_os_str().as_encoded_bytes());
        let short: String = hash.as_ref()[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("kdbx:{short}")
    }

    fn label(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }

    fn state(&self) -> ProviderState {
        if !self.path.is_file() {
            ProviderState::Missing
        } else if self.lock_state().is_some() {
            ProviderState::Unlocked
        } else {
            ProviderState::Locked
        }
    }

    fn list(&self) -> Result<Listing, ProviderError> {
        let document = self.open(None)?;
        Ok(Listing {
            entries: document
                .entries
                .iter()
                .map(|entry| {
                    ProviderEntry::shown(
                        reference(&entry.uuid),
                        &entry.title,
                        &entry.user,
                        &entry.url,
                        &entry.group,
                    )
                    .with_otp(entry.has_otp)
                    .with_modified(entry.modified)
                })
                .collect(),
            locked: Vec::new(),
        })
    }

    fn value(&self, entry: &EntryRef) -> Result<Secret, ProviderError> {
        let uuid = parse_reference(entry).ok_or(ProviderError::NotFound)?;
        let document = self.open(Some((uuid, xml::Field::Password)))?;
        match document.password {
            None => Err(ProviderError::NotFound),
            Some(None) => Err(ProviderError::NoValue),
            Some(Some(mut value)) => Ok(Secret::new(std::mem::take(&mut *value))),
        }
    }

    fn otp(&self, entry: &EntryRef, now: u64) -> Result<OtpCode, ProviderError> {
        use crate::modules::secrets::tools::totp::{code, OtpError};
        let uuid = parse_reference(entry).ok_or(ProviderError::NotFound)?;
        let document = self.open(Some((uuid, xml::Field::Otp)))?;
        let fields = document.otp.ok_or(ProviderError::NotFound)?;
        code(&fields, now).map_err(|error| match error {
            OtpError::None => ProviderError::NoValue,
            OtpError::Unsupported => ProviderError::Unsupported("this kind of one-time code"),
            OtpError::Malformed => ProviderError::Corrupt("one-time code"),
        })
    }

    fn remembered_key(&self) -> Option<Zeroizing<[u8; 32]>> {
        self.composite()
    }

    fn lock(&self) -> Result<(), ProviderError> {
        *self.lock_state() = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
