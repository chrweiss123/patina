// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina Secrets: the vault core.
//!
//! One encrypted file (`$XDG_DATA_HOME/patina/secrets/vault`, folder 700, file 600, written
//! atomically) holds named secrets. The key comes from the vault password through Argon2id
//! and, optionally, from a security key's FIDO2 `hmac-secret` answer (both needed); the file is
//! XChaCha20-Poly1305 with a fresh random nonce per write and the whole header as associated
//! data. Formats and parameters: `format.rs`, `kdf.rs`, docs/formats.md.
//!
//! # API (for the socket and command line, the settings page, the password filler)
//!
//! - Names: [`SecretName::new`] validates (1–64 of `A-Z a-z 0-9 . _ -`, starting with a
//!   letter or a digit).
//! - Values and passwords: [`SecretValue`] (= [`Password`]) in locked memory, wiped on drop,
//!   never printed. `SecretValue::new(&[u8])`, `SecretValue::from_string(String)` (wipes the
//!   string), `as_bytes()`, `as_str()`.
//! - Entries: [`NewEntry`] `{ value, user, note, approval, used_in }` goes in through
//!   [`Vault::put`]; [`Entry`] comes out (`value()`, `user()`, `note()`, `approval()`,
//!   `created()`, `changed()`, `used_in()`). [`Approval`] is `Free < Confirm < ConfirmTouch <
//!   Blocked`; `a.stricter(b)` picks the stricter.
//! - The vault, unlocked: [`Vault`]. Blocking calls (Argon2 for about a second, a security key
//!   for up to 40 s) are marked; run them off the UI thread and hand the result back.
//!   - `Vault::create(path, &password, SecondFactor::None | SecurityKey { fido, pin })`
//!     (blocking) makes a new, empty vault.
//!   - `Vault::unlock(path, &password, &fido)` (blocking) opens it; a vault with weaker
//!     Argon2 parameters than today's is encrypted again with them on the way.
//!   - `names()`, `entries()`, `get(&name)`, `len()`: reading, no I/O.
//!   - `put(name, NewEntry)`, `remove(&name)`: change and write the file at once.
//!   - `rekey_request(current, new, FactorChange::Keep | Remove | Add)` → `RekeyRequest`
//!     (owned) → `.derive(&fido, pin)` (blocking; checks the current password) →
//!     `vault.apply_rekey(NewKey)`: change the password and/or the security key.
//!   - `touch(&fido)` (blocking): a fresh touch of the vault's security key for the
//!     "confirm + touch" level (`FidoError::NotSetUp` without one); `credential()` gives the
//!     credential to do the same on another thread with [`Fido2::touch`].
//!   - Dropping the vault locks it: the key and every decrypted value are wiped.
//! - App state: [`Secrets`] holds the open vault and locks it after the idle time and when the
//!   screen locks ([`Secrets::tick`], driven by a timer while unlocked). `vault()` reads
//!   without counting as use; `vault_mut()` and `touch()` count as use (interactive work).
//!   Script reads should not call `touch()`: a script cannot keep the vault open.
//! - Security keys: [`Fido2`] (trait), [`Fido2Cli::find`] (the libfido2 tools; `Err(
//!   FidoError::ToolsMissing)` names `sudo apt install fido2-tools`), [`NoFido`].
//! - Errors: [`Error`]; a wrong password, a wrong security key and a changed file are all
//!   [`Error::Unlock`]. Messages never contain values.

mod fido;
mod format;
mod kdf;
mod lock;
pub mod mask;
mod memory;
mod model;
mod name;

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub use fido::{Credential, Fido2, Fido2Cli, FidoError, NoFido};
pub use format::FidoHeader;
pub use kdf::{KdfParams, Policy};
pub use lock::{BootTime, LockReason, ScreenLock};
pub use memory::{Password, SecretValue};
pub use model::{Approval, Entry, EntryError, NewEntry, MAX_VALUE};
pub use name::{NameError, SecretName};

