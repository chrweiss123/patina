// SPDX-License-Identifier: GPL-3.0-or-later
//! Quick unlock: opening the vault again after the **idle lock** without the password.
//!
//! The idea in four lines. When the idle time locks the vault, the vault key is sealed
//! (XChaCha20-Poly1305 with a key commitment, like every blob of the vault) under a fresh random
//! 256-bit key `Q`. The sealed blob goes to a file in the private runtime folder
//! (`$XDG_RUNTIME_DIR/patina/`, a RAM disk that is gone after a restart). `Q` goes to a
//! [`KeyHolder`]: the system keyring (mode "keyring") or the TPM 2.0 (mode "tpm", sealed under
//! the state of the platform's secure boot, PCR 7). Neither part alone opens anything, and the
//! password never leaves the unlock dialog.
//!
//! A third part keeps another program of the same user out: the blob is sealed under a key made
//! from `Q` **and a random value that lives only in the memory of this Patina** (locked, wiped,
//! never written anywhere; the process is not dumpable). Files and holder together, which any
//! process of the user can read, open nothing without it.
//!
//! What ends it: using it once (the blob and `Q` are removed first, then used; the next idle
//! lock makes new ones), the expiry (authenticated inside the blob, on the boot clock), a screen
//! lock, a sleep, quitting Patina, a manual lock, the longest time unlocked and any failure.
//! Only the idle lock leaves it. The time of the last *full* unlock travels in the blob, so
//! quick unlock never extends "unlock again after at most N hours".
//!
//! `Q` and the vault key are in wiped, locked memory (`LockedBytes`, `Zeroizing`); nothing here
//! is logged but the mode and the kind of failure.

pub mod blob;
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "the tests use fake holders; the system holders are built by the app outside tests"
    )
)]
#[cfg(not(fuzzing))]
mod keyring;
#[cfg_attr(
    test,
    allow(
        dead_code,
        reason = "the tests use fake holders; the system holders are built by the app outside tests"
    )
)]
mod tpm;

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::super::vault::LockedBytes;
use super::super::vault2::crypto::{hkdf_sha512, random};
use super::super::vault2::Id;
use super::clock::BootTime;
use super::settings::QuickMode;

pub use blob::Reopened;
#[cfg_attr(
    test,
    allow(
        unused_imports,
        reason = "the tests use fake holders; the system holders are built by the app outside tests"
    )
)]
#[cfg(not(fuzzing))]
pub use keyring::KeyringHolder;
#[cfg_attr(
    test,
    allow(
        unused_imports,
        reason = "the tests use fake holders; the system holders are built by the app outside tests"
    )
)]
pub use tpm::TpmHolder;

/// Why quick unlock is not possible (the page says it next to the choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No keyring (Secret Service) on the bus, or it is locked.
    Keyring,
    /// No TPM 2.0, no access to `/dev/tpmrm0` (the user is not in the group `tss`), or the
    /// `tpm2-tools` are not installed.
    Tpm,
    /// No private runtime folder.
    RuntimeDir,
}

impl Unavailable {
    pub fn message(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Unavailable::Keyring => tr("There is no unlocked system keyring."),
            Unavailable::Tpm => tr(
                "No usable TPM 2.0: it needs access to /dev/tpmrm0 (group tss) and the tpm2-tools package.",
            ),
            Unavailable::RuntimeDir => tr("There is no private runtime folder."),
        }
    }
}

/// Why a quick unlock or its preparation failed. Every failure removes what was stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickError {
    Unavailable(Unavailable),
    /// Nothing stored, or it expired.
    Gone,
    /// Stored, but it does not open (changed, another boot, the platform state changed).
    Failed,
}

/// Where `Q` lives. Blocking; nothing here may log or print the key.
pub trait KeyHolder: Send + Sync {
    fn mode(&self) -> QuickMode;
    fn available(&self) -> Result<(), Unavailable>;
    fn put(&self, label: &str, key: &[u8; 32]) -> Result<(), QuickError>;
    /// `Ok(None)`: nothing under this label.
    fn get(&self, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, QuickError>;
    /// Removes it (best effort: a failure is only logged).
    fn delete(&self, label: &str);
}

/// The two halves of quick unlock for one vault.
pub struct QuickStore {
    holder: Box<dyn KeyHolder>,
    dir: Option<PathBuf>,
    /// Random, per process: see the module text.
    binding: LockedBytes,
}

fn label(vault: &Id) -> String {
    vault.iter().map(|b| format!("{b:02x}")).collect()
}

fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|id| id.trim().to_owned())
        .unwrap_or_default()
}