use format::{Header, OpenError, FIDO_SALT_LEN, MAX_FILE};
use kdf::{argon2id, random, vault_key, KdfError, SALT_LEN};

// For the vault format 2 (../vault2/), which reuses the locked memory, the entry model and the
// names, and reads this format for the import into it.
pub(crate) use kdf::os_random;
pub(crate) use memory::{ct_eq, LockedBytes};
pub(crate) use model::{MAX_ENTRIES, MAX_NOTE, MAX_REFERENCE, MAX_USED_IN, MAX_USER};

/// The Argon2 parameters vaults are made, opened and changed with (small ones in tests, so
/// the tests of the settings page and the app need no half second per unlock).
#[cfg(not(test))]
fn policy() -> Policy {
    Policy::CURRENT
}

#[cfg(test)]
fn policy() -> Policy {
    kdf::tests::TEST_POLICY
}

/// The parser of the vault file and the decoder of its entries for the fuzz target `vault`
/// (fuzz/src/vault_files.rs).
#[cfg(fuzzing)]
pub mod fuzzing {
    pub use super::format::{decode_entries, encode_entries, open, parse, MAX_PLAINTEXT};
    pub use super::kdf::{KdfParams, Policy};
    pub use super::memory::LockedBytes;
    pub use super::model::MAX_ENTRIES;
}

/// The shortest vault password (characters).
pub const MIN_PASSWORD_CHARS: usize = 8;

/// The vault file in Patina's data folder. Tests never touch the real one: `None`.
pub fn default_path() -> Option<PathBuf> {
    crate::plugin::data_dir().map(|dir| dir.join("secrets").join("vault"))
}

/// Tests of other modules: a new, unlocked vault at `path` with small Argon2 parameters
/// (password `correct horse battery`, no security key).
#[cfg(test)]
pub(crate) fn test_vault(path: &Path) -> Vault {
    Vault::create_with(
        path,
        &Password::new(b"correct horse battery"),
        SecondFactor::None,
        &kdf::tests::TEST_POLICY,
    )
    .expect("test vault")
}

/// What the header of a version 1 vault file says (for the import into the vault format 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LegacyHeader {
    pub kdf: KdfParams,
    pub security_key: bool,
}

/// The header of `file` if it is a version 1 vault of this Patina; `None` otherwise.
pub(crate) fn legacy_header(file: &[u8]) -> Option<LegacyHeader> {
    let parsed = format::parse(file, &policy()).ok()?;
    Some(LegacyHeader {
        kdf: parsed.header.kdf,
        security_key: parsed.header.fido.is_some(),
    })
}

/// The entries of a version 1 vault file: opened with the password (and the security key, if it
/// has one) and read, nothing written (`Vault::unlock` would encrypt an old file again with
/// stronger parameters, which an import must not do to the original).
pub(crate) fn legacy_entries(
    file: &[u8],
    password: &Password,
    fido: &dyn Fido2,
) -> Result<BTreeMap<SecretName, Entry>, Error> {
    let parsed = format::parse(file, &policy())?;
    let answer = match &parsed.header.fido {
        Some(header) => Some(fido.hmac_secret(&header.credential, &header.salt)?),
        None => None,
    };
    let key = derive(password, &parsed.header, answer.as_ref())?;
    let plaintext = format::open(&key, &parsed)?;
    format::decode_entries(&plaintext).ok_or(Error::Damaged)
}

/// Whether a vault file exists at `path` (a regular file, not through a link).
pub fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

/// Why a vault operation failed. The texts name no secret and no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no vault yet.
    NoVault,
    /// A vault exists already (when making one).
    Exists,
    /// Wrong password, wrong security key, or the file was changed or damaged.
    Unlock,
    /// Not a vault file of a version this Patina reads.
    Format,
    /// The file is larger than any vault.
    TooLarge,
    /// The header asks for more key derivation work than Patina accepts.
    KdfLimit,
    /// The vault opened, but its content is not well-formed.
    Damaged,
    PasswordTooShort,
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    Name(NameError),
    /// Another secret has this name in another case.
    NameTaken,
    Entry(EntryError),
    /// Too many entries, or too large together.
    Full,
    Fido(FidoError),
    /// Not enough memory for the key derivation.
    Memory,
    /// Reading or writing the file failed.
    Io(io::ErrorKind),
    /// The file was changed by someone else since this vault read or wrote it (another
    /// Patina): nothing was written, so nothing of theirs is lost. Lock and unlock again.
    ChangedElsewhere,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::tr;
        let text = match self {
            Error::NoVault => tr("There is no vault yet."),
            Error::Exists => tr("A vault exists already."),
            Error::Unlock => tr(
                "The vault did not open: wrong password, wrong security key, or the vault file was changed.",
            ),
            Error::Format => tr("This is not a vault file this version of Patina can read."),
            Error::TooLarge => tr("The vault file is too large."),
            Error::KdfLimit => tr(
                "The vault file asks for more memory or time for its key derivation than Patina allows; it is damaged or was changed. Your password was not used.",
            ),
            Error::Damaged => tr("The vault opened, but its content is damaged."),
            Error::PasswordTooShort => {
                tr("The vault password needs at least 8 characters.")
            }
            Error::Name(err) => return err.fmt(f),
            Error::NameTaken => tr("A secret with this name in another case exists already."),
            Error::Entry(err) => return err.fmt(f),
            Error::Full => tr("The vault is full (4096 entries or 16 MiB)."),
            Error::Fido(err) => return err.fmt(f),
            Error::Memory => tr("Not enough memory to open the vault."),
            Error::ChangedElsewhere => tr(
                "The vault file was changed elsewhere meanwhile; nothing was saved. Lock the vault and unlock it again.",
            ),
            Error::Io(kind) => {
                return write!(f, "{} ({kind})", tr("The vault file could not be read or written"))
            }
        };
        f.write_str(text)
    }
}

impl From<FidoError> for Error {
    fn from(err: FidoError) -> Self {
        Error::Fido(err)
    }
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Error::Io(err.kind())
    }
}

impl From<KdfError> for Error {
    fn from(err: KdfError) -> Self {
        match err {
            KdfError::Memory => Error::Memory,
            KdfError::Params => Error::Unlock,
        }
    }
}

impl From<OpenError> for Error {
    fn from(err: OpenError) -> Self {
        match err {
            OpenError::Format => Error::Format,
            OpenError::TooLarge => Error::TooLarge,
            OpenError::Params => Error::KdfLimit,
            OpenError::Unlock => Error::Unlock,
        }
    }
}

/// The second factor of a new vault.
pub enum SecondFactor<'a> {
    None,
    /// A security key: a credential is made on it (touch, and its PIN if it has one).
    SecurityKey {
        fido: &'a dyn Fido2,
        pin: Option<&'a Password>,
    },
}

/// What happens to the security key when the password changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorChange {
    /// As it is (with one, without none).
    Keep,
    /// No security key any more.
    Remove,
    /// A new credential on the plugged-in key (replaces one set up before).
    Add,
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_secs()).unwrap_or(i64::MAX)
        })
}

fn check_password(password: &Password) -> Result<(), Error> {
    let chars = password
        .as_str()
        .map_or(password.len(), |text| text.chars().count());
    if chars < MIN_PASSWORD_CHARS {
        return Err(Error::PasswordTooShort);
    }
    Ok(())
}