impl QuickStore {
    /// The store of the session: files in the private runtime folder.
    #[cfg(not(test))]
    pub fn system(holder: Box<dyn KeyHolder>) -> QuickStore {
        let dir = crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR")).ok();
        QuickStore::new(holder, dir)
    }

    /// With the blob files in `dir` (tests).
    #[cfg(test)]
    pub fn in_dir(holder: Box<dyn KeyHolder>, dir: &Path) -> QuickStore {
        QuickStore::new(holder, Some(dir.to_owned()))
    }

    /// Without random numbers there is no binding and so no quick unlock (no folder).
    fn new(holder: Box<dyn KeyHolder>, dir: Option<PathBuf>) -> QuickStore {
        let binding = random::<32>().map(Zeroizing::new);
        QuickStore {
            holder,
            dir: dir.filter(|_| binding.is_ok()),
            binding: LockedBytes::from_slice(binding.as_deref().map_or(&[0; 32], |b| b)),
        }
    }

    /// The key the blob is sealed under: `Q` bound to this process.
    fn sealing_key(&self, q: &[u8; 32]) -> Zeroizing<[u8; 32]> {
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf_sha512(
            self.binding.as_slice(),
            q,
            &[b"patina quick unlock binding v1\0"],
            &mut *key,
        );
        key
    }

    pub fn mode(&self) -> QuickMode {
        self.holder.mode()
    }

    pub fn available(&self) -> Result<(), Unavailable> {
        if self.dir.is_none() {
            return Err(Unavailable::RuntimeDir);
        }
        self.holder.available()
    }

    fn file(&self, vault: &Id) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join(format!("quick-{}", label(vault))))
    }

    /// Seals the vault key for a later quick unlock that ends at `expires`.
    pub fn store(
        &self,
        vault: &Id,
        vault_key: &LockedBytes,
        full_unlock: BootTime,
        expires: BootTime,
    ) -> Result<(), QuickError> {
        self.available().map_err(QuickError::Unavailable)?;
        let result = self.store_inner(vault, vault_key, full_unlock, expires);
        if result.is_err() {
            self.clear(vault);
        }
        result
    }

    fn store_inner(
        &self,
        vault: &Id,
        vault_key: &LockedBytes,
        full_unlock: BootTime,
        expires: BootTime,
    ) -> Result<(), QuickError> {
        let path = self.file(vault).ok_or(QuickError::Failed)?;
        if vault_key.as_slice().len() != 32 {
            return Err(QuickError::Failed);
        }
        let q: Zeroizing<[u8; 32]> = Zeroizing::new(random().map_err(|_| QuickError::Failed)?);
        let file = blob::seal(
            &self.sealing_key(&q),
            vault,
            vault_key.as_slice(),
            full_unlock,
            expires,
            &boot_id(),
        )
        .ok_or(QuickError::Failed)?;
        self.holder.put(&label(vault), &q)?;
        write_atomic(&path, &file).map_err(|_| QuickError::Failed)
    }

    /// When a stored quick unlock ends (the header of the file only: for the page; the real
    /// check is [`QuickStore::take`]).
    pub fn expires(&self, vault: &Id) -> Option<BootTime> {
        let bytes = read_private(&self.file(vault)?).ok()?;
        blob::expiry(&bytes).map(BootTime::from_secs)
    }

    /// Uses it up: the file and `Q` are removed first, then opened. `Gone` when nothing is
    /// stored or it expired; `Failed` for everything else (the platform state changed, a
    /// changed file, another boot).
    pub fn take(&self, vault: &Id, now: BootTime) -> Result<Reopened, QuickError> {
        self.available().map_err(QuickError::Unavailable)?;
        let path = self.file(vault).ok_or(QuickError::Failed)?;
        let file = read_private(&path);
        let q = self.holder.get(&label(vault));
        // Single use, whatever follows.
        self.clear(vault);
        let file = file.map_err(|_| QuickError::Gone)?;
        let q = q?.ok_or(QuickError::Gone)?;
        blob::open(&file, &self.sealing_key(&q), vault, now, &boot_id()).map_err(|err| match err {
            blob::BlobError::Gone => QuickError::Gone,
            blob::BlobError::Failed => QuickError::Failed,
        })
    }

    /// Removes what an earlier Patina left (a crash): every blob file of this folder and its
    /// holder keys.
    pub fn clear_all(&self) {
        let Some(dir) = &self.dir else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("quick-") else {
                continue;
            };
            let label = rest.split('.').next().unwrap_or(rest);
            if label.len() == 32 && label.bytes().all(|b| b.is_ascii_hexdigit()) {
                self.holder.delete(label);
            }
            let _ = std::fs::remove_file(entry.path());
        }
    }

    /// Removes both halves.
    pub fn clear(&self, vault: &Id) {
        if let Some(path) = self.file(vault) {
            let _ = std::fs::remove_file(path);
        }
        self.holder.delete(&label(vault));
    }
}