/// Reads the vault file: a regular file (never through a link, never waiting on a FIFO) of at
/// most [`MAX_FILE`] bytes (one more is read to tell).
fn read_file(path: &Path) -> Result<Vec<u8>, Error> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(Error::NoVault),
        Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Err(Error::Format),
        other => other?,
    };
    if !file.metadata()?.is_file() {
        return Err(Error::Format);
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes the file atomically: folder 700 (a link in its place is refused), file 600, flushed
/// to the disk, then the folder too (so the rename survives a power cut).
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    crate::logging::write_state_file(path, true, |out| out.write_all(bytes))?;
    if let Some(dir) = path.parent() {
        if let Ok(dir) = std::fs::File::open(dir) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// The lock of the vault's writers: `<vault>.lock` next to the file (the folder is made sure
/// of first, as for the write), held while a write checks and replaces the file.
fn writer_lock(path: &Path) -> Result<std::fs::File, Error> {
    let (Some(dir), Some(file)) = (
        path.parent().filter(|dir| !dir.as_os_str().is_empty()),
        path.file_name(),
    ) else {
        return Err(Error::Io(io::ErrorKind::InvalidInput));
    };
    crate::logging::make_state_dir(dir)?;
    let mut name = file.to_owned();
    name.push(".lock");
    crate::instance::lock(&dir.join(name)).map_err(|_| Error::Io(io::ErrorKind::WouldBlock))
}

/// The keys derived from the password (and security key) for one header.
fn derive(
    password: &Password,
    header: &Header,
    fido_answer: Option<&LockedBytes>,
) -> Result<LockedBytes, Error> {
    let argon = argon2id(password, &header.salt, header.kdf)?;
    Ok(vault_key(&argon, fido_answer))
}

/// An unlocked vault. Dropping it locks it (the key and all values are wiped).
pub struct Vault {
    path: PathBuf,
    header: Header,
    key: LockedBytes,
    entries: BTreeMap<SecretName, Entry>,
    /// SHA-256 of the file as this vault last read or wrote it (`None`: no file yet).
    file_digest: Option<[u8; 32]>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("entries", &self.entries.len())
            .field("security_key", &self.header.fido.is_some())
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// Makes a new, empty vault at `path` (blocking: Argon2, and the security key if chosen).
    pub fn create(
        path: &Path,
        password: &Password,
        second: SecondFactor<'_>,
    ) -> Result<Vault, Error> {
        Self::create_with(path, password, second, &policy())
    }

    fn create_with(
        path: &Path,
        password: &Password,
        second: SecondFactor<'_>,
        policy: &Policy,
    ) -> Result<Vault, Error> {
        check_password(password)?;
        if std::fs::symlink_metadata(path).is_ok() {
            return Err(Error::Exists);
        }
        let (fido, answer) = match second {
            SecondFactor::None => (None, None),
            SecondFactor::SecurityKey { fido, pin } => {
                let (header, answer) = new_fido(fido, pin)?;
                (Some(header), Some(answer))
            }
        };
        let header = Header {
            kdf: policy.target,
            salt: random()?,
            fido,
        };
        let key = derive(password, &header, answer.as_ref())?;
        let mut vault = Vault {
            path: path.to_owned(),
            header,
            key,
            entries: BTreeMap::new(),
            file_digest: None,
        };
        vault.save()?;
        Ok(vault)
    }

    /// Opens the vault at `path` (blocking: Argon2, and the security key if one is set up).
    /// A vault with weaker parameters than today's is encrypted again with them.
    pub fn unlock(path: &Path, password: &Password, fido: &dyn Fido2) -> Result<Vault, Error> {
        Self::unlock_with(path, password, fido, &policy())
    }

    fn unlock_with(
        path: &Path,
        password: &Password,
        fido: &dyn Fido2,
        policy: &Policy,
    ) -> Result<Vault, Error> {
        let file = read_file(path)?;
        let parsed = format::parse(&file, policy)?;
        let answer = match &parsed.header.fido {
            Some(header) => Some(fido.hmac_secret(&header.credential, &header.salt)?),
            None => None,
        };
        let key = derive(password, &parsed.header, answer.as_ref())?;
        let plaintext = format::open(&key, &parsed)?;
        let entries = format::decode_entries(&plaintext).ok_or(Error::Damaged)?;
        drop(plaintext);
        let mut vault = Vault {
            path: path.to_owned(),
            header: parsed.header,
            key,
            entries,
            file_digest: Some(sha256(&file)),
        };
        if policy.weaker_than_target(vault.header.kdf) {
            vault.upgrade(password, answer.as_ref(), policy);
        }
        Ok(vault)
    }

    /// Encrypts the vault again with the target parameters and a new salt; a failure keeps it
    /// as it was (logged).
    fn upgrade(&mut self, password: &Password, answer: Option<&LockedBytes>, policy: &Policy) {
        let result = (|| -> Result<(Header, LockedBytes), Error> {
            let header = Header {
                kdf: policy.target,
                salt: random::<SALT_LEN>()?,
                fido: self.header.fido.clone(),
            };
            let key = derive(password, &header, answer)?;
            Ok((header, key))
        })();
        match result {
            Ok((header, key)) => {
                let old = (
                    std::mem::replace(&mut self.header, header),
                    std::mem::replace(&mut self.key, key),
                );
                if let Err(err) = self.save() {
                    log::warn!(
                        "secrets: the vault could not be encrypted with stronger parameters: {err}"
                    );
                    (self.header, self.key) = old;
                } else {
                    log::info!("secrets: the vault was encrypted again with stronger parameters");
                }
            }
            Err(err) => {
                log::warn!("secrets: stronger parameters could not be derived: {err}");
            }
        }
    }

    /// Writes the vault with a fresh nonce, unless the file changed since this vault last
    /// read or wrote it.
    fn save(&mut self) -> Result<(), Error> {
        // One writer at a time (another Patina): the check below and the write under one lock,
        // so two writers can never both pass the check and one lose the other's change.
        let _lock = writer_lock(&self.path)?;
        let current = match read_file(&self.path) {
            Ok(bytes) => Some(sha256(&bytes)),
            Err(Error::NoVault) => None,
            Err(err) => return Err(err),
        };
        if current != self.file_digest {
            return Err(Error::ChangedElsewhere);
        }
        let plaintext = format::encode_entries(&self.entries).ok_or(Error::Full)?;
        let nonce = random()?;
        let file = format::seal(&self.key, &self.header, nonce, plaintext).ok_or(Error::Full)?;
        write_file(&self.path, &file)?;
        self.file_digest = Some(sha256(&file));
        Ok(())
    }

    /// The names, sorted.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    pub fn names(&self) -> impl Iterator<Item = &SecretName> {
        self.entries.keys()
    }

    /// The entries, sorted by name.
    pub fn entries(&self) -> impl Iterator<Item = (&SecretName, &Entry)> {
        self.entries.iter()
    }

    pub fn get(&self, name: &SecretName) -> Option<&Entry> {
        self.entries.get(name)
    }

    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether a security key is part of the key.
    pub fn has_security_key(&self) -> bool {
        self.header.fido.is_some()
    }

    /// The security key's credential (for [`Fido2::touch`]).
    pub fn credential(&self) -> Option<Credential> {
        self.header
            .fido
            .as_ref()
            .map(|fido| fido.credential.clone())
    }

    /// A fresh touch of the vault's security key (blocking, up to 40 s): the "confirm +
    /// touch" approval level. [`FidoError::NotSetUp`] without a security key.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    pub fn touch(&self, fido: &dyn Fido2) -> Result<(), Error> {
        let credential = self.credential().ok_or(FidoError::NotSetUp)?;
        Ok(fido.touch(&credential)?)
    }

    /// The Argon2 parameters of the file.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "part of the vault's API; only its tests use it so far"
        )
    )]
    pub fn kdf_params(&self) -> KdfParams {
        self.header.kdf
    }

    /// Stores `entry` under `name` (a new one, or replacing the entry of that name, whose
    /// creation time stays) and writes the file. When writing fails the vault is unchanged.
    pub fn put(&mut self, name: SecretName, entry: NewEntry) -> Result<(), Error> {
        let entry = entry.validated().map_err(Error::Entry)?;
        if self
            .entries
            .keys()
            .any(|other| *other != name && other.same_ignoring_case(&name))
        {
            return Err(Error::NameTaken);
        }
        let now = now_unix();
        let created = self.entries.get(&name).map_or(now, |old| old.created);
        let new = Entry {
            value: entry.value,
            user: entry.user.map(zeroize::Zeroizing::new),
            note: zeroize::Zeroizing::new(entry.note),
            approval: entry.approval,
            created,
            changed: now,
            used_in: entry.used_in,
        };
        let old = self.entries.insert(name.clone(), new);
        if self.entries.len() > model::MAX_ENTRIES {
            self.restore(name, old);
            return Err(Error::Full);
        }
        if let Err(err) = self.save() {
            self.restore(name, old);
            return Err(err);
        }
        Ok(())
    }

    fn restore(&mut self, name: SecretName, old: Option<Entry>) {
        match old {
            Some(old) => {
                self.entries.insert(name, old);
            }
            None => {
                self.entries.remove(&name);
            }
        }
    }

    /// Removes the entry and writes the file; false if there was none.
    pub fn remove(&mut self, name: &SecretName) -> Result<bool, Error> {
        let Some(old) = self.entries.remove(name) else {
            return Ok(false);
        };
        if let Err(err) = self.save() {
            self.entries.insert(name.clone(), old);
            return Err(err);
        }
        Ok(true)
    }

    /// The first step of changing the password or the security key: everything the
    /// derivation needs, owned (so it can run on another thread).
    pub fn rekey_request(
        &self,
        current: Password,
        new: Password,
        change: FactorChange,
    ) -> RekeyRequest {
        RekeyRequest {
            current,
            new,
            change,
            header: self.header.clone(),
            key: self.key.clone(),
            policy: policy(),
        }
    }

    /// The last step: the vault is written under the new key. When writing fails the vault
    /// stays as it was (old password, old file).
    pub fn apply_rekey(&mut self, new: NewKey) -> Result<(), Error> {
        let old_header = std::mem::replace(&mut self.header, new.header);
        let old_key = std::mem::replace(&mut self.key, new.key);
        if let Err(err) = self.save() {
            self.header = old_header;
            self.key = old_key;
            return Err(err);
        }
        Ok(())
    }
}

/// A new key for a vault, from [`RekeyRequest::derive`]. Never printed.
pub struct NewKey {
    header: Header,
    key: LockedBytes,
}

impl fmt::Debug for NewKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NewKey(<hidden>)")
    }
}

/// See [`Vault::rekey_request`].
pub struct RekeyRequest {
    current: Password,
    new: Password,
    change: FactorChange,
    header: Header,
    key: LockedBytes,
    policy: Policy,
}

impl RekeyRequest {
    /// Checks the current password (and security key) and derives the new key (blocking:
    /// Argon2 twice, the security key up to three times for [`FactorChange::Add`]).
    pub fn derive(self, fido: &dyn Fido2, pin: Option<&Password>) -> Result<NewKey, Error> {
        check_password(&self.new)?;
        let old_answer = match &self.header.fido {
            Some(header) => Some(fido.hmac_secret(&header.credential, &header.salt)?),
            None => None,
        };
        let current = derive(&self.current, &self.header, old_answer.as_ref())?;
        if !current.ct_eq(self.key.as_slice()) {
            return Err(Error::Unlock);
        }
        let (fido_header, answer) = match (self.change, &self.header.fido) {
            (FactorChange::Keep, Some(header)) => (Some(header.clone()), old_answer),
            (FactorChange::Keep, None) | (FactorChange::Remove, _) => (None, None),
            (FactorChange::Add, _) => {
                let (header, answer) = new_fido(fido, pin)?;
                (Some(header), Some(answer))
            }
        };
        let header = Header {
            kdf: self.policy.target,
            salt: random()?,
            fido: fido_header,
        };
        let key = derive(&self.new, &header, answer.as_ref())?;
        Ok(NewKey { header, key })
    }
}