/// Reads a file of ours: a regular file, not a link, at most 1 KiB.
fn read_private(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(crate::logging::NO_FOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    file.by_ref().take(1024).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Writes through a new file of mode 600 and renames it into place.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".new");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    crate::config::write_new(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

#[cfg(test)]
pub mod fake {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A holder in memory; the test can make it unavailable or fail.
    #[derive(Clone)]
    pub struct MemoryHolder {
        pub mode: QuickMode,
        pub keys: Arc<Mutex<HashMap<String, [u8; 32]>>>,
        pub unavailable: Arc<Mutex<Option<Unavailable>>>,
        /// `get` fails as if the platform state had changed.
        pub refuse: Arc<Mutex<bool>>,
    }

    impl MemoryHolder {
        pub fn new(mode: QuickMode) -> MemoryHolder {
            MemoryHolder {
                mode,
                keys: Arc::default(),
                unavailable: Arc::default(),
                refuse: Arc::default(),
            }
        }
    }

    impl KeyHolder for MemoryHolder {
        fn mode(&self) -> QuickMode {
            self.mode
        }

        fn available(&self) -> Result<(), Unavailable> {
            self.unavailable.lock().unwrap().map_or(Ok(()), Err)
        }

        fn put(&self, label: &str, key: &[u8; 32]) -> Result<(), QuickError> {
            self.keys.lock().unwrap().insert(label.to_owned(), *key);
            Ok(())
        }

        fn get(&self, label: &str) -> Result<Option<Zeroizing<[u8; 32]>>, QuickError> {
            if *self.refuse.lock().unwrap() {
                return Err(QuickError::Failed);
            }
            Ok(self
                .keys
                .lock()
                .unwrap()
                .get(label)
                .map(|k| Zeroizing::new(*k)))
        }

        fn delete(&self, label: &str) {
            self.keys.lock().unwrap().remove(label);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::MemoryHolder;
    use super::*;

    const ID: Id = [7; 16];

    fn store(dir: &Path) -> (QuickStore, MemoryHolder) {
        let holder = MemoryHolder::new(QuickMode::Keyring);
        (QuickStore::in_dir(Box::new(holder.clone()), dir), holder)
    }

    fn key() -> LockedBytes {
        LockedBytes::from_slice(&[0x42; 32])
    }

    #[test]
    fn a_stored_key_comes_back_once_with_the_time_of_the_full_unlock() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        store
            .store(
                &ID,
                &key(),
                BootTime::from_secs(100),
                BootTime::from_secs(500),
            )
            .unwrap();
        assert_eq!(store.expires(&ID), Some(BootTime::from_secs(500)));
        // Neither half alone holds the key in the clear.
        let file = std::fs::read(dir.path().join(format!("quick-{}", label(&ID)))).unwrap();
        assert!(!file.windows(32).any(|w| w == [0x42; 32]));
        assert!(!holder
            .keys
            .lock()
            .unwrap()
            .values()
            .any(|k| *k == [0x42; 32]));
        let back = store.take(&ID, BootTime::from_secs(300)).unwrap();
        assert_eq!(back.vault_key.as_slice(), &[0x42; 32]);
        assert_eq!(back.full_unlock, BootTime::from_secs(100));
        // Used up.
        assert_eq!(
            store.take(&ID, BootTime::from_secs(301)).err(),
            Some(QuickError::Gone)
        );
        assert!(holder.keys.lock().unwrap().is_empty());
    }

    #[test]
    fn another_process_with_both_halves_opens_nothing() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        store
            .store(
                &ID,
                &key(),
                BootTime::from_secs(1),
                BootTime::from_secs(500),
            )
            .unwrap();
        // A second program of the user: same folder, same holder, but not this process's value.
        let (stranger, _) = self::store(dir.path());
        let stranger = QuickStore {
            holder: Box::new(holder.clone()),
            ..stranger
        };
        assert_eq!(
            stranger.take(&ID, BootTime::from_secs(2)).err(),
            Some(QuickError::Failed)
        );
        assert!(holder.keys.lock().unwrap().is_empty(), "and it was used up");
    }

    #[test]
    fn an_expired_key_is_gone_and_removed() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        store
            .store(&ID, &key(), BootTime::from_secs(1), BootTime::from_secs(10))
            .unwrap();
        assert_eq!(
            store.take(&ID, BootTime::from_secs(10)).err(),
            Some(QuickError::Gone)
        );
        assert!(holder.keys.lock().unwrap().is_empty());
        assert!(store.expires(&ID).is_none());
    }

    #[test]
    fn a_changed_file_or_a_wrong_holder_key_fails_and_removes_everything() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        let path = dir.path().join(format!("quick-{}", label(&ID)));
        for at in [0, 5, 13, 40, 90] {
            store
                .store(
                    &ID,
                    &key(),
                    BootTime::from_secs(1),
                    BootTime::from_secs(1000),
                )
                .unwrap();
            let mut bytes = std::fs::read(&path).unwrap();
            let at = at.min(bytes.len() - 1);
            bytes[at] ^= 1;
            std::fs::write(&path, bytes).unwrap();
            assert!(
                store.take(&ID, BootTime::from_secs(2)).is_err(),
                "byte {at}"
            );
            assert!(!path.exists() && holder.keys.lock().unwrap().is_empty());
        }
        // The platform refuses (a TPM whose state changed).
        store
            .store(
                &ID,
                &key(),
                BootTime::from_secs(1),
                BootTime::from_secs(1000),
            )
            .unwrap();
        *holder.refuse.lock().unwrap() = true;
        assert_eq!(
            store.take(&ID, BootTime::from_secs(2)).err(),
            Some(QuickError::Failed)
        );
        assert!(!path.exists());
        // Another vault's blob does not open here: the id is bound in.
        let (store, _) = self::store(dir.path());
        store
            .store(
                &ID,
                &key(),
                BootTime::from_secs(1),
                BootTime::from_secs(1000),
            )
            .unwrap();
        let other: Id = [8; 16];
        std::fs::copy(&path, dir.path().join(format!("quick-{}", label(&other)))).unwrap();
        assert!(store.take(&other, BootTime::from_secs(2)).is_err());
    }

    #[test]
    fn nothing_is_stored_when_the_holder_is_unavailable() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        *holder.unavailable.lock().unwrap() = Some(Unavailable::Keyring);
        assert_eq!(
            store
                .store(&ID, &key(), BootTime::from_secs(1), BootTime::from_secs(9))
                .err(),
            Some(QuickError::Unavailable(Unavailable::Keyring))
        );
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    }

    #[test]
    fn clear_removes_both_halves() {
        let dir = crate::test_dir::TempDir::new();
        let (store, holder) = store(dir.path());
        store
            .store(&ID, &key(), BootTime::from_secs(1), BootTime::from_secs(9))
            .unwrap();
        store.clear(&ID);
        assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
        assert!(holder.keys.lock().unwrap().is_empty());
    }
}