/// A new credential with a random `hmac-secret` salt, and its first answer.
fn new_fido(fido: &dyn Fido2, pin: Option<&Password>) -> Result<(FidoHeader, LockedBytes), Error> {
    let credential = fido.make_credential(pin)?;
    if credential.id.is_empty() || credential.id.len() > fido::CREDENTIAL_ID_MAX {
        return Err(Error::Fido(FidoError::Invalid));
    }
    let salt: [u8; FIDO_SALT_LEN] = random()?;
    let answer = fido.hmac_secret(&credential, &salt)?;
    Ok((FidoHeader { credential, salt }, answer))
}

/// The `[secrets]` settings.
///
/// ```toml
/// [secrets]
/// lock_after_minutes = 10   # the vault locks after this long without use (1 to 720)
/// script_access = "confirm" # the level for scripts: free, confirm, confirm-touch, blocked
/// kdbx_files = []           # KeePass files of the Secrets page: "path" or "path<TAB>key file"
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretSettings {
    pub lock_after_minutes: u32,
    /// The approval level for every script access (`patina secret get`, `patina run`); a
    /// secret's own level applies where it is stricter.
    pub script_access: Approval,
    /// The KeePass files of the Secrets page (see `secret_sources::KdbxFile`); never a password.
    pub kdbx_files: Vec<String>,
}

/// Smallest, default and largest idle time before the vault locks (minutes).
pub const LOCK_MINUTES: (u32, u32, u32) = (1, 10, 720);

impl Default for SecretSettings {
    fn default() -> Self {
        Self {
            lock_after_minutes: LOCK_MINUTES.1,
            script_access: Approval::Confirm,
            kdbx_files: Vec::new(),
        }
    }
}

impl SecretSettings {
    pub fn clamped(mut self) -> Self {
        self.lock_after_minutes = self
            .lock_after_minutes
            .clamp(LOCK_MINUTES.0, LOCK_MINUTES.2);
        self.kdbx_files
            .truncate(crate::modules::secrets::sources::MAX_FILES);
        self
    }

    pub fn idle(&self) -> Duration {
        Duration::from_secs(u64::from(self.clone().clamped().lock_after_minutes) * 60)
    }
}

/// The vault in the running Patina: locked (no [`Vault`]) or unlocked, and when it was last
/// used.
pub struct Secrets {
    path: Option<PathBuf>,
    vault: Option<Vault>,
    last_use: BootTime,
    screen: Option<Box<dyn ScreenLock>>,
    /// An unlock is on its way ([`Secrets::begin_unlock`]): a screen lock meanwhile counts.
    unlocking: bool,
    /// The vault may have changed since the masking got its values ([`Secrets::sync_mask`]).
    mask_stale: bool,
    /// The masking's generation the app last saw ([`Secrets::mask_changed`]).
    mask_seen: u64,
    /// Counts the locks (shared with background reads: a value read for a script is dropped
    /// when the vault locked meanwhile, see [`Secrets::lock_count`]).
    locks: Arc<AtomicU64>,
}

impl Secrets {
    /// Locked; `path` is the vault file (`None`: no vault possible, as in tests).
    pub fn new(path: Option<PathBuf>) -> Secrets {
        Secrets {
            path,
            vault: None,
            last_use: BootTime::now(),
            screen: None,
            unlocking: false,
            mask_stale: false,
            mask_seen: 0,
            locks: Arc::new(AtomicU64::new(0)),
        }
    }

    /// The number of locks so far: it grows the moment the vault locks, so a background read
    /// that started with one number and finds another when it is done knows the vault locked
    /// meanwhile.
    pub fn lock_count(&self) -> Arc<AtomicU64> {
        self.locks.clone()
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Whether there is a vault file.
    pub fn exists(&self) -> bool {
        self.path.as_deref().is_some_and(exists)
    }

    pub fn is_unlocked(&self) -> bool {
        self.vault.is_some()
    }

    /// An unlock starts (Argon2 and the security key run on a thread): the screen lock is
    /// watched from now on, and a lock before [`Secrets::opened`] keeps the vault locked.
    pub fn begin_unlock(&mut self) {
        self.watch_screen();
        // A lock of the screen before this unlock does not count for it, but it locks a vault
        // that is open (the regular check has not seen it yet).
        if self
            .screen
            .as_mut()
            .is_some_and(|screen| screen.locked_since_last())
        {
            self.lock();
        }
        self.unlocking = true;
    }

    fn watch_screen(&mut self) {
        #[cfg(not(any(test, fuzzing)))]
        if self.screen.is_none() {
            self.screen = Some(lock::system_screen_lock());
        }
    }

    /// Takes a vault that was just made or unlocked; starts watching the screen lock. After
    /// [`Secrets::begin_unlock`], a screen lock while the unlock ran wins: the vault is wiped
    /// and stays locked (false).
    pub fn opened(&mut self, vault: Vault) -> bool {
        self.watch_screen();
        let locked = self
            .screen
            .as_mut()
            .is_some_and(|screen| screen.locked_since_last());
        // While the unlock ran, or while a vault was open (not seen yet by the regular check):
        // the screen lock wins.
        let during = std::mem::take(&mut self.unlocking) || self.vault.is_some();
        if locked && during {
            log::info!(
                "secrets: the screen was locked while the vault was unlocked; it stays locked"
            );
            drop(vault);
            self.lock();
            return false;
        }
        // Without `begin_unlock`, a lock of the screen before this unlock does not count.
        self.vault = Some(vault);
        mask::publish(self.vault.as_ref());
        self.mask_stale = false;
        self.touch();
        true
    }

    /// The open vault, for reading (does not count as use).
    pub fn vault(&self) -> Option<&Vault> {
        self.vault.as_ref()
    }

    /// The open vault, for changes (counts as use).
    pub fn vault_mut(&mut self) -> Option<&mut Vault> {
        if self.vault.is_some() {
            self.touch();
            self.mask_stale = true;
        }
        self.vault.as_mut()
    }

    /// After a change through [`Secrets::vault_mut`] (the app calls it after every message):
    /// the masking gets the values as they are now.
    pub fn sync_mask(&mut self) {
        if std::mem::take(&mut self.mask_stale) {
            mask::publish(self.vault.as_ref());
        }
    }

    /// Whether the masking got other values since the last call (the vault's, or ones read from
    /// a password manager): what was kept before may hold one.
    pub fn mask_changed(&mut self) -> bool {
        let generation = mask::generation();
        std::mem::replace(&mut self.mask_seen, generation) != generation
    }

    /// Counts as use: the idle time starts again.
    pub fn touch(&mut self) {
        self.last_use = BootTime::now();
    }

    /// Locks: the key and all values are wiped. True if it was unlocked.
    pub fn lock(&mut self) -> bool {
        let was = self.vault.take().is_some();
        if was {
            self.locks.fetch_add(1, Ordering::SeqCst);
            // Nothing of the values stays in the masking either.
            mask::publish(None);
            self.mask_stale = false;
        }
        was
    }

    /// The regular check while unlocked: locks after the idle time or a screen lock.
    pub fn tick(&mut self, settings: &SecretSettings) -> Option<LockReason> {
        self.tick_at(BootTime::now(), settings.idle())
    }

    fn tick_at(&mut self, now: BootTime, idle: Duration) -> Option<LockReason> {
        self.vault.as_ref()?;
        let reason = lock::due(self.screen.as_deref_mut(), self.last_use, now, idle)?;
        self.lock();
        log::info!("secrets: vault locked ({})", reason.why());
        Some(reason)
    }

    #[cfg(test)]
    pub(crate) fn with_screen(mut self, screen: Box<dyn ScreenLock>) -> Self {
        self.screen = Some(screen);
        self
    }
}

impl Drop for Secrets {
    fn drop(&mut self) {
        self.lock();
    }
}

#[cfg(test)]
mod tests;
