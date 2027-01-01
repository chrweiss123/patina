// SPDX-License-Identifier: GPL-3.0-or-later
//! The vault: an unlocked vault file with its entries, and everything that changes it.
//! See docs/vault-format.md for the file, the keys, and what each operation costs.
//!
//! Every change is made on copies and installed only after the file was written, so a failed
//! write leaves the vault object as it was. Writing one file at a time is guaranteed by
//! `<vault>.lock`, and a write is refused when the file is not the one this vault last
//! read or wrote ([`Error::ChangedElsewhere`]).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use zeroize::Zeroizing;

use super::super::vault::{ct_eq, Entry, LockedBytes, NewEntry, Password, SecretName};
use super::aead::Cipher;
use super::counter::{CounterError, CounterStore, Mark};
use super::crypto::{random, KEY_LEN};
use super::format::{
    self, FactorKind, Id, Parsed, Preamble, SlotHeader, SlotKind, State, MAX_LABEL, MAX_LOCKS,
};
use super::harden::{self, Hardening};
use super::image::{self, Entries};
use super::kdf::{self, KdfParams, Policy, SALT_LEN};
use super::keyfile::{self, Keys, KeysError};
use super::locks::{self, FactorSource, NewFactor};
use super::recovery::RecoveryCode;
use super::store;
use super::{Error, MIN_PASSWORD_CHARS};

/// What a vault needs from its surroundings: the limits of the key derivation and the place the
/// rollback counter is kept.
#[derive(Clone)]
pub struct Env {
    pub policy: Policy,
    pub counters: Arc<dyn CounterStore>,
}

impl Env {
    pub fn new(policy: Policy, counters: Arc<dyn CounterStore>) -> Env {
        Env { policy, counters }
    }

    /// The real limits and the keyring of the session.
    #[cfg(not(any(test, fuzzing)))]
    pub fn system() -> Env {
        Env::new(
            Policy::CURRENT,
            Arc::new(super::counter::SecretServiceCounters::session()),
        )
    }
}

/// The environment of app-level tests: small limits, a counter in memory.
#[cfg(test)]
pub fn test_env() -> Env {
    Env::new(
        Policy {
            floor: KdfParams {
                mem_kib: 64,
                passes: 1,
                lanes: 1,
            },
            ceiling: KdfParams {
                mem_kib: 4096,
                passes: 4,
                lanes: 4,
            },
        },
        Arc::new(super::counter::MemoryCounters::default()),
    )
}

/// The vault file in Patina's data folder (next to the version 1 vault, which stays).
pub fn default_path() -> Option<PathBuf> {
    crate::plugin::data_dir().map(|dir| dir.join("secrets").join("vault2"))
}

/// How a vault is opened.
pub enum Credential<'a> {
    /// The password, and the source of the second factors its locks may need.
    Password {
        password: &'a Password,
        factors: &'a dyn FactorSource,
    },
    Recovery(&'a RecoveryCode),
    /// The vault key itself, from a quick unlock (see `session/quick`). The seal and every
    /// record still have to verify under it. No password session follows: changes that need
    /// the password ask for it ([`Error::PasswordNeeded`]).
    VaultKey(&'a LockedBytes),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct OpenOptions {
    /// Open a file that is older than the counter in the keyring (or has weaker parameters
    /// than the keyring remembers): a vault restored from a backup on purpose.
    pub accept_older: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ChangeOptions {
    /// The new parameters may be weaker than the vault has had (lowers the mark on purpose).
    pub allow_weaker: bool,
    /// Locks whose second factor is not available are dropped instead of refusing the change.
    pub drop_unavailable: bool,
    /// `rekey`: a recovery lock (with a new code) also when the vault had none.
    pub recovery: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Sealing the entries (done/total entries).
    Encrypt,
    /// Reading the new file back (0/total, then total/total).
    Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
}

/// Whether the rollback counter lives in the keyring too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyringState {
    /// The keyring has it (counter shown).
    Present(u64),
    /// No keyring (or locked): only the file protects against an old copy. The UI shows a
    /// warning.
    Missing(CounterError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryLock {
    /// The vault key's pages are locked into RAM.
    Locked,
    /// The limit of locked memory was reached; the key is wiped on lock but may be swapped.
    NotLocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockType {
    Password,
    PasswordWithFactor(FactorKind),
    Recovery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockInfo {
    pub id: Id,
    pub label: String,
    pub created: i64,
    pub kind: LockType,
    pub kdf: Option<KdfParams>,
}

/// What the Protection page shows.
#[derive(Clone, Debug)]
pub struct Status {
    #[cfg(test)]
    pub vault_id: Id,
    pub cipher: Cipher,
    pub locks: Vec<LockInfo>,
    #[cfg(test)]
    pub counter: u64,
    /// The strongest key derivation (memory in KiB, passes) the vault has had.
    #[cfg(test)]
    pub mark_mem_kib: u32,
    #[cfg(test)]
    pub mark_passes: u32,
    pub keyring: KeyringState,
    pub memory_lock: MemoryLock,
    pub hardening: Hardening,
}

pub struct RekeyReport {
    /// A new recovery code, if the vault had one (the old one is void).
    pub recovery_code: Option<RecoveryCode>,
    /// Locks that were dropped because their factor was not available.
    pub dropped: Vec<Id>,
    /// The copy of the old file (`<vault>.prev`, which opens with the old key and password)
    /// could not be removed: the user has to.
    pub old_copy_left: bool,
    /// The keys of KeePass files (`<vault>.kdbx-keys`) could not be sealed under the new
    /// vault key: their file is removed (it would stay readable with the old key, which is
    /// void now) and the KeePass files are unlocked by hand once more.
    pub keys_not_moved: bool,
}

/// The Argon2id output of the password this vault was opened with (so adding a key needs no
/// second password prompt); wiped with the vault.
pub(super) struct Session {
    argon: LockedBytes,
    salt: [u8; SALT_LEN],
    kdf: KdfParams,
}

/// The locks of a vault: header and sealed vault key.
pub(super) type Slots = Vec<(SlotHeader, Vec<u8>)>;

/// An unlocked vault. Dropping it locks it: the vault key and every value are wiped.
pub struct Vault {
    pub(super) env: Env,
    pub(super) path: PathBuf,
    pub(super) preamble: Preamble,
    pub(super) state: State,
    pub(super) slots: Vec<(SlotHeader, Vec<u8>)>,
    pub(super) vk: LockedBytes,
    pub(super) entries: Entries,
    /// SHA-256 of the file as this vault last read or wrote it (`None`: no file yet).
    pub(super) digest: Option<[u8; 32]>,
    pub(super) session: Option<Session>,
    /// Opened with the vault key of a quick unlock: nobody typed the password for this session,
    /// so a change that needs it asks for it ([`Vault::confirm_password`]).
    pub(super) by_key: bool,
    pub(super) keyring: KeyringState,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("entries", &self.entries.len())
            .field("locks", &self.slots.len())
            .finish_non_exhaustive()
    }
}

pub(super) fn now_unix() -> i64 {
    i64::try_from(crate::clock::now_secs()).unwrap_or(i64::MAX)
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

fn check_label(label: &str) -> Result<(), Error> {
    if label.len() > MAX_LABEL || label.chars().any(char::is_control) {
        return Err(Error::Entry(
            super::super::vault::EntryError::ControlCharacter,
        ));
    }
    Ok(())
}

/// A factor with a longer description than a lock holds would be written but never read back:
/// the vault would not open again. (The security key's own limit, 900 bytes of credential id,
/// is checked where a key is enrolled or taken over.)
fn check_factor(factor: Option<&NewFactor>) -> Result<(), Error> {
    match factor {
        Some(factor)
            if !(1..=format::MAX_DESCRIPTOR).contains(&factor.reference.descriptor.len()) =>
        {
            Err(Error::FactorTooLong)
        }
        _ => Ok(()),
    }
}

fn password_kdf(slots: &[(SlotHeader, Vec<u8>)]) -> impl Iterator<Item = (&SlotHeader, KdfParams)> {
    slots.iter().filter_map(|(header, _)| match &header.kind {
        SlotKind::Password { kdf, .. } => Some((header, *kdf)),
        SlotKind::Recovery => None,
    })
}

/// The mark a set of locks asks for: the weakest of their parameters (all password locks of a
/// vault are written together, so they are equal).
fn weakest(slots: &[(SlotHeader, Vec<u8>)]) -> Option<(u32, u32)> {
    password_kdf(slots)
        .map(|(_, k)| (k.mem_kib, k.passes))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
}

pub(super) fn same_entries(a: &Entries, b: &Entries) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|((na, (ia, ea)), (nb, (ib, eb)))| {
            na == nb
                && ia == ib
                && ct_eq(ea.value.as_bytes(), eb.value.as_bytes())
                && ea.user() == eb.user()
                && ea.note() == eb.note()
                && ea.approval == eb.approval
                && ea.created == eb.created
                && ea.changed == eb.changed
                && ea.used_in == eb.used_in
        })
}

/// The result of opening a file.
pub(super) struct Opened {
    pub preamble: Preamble,
    pub state: State,
    pub slots: Vec<(SlotHeader, Vec<u8>)>,
    pub vk: LockedBytes,
    pub entries: Entries,
    pub session: Option<Session>,
    /// Keys of KeePass files that an earlier development build kept as entries of the vault
    /// (see [`take_legacy_keys`]).
    pub legacy: Keys,
}

/// Development builds of 3.2 kept the key of a KeePass file as the entry `_kdbx.<hash>`, which
/// a Patina 3.1 reports as a damaged vault. Such entries are taken out of `entries` here (the
/// next write of the vault leaves them out of the file) and returned to be moved to the key
/// file ([`Vault::adopt_kdbx_keys`]).
fn take_legacy_keys(entries: &mut Entries) -> Keys {
    let legacy: Vec<SecretName> = entries
        .keys()
        .filter(|name| name.as_str().starts_with("_kdbx."))
        .cloned()
        .collect();
    let mut keys = Keys::new();
    for name in legacy {
        let Some((_, entry)) = entries.remove(&name) else {
            continue;
        };
        let id = name.as_str().replacen("_kdbx.", "kdbx:", 1);
        if let Ok(key) = <[u8; KEY_LEN]>::try_from(entry.value.as_bytes()) {
            keys.insert(id, Zeroizing::new(key));
        }
    }
    keys
}

/// Opens the bytes of a file with a credential: the key from a lock, the seal, the entries and the
/// checks of the authenticated state against the parameters of the locks.
pub(super) fn open_bytes(
    file: &[u8],
    env: &Env,
    credential: &Credential<'_>,
) -> Result<Opened, Error> {
    let parsed = format::parse(file, &env.policy)?;
    let (vk, session) = unwrap_vault_key(&parsed, env, credential)?;
    let mut entries = image::open_records(&parsed, &vk)?;
    let legacy = take_legacy_keys(&mut entries);
    // Authenticated now: no lock may be weaker than the vault ever had (without the user's say).
    let state = parsed.state;
    for slot in &parsed.slots {
        if let SlotKind::Password { kdf, .. } = &slot.header.kind {
            if kdf.mem_kib < state.mark_mem_kib || kdf.passes < state.mark_passes {
                return Err(Error::Downgrade);
            }
        }
    }
    let slots = parsed
        .slots
        .iter()
        .map(|slot| (slot.header.clone(), slot.sealed.to_vec()))
        .collect();
    Ok(Opened {
        preamble: parsed.preamble,
        state,
        slots,
        vk,
        entries,
        session,
        legacy,
    })
}

fn unwrap_vault_key(
    parsed: &Parsed<'_>,
    env: &Env,
    credential: &Credential<'_>,
) -> Result<(LockedBytes, Option<Session>), Error> {
    let preamble = &parsed.preamble;
    match credential {
        Credential::VaultKey(vk) => {
            if vk.len() != KEY_LEN {
                return Err(Error::Unlock);
            }
            Ok((LockedBytes::from_slice(vk.as_slice()), None))
        }
        Credential::Recovery(code) => {
            let slot = parsed
                .slots
                .iter()
                .find(|slot| slot.header.kind == SlotKind::Recovery)
                .ok_or(Error::Unlock)?;
            let key = locks::recovery_key(code, &preamble.vault_id, &slot.header.id);
            let vk = locks::unwrap(
                preamble,
                slot.header_bytes,
                &slot.header.id,
                &key,
                slot.sealed,
            )?;
            Ok((vk, None))
        }
        Credential::Password { password, factors } => {
            // Locks without a factor first: nobody has to touch a key for them.
            let mut order: Vec<_> = parsed
                .slots
                .iter()
                .filter(|slot| matches!(slot.header.kind, SlotKind::Password { .. }))
                .collect();
            order.sort_by_key(|slot| locks::factor_of(&slot.header.kind).is_some());
            let mut cache: Vec<([u8; SALT_LEN], KdfParams, LockedBytes)> = Vec::new();
            let mut factor_error = None;
            let mut tried = false;
            for slot in order {
                let SlotKind::Password {
                    kdf: params,
                    salt,
                    factor,
                } = &slot.header.kind
                else {
                    continue;
                };
                let secret = match factor {
                    None => None,
                    Some(factor) => match factors.secret(factor) {
                        Ok(secret) => Some(secret),
                        Err(err) => {
                            factor_error = Some(err);
                            continue;
                        }
                    },
                };
                let at = match cache.iter().position(|(s, p, _)| s == salt && p == params) {
                    Some(at) => at,
                    None => {
                        cache.push((
                            *salt,
                            *params,
                            kdf::derive(password, salt, *params, &env.policy)?,
                        ));
                        cache.len() - 1
                    }
                };
                tried = true;
                let key = locks::password_key(
                    &cache[at].2,
                    secret.as_ref(),
                    &preamble.vault_id,
                    &slot.header.id,
                );
                if let Ok(vk) = locks::unwrap(
                    preamble,
                    slot.header_bytes,
                    &slot.header.id,
                    &key,
                    slot.sealed,
                ) {
                    let (salt, kdf, argon) = cache.swap_remove(at);
                    return Ok((vk, Some(Session { argon, salt, kdf })));
                }
            }
            match factor_error {
                Some(err) if !tried => Err(Error::Factor(err)),
                _ => Err(Error::Unlock),
            }
        }
    }
}

/// What the keyring knows, as the status shows it.
pub(super) fn keyring_read(env: &Env, vault_id: &Id) -> (KeyringState, Option<Mark>) {
    match env.counters.get(vault_id) {
        Ok(Some(mark)) => (KeyringState::Present(mark.counter), Some(mark)),
        Ok(None) => (KeyringState::Present(0), None),
        Err(err) => (KeyringState::Missing(err), None),
    }
}

pub(super) enum MarkRule {
    /// The mark only rises.
    Raise,
    /// The mark becomes what the locks have (the user lowered the protection on purpose).
    Reset,
}

impl Vault {
    /// Makes a new vault at `path` with a password lock (and the factor, if given) and a recovery
    /// lock. Blocking (Argon2id). Returns the vault and the recovery code, which is shown once.
    pub fn create(
        env: Env,
        path: &Path,
        password: &Password,
        cipher: Cipher,
        kdf: KdfParams,
        factor: Option<NewFactor>,
        label: &str,
    ) -> Result<(Vault, RecoveryCode), Error> {
        harden::apply();
        check_password(password)?;
        check_label(label)?;
        check_factor(factor.as_ref())?;
        if std::fs::symlink_metadata(path).is_ok() {
            return Err(Error::Exists);
        }
        let preamble = Preamble {
            vault_id: random()?,
            cipher,
        };
        let vk = LockedBytes::from_slice(&Zeroizing::new(random::<KEY_LEN>()?)[..]);
        let salt: [u8; SALT_LEN] = random()?;
        let argon = kdf::derive(password, &salt, kdf, &env.policy)?;
        let header = SlotHeader {
            id: random()?,
            created: now_unix(),
            label: label.to_owned(),
            kind: SlotKind::Password {
                kdf,
                salt,
                factor: factor.as_ref().map(|f| f.reference.clone()),
            },
        };
        let sealed = locks::new_password_slot(
            &preamble,
            &header,
            &argon,
            factor.as_ref().map(|f| &f.secret),
            &vk,
        )?;
        let code = RecoveryCode::generate()?;
        let recovery = recovery_slot(&preamble, &code, &vk)?;
        let mut vault = Vault {
            env,
            path: path.to_owned(),
            preamble,
            state: State {
                counter: 0,
                mark_mem_kib: kdf.mem_kib,
                mark_passes: kdf.passes,
                entries: 0,
                locks: 0,
            },
            slots: vec![(header, sealed), recovery],
            vk,
            entries: Entries::new(),
            digest: None,
            session: Some(Session { argon, salt, kdf }),
            by_key: false,
            keyring: KeyringState::Present(0),
        };
        // A file that appeared while the key derivation ran is another vault (or a damaged one):
        // it stays, and the user is told that a vault exists.
        vault.save().map_err(|err| match err {
            Error::ChangedElsewhere => Error::Exists,
            other => other,
        })?;
        Ok((vault, code))
    }

    /// Opens the vault at `path` (blocking: Argon2id, and the security key if a lock needs one).
    pub fn open(
        env: Env,
        path: &Path,
        credential: Credential<'_>,
        options: OpenOptions,
    ) -> Result<Vault, Error> {
        harden::apply();
        let file = store::read_file(path)?;
        let opened = open_bytes(&file, &env, &credential)?;
        let (keyring, remembered) = keyring_read(&env, &opened.preamble.vault_id);
        if let Some(mark) = remembered {
            if !options.accept_older {
                if opened.state.counter < mark.counter {
                    return Err(Error::Rollback {
                        file: opened.state.counter,
                        keyring: mark.counter,
                    });
                }
                if opened.state.mark_mem_kib < mark.mem_kib
                    || opened.state.mark_passes < mark.passes
                {
                    return Err(Error::Downgrade);
                }
            }
        }
        let vault = Vault {
            env,
            path: path.to_owned(),
            preamble: opened.preamble,
            state: opened.state,
            slots: opened.slots,
            vk: opened.vk,
            entries: opened.entries,
            digest: Some(store::sha256(&file)),
            session: opened.session,
            by_key: matches!(credential, Credential::VaultKey(_)),
            keyring,
        };
        // A keyring that has not seen this vault (or an older state of it) learns it now.
        if remembered.is_none_or(|m| m.counter < vault.state.counter) {
            vault.remember(vault.state);
        }
        vault.adopt_kdbx_keys(opened.legacy);
        Ok(vault)
    }

    /// Tells the keyring the state just written or read (failures are only a flag).
    fn remember(&self, state: State) {
        let mark = Mark {
            counter: state.counter,
            mem_kib: state.mark_mem_kib,
            passes: state.mark_passes,
        };
        if let Err(err) = self.env.counters.set(&self.preamble.vault_id, mark) {
            log::warn!("secrets: the rollback counter could not be saved in the keyring ({err:?})");
        }
    }

    // ----- reading ---------------------------------------------------------------------------

    /// The entries, sorted by name.
    pub fn entries(&self) -> impl Iterator<Item = (&SecretName, &Entry)> {
        self.entries
            .iter()
            .filter(|(name, _)| !name.is_reserved())
            .map(|(name, (_, entry))| (name, entry))
    }

    pub fn get(&self, name: &SecretName) -> Option<&Entry> {
        if name.is_reserved() {
            return None;
        }
        self.entries.get(name).map(|(_, entry)| entry)
    }

    pub fn len(&self) -> usize {
        self.entries().count()
    }

    pub fn is_empty(&self) -> bool {
        self.entries().next().is_none()
    }

    /// The second factors the password locks name (a lock with a key file or a security key).
    pub fn factors(&self) -> Vec<format::FactorRef> {
        self.slots
            .iter()
            .filter_map(|(header, _)| locks::factor_of(&header.kind).cloned())
            .collect()
    }

    pub fn vault_id(&self) -> Id {
        self.preamble.vault_id
    }

    /// A copy of the vault key (locked memory) for a quick unlock; handed to `session/quick`
    /// only, at the idle lock.
    pub(crate) fn vault_key(&self) -> LockedBytes {
        LockedBytes::from_slice(self.vk.as_slice())
    }

    pub fn status(&self) -> Status {
        Status {
            #[cfg(test)]
            vault_id: self.preamble.vault_id,
            cipher: self.preamble.cipher,
            locks: self.slots.iter().map(|(h, _)| lock_info(h)).collect(),
            #[cfg(test)]
            counter: self.state.counter,
            #[cfg(test)]
            mark_mem_kib: self.state.mark_mem_kib,
            #[cfg(test)]
            mark_passes: self.state.mark_passes,
            keyring: self.keyring,
            memory_lock: if self.vk.is_locked() {
                MemoryLock::Locked
            } else {
                MemoryLock::NotLocked
            },
            hardening: harden::apply(),
        }
    }

    // ----- writing ---------------------------------------------------------------------------

    /// Adds or replaces the secret `name`; written at once. `created` is kept when it exists.
    pub fn put(&mut self, name: SecretName, new: NewEntry) -> Result<(), Error> {
        if name.is_reserved() {
            return Err(Error::NameTaken);
        }
        self.put_any(name, new)
    }

    /// Replaces the secret `old` by `new` under the name `name` (another case of the same
    /// name, or another name) in one write: a failing write leaves `old` as it was, never
    /// neither of the two. `created` is kept.
    pub fn put_renamed(
        &mut self,
        old: &SecretName,
        name: SecretName,
        new: NewEntry,
    ) -> Result<(), Error> {
        if old.is_reserved() || name.is_reserved() {
            return Err(Error::NameTaken);
        }
        if !self.entries.contains_key(old) {
            return Err(Error::NoVault);
        }
        self.put_as(Some(old), name, new)
    }

    fn put_any(&mut self, name: SecretName, new: NewEntry) -> Result<(), Error> {
        self.put_as(None, name, new)
    }

    fn put_as(
        &mut self,
        old: Option<&SecretName>,
        name: SecretName,
        new: NewEntry,
    ) -> Result<(), Error> {
        let new = new.validated().map_err(Error::Entry)?;
        // The secret that is replaced may share the name (in any case); no other one may.
        let own = old.unwrap_or(&name);
        if self
            .entries
            .keys()
            .any(|other| other != own && other.same_ignoring_case(&name))
        {
            return Err(Error::NameTaken);
        }
        let now = now_unix();
        let (id, created) = match self.entries.get(old.unwrap_or(&name)) {
            Some((id, old)) => (*id, old.created),
            None => (random()?, now),
        };
        let entry = Entry {
            value: new.value,
            user: new.user.map(Zeroizing::new),
            note: Zeroizing::new(new.note),
            approval: new.approval,
            created,
            changed: now,
            used_in: new.used_in,
        };
        self.change_entries(|entries| {
            if let Some(old) = old {
                entries.remove(old);
            }
            entries.insert(name, (id, entry));
        })
    }

    /// Removes a secret; `false` if there was none.
    pub fn remove(&mut self, name: &SecretName) -> Result<bool, Error> {
        if name.is_reserved() {
            return Ok(false);
        }
        self.remove_any(name)
    }

    fn remove_any(&mut self, name: &SecretName) -> Result<bool, Error> {
        if !self.entries.contains_key(name) {
            return Ok(false);
        }
        self.change_entries(|entries| {
            entries.remove(name);
        })?;
        Ok(true)
    }

    /// Imports entries as they are (times kept); used by the import of the version 1 vault.
    pub(super) fn import(
        &mut self,
        entries: BTreeMap<SecretName, Entry>,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), Error> {
        let mut with_ids = Entries::new();
        for (name, entry) in entries {
            with_ids.insert(name, (random()?, entry));
        }
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &self.slots,
            &with_ids,
            MarkRule::Raise,
            progress,
        )?;
        self.install(written, None, None, with_ids);
        Ok(())
    }

    fn change_entries(&mut self, change: impl FnOnce(&mut Entries)) -> Result<(), Error> {
        let mut entries = clone_entries(&self.entries);
        change(&mut entries);
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &self.slots,
            &entries,
            MarkRule::Raise,
            &mut |_| {},
        )?;
        self.install(written, None, None, entries);
        Ok(())
    }

    fn save(&mut self) -> Result<(), Error> {
        let entries = clone_entries(&self.entries);
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &self.slots,
            &entries,
            MarkRule::Raise,
            &mut |_| {},
        )?;
        self.install(written, None, None, entries);
        Ok(())
    }

    pub(super) fn install(
        &mut self,
        written: Written,
        preamble: Option<Preamble>,
        slots: Option<Vec<(SlotHeader, Vec<u8>)>>,
        entries: Entries,
    ) {
        self.state = written.state;
        self.digest = Some(written.digest);
        self.keyring = written.keyring;
        self.entries = entries;
        if let Some(preamble) = preamble {
            self.preamble = preamble;
        }
        if let Some(slots) = slots {
            self.slots = slots;
        }
    }

    /// Builds and writes the file for the given parts; nothing of `self` changes.
    pub(super) fn write_out(
        &self,
        preamble: &Preamble,
        vk: &LockedBytes,
        slots: &[(SlotHeader, Vec<u8>)],
        entries: &Entries,
        rule: MarkRule,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Written, Error> {
        // One writer at a time (another Patina): the check and the write under one lock.
        let _lock = store::writer_lock(&self.path)?;
        let current = match store::read_file(&self.path) {
            Ok(bytes) => Some(store::sha256(&bytes)),
            Err(Error::NoVault) => None,
            Err(err) => return Err(err),
        };
        if current != self.digest {
            return Err(Error::ChangedElsewhere);
        }
        let (keyring, remembered) = keyring_read(&self.env, &preamble.vault_id);
        let counter = self
            .state
            .counter
            .max(remembered.map_or(0, |m| m.counter))
            .checked_add(1)
            .ok_or(Error::Full)?;
        let (weak_mem, weak_passes) =
            weakest(slots).unwrap_or((self.state.mark_mem_kib, self.state.mark_passes));
        let (mark_mem_kib, mark_passes) = match rule {
            MarkRule::Raise => (
                self.state.mark_mem_kib.max(weak_mem),
                self.state.mark_passes.max(weak_passes),
            ),
            MarkRule::Reset => (weak_mem, weak_passes),
        };
        for (_, kdf) in password_kdf(slots) {
            if kdf.mem_kib < mark_mem_kib || kdf.passes < mark_passes {
                return Err(Error::Downgrade);
            }
        }
        let state = State {
            counter,
            mark_mem_kib,
            mark_passes,
            entries: 0,
            locks: 0,
        };
        let mut report = |done, total| {
            progress(Progress {
                phase: Phase::Encrypt,
                done,
                total,
            })
        };
        let file = image::build(preamble, &state, slots, entries, vk, &mut report)?;
        match self.digest {
            // A vault that was never written (a new one, a restore onto nothing) takes its name
            // only if it is free: a file that came after the check above stays.
            None => store::write_file_new(&self.path, &file)?,
            Some(_) => store::write_file(&self.path, &file)?,
        }
        let state = State {
            entries: entries.len() as u32,
            locks: slots.len() as u8,
            ..state
        };
        // The keyring after the file: a crash in between leaves the file ahead, never behind.
        let mark = Mark {
            counter,
            mem_kib: mark_mem_kib,
            passes: mark_passes,
        };
        let keyring = match self.env.counters.set(&preamble.vault_id, mark) {
            Ok(()) => KeyringState::Present(counter),
            Err(err) => {
                log::warn!(
                    "secrets: the rollback counter could not be saved in the keyring ({err:?})"
                );
                match keyring {
                    KeyringState::Missing(_) => keyring,
                    KeyringState::Present(_) => KeyringState::Missing(err),
                }
            }
        };
        Ok(Written {
            state,
            digest: store::sha256(&file),
            keyring,
        })
    }

    // ----- locks -----------------------------------------------------------------------------

    /// Checks `current` against the password this vault was opened with (when it was opened with
    /// one): a destructive change asks for the password again.
    fn confirm(&self, current: Option<&Password>) -> Result<(), Error> {
        let Some(session) = &self.session else {
            // A recovery code opens everything; a quick unlock knows no password.
            return if self.by_key {
                Err(Error::PasswordNeeded)
            } else {
                Ok(())
            };
        };
        let current = current.ok_or(Error::PasswordNeeded)?;
        let argon = kdf::derive(current, &session.salt, session.kdf, &self.env.policy)?;
        if ct_eq(argon.as_slice(), session.argon.as_slice()) {
            Ok(())
        } else {
            Err(Error::Unlock)
        }
    }

    /// For a change that is allowed to the holder of the password only: `current` must be the
    /// password of this vault. A vault opened by quick unlock has no password session yet; the
    /// password then opens one (and must give this vault's key). A vault opened with the
    /// recovery code needs none.
    pub fn confirm_password(
        &mut self,
        current: Option<&Password>,
        factors: &dyn FactorSource,
    ) -> Result<(), Error> {
        if !self.by_key {
            return self.confirm(current);
        }
        self.open_password_session(current, factors)
    }

    /// Like [`Vault::confirm_password`], for a change that needs the password itself (it seals
    /// locks for it): a vault opened with the recovery code has no password session either, so
    /// there too `current` must open one of the vault's password locks.
    pub fn password_session(
        &mut self,
        current: Option<&Password>,
        factors: &dyn FactorSource,
    ) -> Result<(), Error> {
        if self.session.is_some() {
            return self.confirm(current);
        }
        self.open_password_session(current, factors)
    }

    /// `current` must give this vault's key through a password lock of the file: then it is
    /// the password session.
    fn open_password_session(
        &mut self,
        current: Option<&Password>,
        factors: &dyn FactorSource,
    ) -> Result<(), Error> {
        let current = current.ok_or(Error::PasswordNeeded)?;
        let file = store::read_file(&self.path)?;
        let parsed = format::parse(&file, &self.env.policy)?;
        let credential = Credential::Password {
            password: current,
            factors,
        };
        let (vk, session) = unwrap_vault_key(&parsed, &self.env, &credential)?;
        if !ct_eq(vk.as_slice(), self.vk.as_slice()) {
            return Err(Error::Unlock);
        }
        self.session = session;
        self.by_key = false;
        Ok(())
    }

    /// New locks for a new password: every password lock sealed again for `new` with the
    /// parameters `kdf` and a fresh salt (one Argon2id run for all). Returns the slots, the new
    /// Argon2id output and the ids of dropped locks.
    fn rewrapped_passwords(
        &self,
        preamble: &Preamble,
        vk: &LockedBytes,
        new: &Password,
        kdf_params: KdfParams,
        factors: &dyn FactorSource,
        options: ChangeOptions,
    ) -> Result<(Slots, Session, Vec<Id>), Error> {
        check_password(new)?;
        let salt: [u8; SALT_LEN] = random()?;
        let argon = kdf::derive(new, &salt, kdf_params, &self.env.policy)?;
        let mut slots = Vec::new();
        let mut dropped = Vec::new();
        for (header, sealed) in &self.slots {
            let SlotKind::Password { factor, .. } = &header.kind else {
                slots.push((header.clone(), sealed.clone()));
                continue;
            };
            let secret = match factor {
                None => None,
                Some(factor) => match factors.secret(factor) {
                    Ok(secret) => Some(secret),
                    Err(_) => {
                        dropped.push(header.id);
                        continue;
                    }
                },
            };
            let header = SlotHeader {
                kind: SlotKind::Password {
                    kdf: kdf_params,
                    salt,
                    factor: factor.clone(),
                },
                ..header.clone()
            };
            let sealed = locks::new_password_slot(preamble, &header, &argon, secret.as_ref(), vk)?;
            slots.push((header, sealed));
        }
        if !dropped.is_empty() && !options.drop_unavailable {
            return Err(Error::FactorsUnavailable(dropped));
        }
        if password_kdf(&slots).next().is_none() {
            return Err(Error::FactorsUnavailable(dropped));
        }
        Ok((
            slots,
            Session {
                argon,
                salt,
                kdf: kdf_params,
            },
            dropped,
        ))
    }

    fn check_weaker(&self, kdf: KdfParams, options: ChangeOptions) -> Result<MarkRule, Error> {
        if !self.env.policy.acceptable(kdf) {
            return Err(Error::Params);
        }
        let weaker = kdf.mem_kib < self.state.mark_mem_kib || kdf.passes < self.state.mark_passes;
        match (weaker, options.allow_weaker) {
            (true, false) => Err(Error::Downgrade),
            (true, true) => Ok(MarkRule::Reset),
            _ => Ok(MarkRule::Raise),
        }
    }

    /// Changes the password and/or the key derivation parameters (the preset): every password
    /// lock is sealed again, the vault key and the entries stay. `current` is asked for when
    /// the vault was opened with its password. Blocking (Argon2id twice). Returns the ids of
    /// locks dropped for lack of their factor (only with `drop_unavailable`).
    pub fn change_password(
        &mut self,
        current: Option<&Password>,
        new: &Password,
        kdf: KdfParams,
        factors: &dyn FactorSource,
        options: ChangeOptions,
    ) -> Result<Vec<Id>, Error> {
        self.confirm(current)?;
        let rule = self.check_weaker(kdf, options)?;
        let (slots, session, dropped) =
            self.rewrapped_passwords(&self.preamble, &self.vk, new, kdf, factors, options)?;
        let entries = clone_entries(&self.entries);
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &slots,
            &entries,
            rule,
            &mut |_| {},
        )?;
        self.install(written, None, Some(slots), entries);
        self.session = Some(session);
        Ok(dropped)
    }

    /// Adds a password lock that needs a second factor too (a security key): the password and
    /// that key open it. Needs the vault to have been opened with its password.
    pub fn add_factor_lock(&mut self, factor: NewFactor, label: &str) -> Result<Id, Error> {
        self.add_password_lock(Some(factor), label)
    }

    /// Adds a password lock without a second factor (after the factors were taken away). Needs
    /// the vault to have been opened with its password.
    pub fn add_plain_lock(&mut self, label: &str) -> Result<Id, Error> {
        self.add_password_lock(None, label)
    }

    fn add_password_lock(&mut self, factor: Option<NewFactor>, label: &str) -> Result<Id, Error> {
        check_label(label)?;
        check_factor(factor.as_ref())?;
        if self.slots.len() >= MAX_LOCKS {
            return Err(Error::TooManyLocks);
        }
        let session = self.session.as_ref().ok_or(Error::PasswordNeeded)?;
        let header = SlotHeader {
            id: random()?,
            created: now_unix(),
            label: label.to_owned(),
            kind: SlotKind::Password {
                kdf: session.kdf,
                salt: session.salt,
                factor: factor.as_ref().map(|f| f.reference.clone()),
            },
        };
        let sealed = locks::new_password_slot(
            &self.preamble,
            &header,
            &session.argon,
            factor.as_ref().map(|f| &f.secret),
            &self.vk,
        )?;
        let id = header.id;
        let mut slots = self.slots.clone();
        slots.push((header, sealed));
        let entries = clone_entries(&self.entries);
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &slots,
            &entries,
            MarkRule::Raise,
            &mut |_| {},
        )?;
        self.install(written, None, Some(slots), entries);
        Ok(id)
    }

    /// Removes a lock. The last lock and the last password lock stay.
    pub fn remove_lock(&mut self, id: &Id) -> Result<(), Error> {
        let at = self
            .slots
            .iter()
            .position(|(h, _)| h.id == *id)
            .ok_or(Error::NoSuchLock)?;
        let mut slots = self.slots.clone();
        let (removed, _) = slots.remove(at);
        if matches!(removed.kind, SlotKind::Password { .. })
            && password_kdf(&slots).next().is_none()
        {
            return Err(Error::LastLock);
        }
        let entries = clone_entries(&self.entries);
        let written = self.write_out(
            &self.preamble,
            &self.vk,
            &slots,
            &entries,
            MarkRule::Raise,
            &mut |_| {},
        )?;
        self.install(written, None, Some(slots), entries);
        Ok(())
    }

    /// Whether `code` is the code of this vault's recovery lock (for the "check your code" step).
    #[cfg(test)]
    pub fn verify_recovery(&self, code: &RecoveryCode) -> bool {
        let Some((header, sealed)) = self
            .slots
            .iter()
            .find(|(h, _)| h.kind == SlotKind::Recovery)
        else {
            return false;
        };
        let key = locks::recovery_key(code, &self.preamble.vault_id, &header.id);
        locks::unwrap(&self.preamble, &header.encode(), &header.id, &key, sealed)
            .is_ok_and(|vk| ct_eq(vk.as_slice(), self.vk.as_slice()))
    }

    /// A new vault key (and the cipher, if given), every entry sealed again, every lock sealed
    /// again for it: for a change of the cipher or when the key may be known to someone.
    /// Needs the password; a recovery lock gets a new code (returned). The file is replaced
    /// atomically, read back and checked entry by entry; the old file stays as `<vault>.prev`
    /// until then. Blocking.
    pub fn rekey(
        &mut self,
        current: Option<&Password>,
        password: &Password,
        cipher: Option<Cipher>,
        factors: &dyn FactorSource,
        options: ChangeOptions,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<RekeyReport, Error> {
        self.confirm(current)?;
        let kdf = match &self.session {
            Some(session) => session.kdf,
            None => password_kdf(&self.slots)
                .next()
                .map(|(_, k)| k)
                .ok_or(Error::LastLock)?,
        };
        let preamble = Preamble {
            vault_id: self.preamble.vault_id,
            cipher: cipher.unwrap_or(self.preamble.cipher),
        };
        let vk = LockedBytes::from_slice(&Zeroizing::new(random::<KEY_LEN>()?)[..]);
        let (mut slots, session, dropped) =
            self.rewrapped_passwords(&preamble, &vk, password, kdf, factors, options)?;
        let had_recovery = slots.iter().any(|(h, _)| h.kind == SlotKind::Recovery);
        slots.retain(|(h, _)| h.kind != SlotKind::Recovery);
        let recovery_code = if had_recovery || options.recovery {
            let code = RecoveryCode::generate()?;
            slots.push(recovery_slot(&preamble, &code, &vk)?);
            Some(code)
        } else {
            None
        };
        let entries = clone_entries(&self.entries);
        let total = entries.len();
        let previous = store::read_file(&self.path)?;
        // Copies older rekeys of this vault left that are older than this vault (a crash after
        // their write): this vault replaced them. Crashed rekeys in a row do not pile up.
        self.drop_old_copies(self.state.counter, None);
        // An older `.prev` (a rekey that did not finish) is somebody's last copy: never replaced.
        // One with the bytes of the vault (a crash before the write) is this copy already.
        let prev_path = store::keep_copy(&suffixed(&self.path, ".prev"), &previous, true)?;
        // The keys of KeePass files sealed for the new key before the vault has it: a crash
        // between the vault write and the seal of the key file below leaves them readable
        // (`kdbx_keys` reads this copy when the file does not open).
        let next_keys = self.kdbx_keys_next_path();
        if let Ok(keys) = self.kdbx_keys() {
            if !keys.is_empty() {
                if let Ok(file) = keyfile::seal(&keys, &preamble.vault_id, &vk) {
                    let _ = store::write_file(&next_keys, &file);
                }
            }
        }
        // This rekey's own copy goes again when it changes nothing: the file on the disk is
        // still the old one (never what an older, unfinished rekey left, see above).
        let drop_own_copy = |path: &Path| {
            if store::read_file(path).is_ok_and(|now| now == previous) {
                let _ = std::fs::remove_file(&prev_path);
                let _ = std::fs::remove_file(&next_keys);
            }
        };
        let written =
            match self.write_out(&preamble, &vk, &slots, &entries, MarkRule::Raise, progress) {
                Ok(written) => written,
                Err(err) => {
                    drop_own_copy(&self.path);
                    return Err(err);
                }
            };
        // Read back what is on the disk and compare it with what was meant.
        progress(Progress {
            phase: Phase::Verify,
            done: 0,
            total,
        });
        let verified = (|| -> Result<(), Error> {
            let file = store::read_file(&self.path)?;
            let parsed = format::parse(&file, &self.env.policy)?;
            let again = image::open_records(&parsed, &vk)?;
            if !same_entries(&again, &entries) || parsed.preamble != preamble {
                return Err(Error::Corrupt);
            }
            Ok(())
        })();
        if let Err(err) = verified {
            // Back to the old file (the vault object is as it was) and the keyring with it.
            if store::write_file(&self.path, &previous).is_ok() {
                drop_own_copy(&self.path);
            }
            self.remember(self.state);
            return Err(err);
        }
        progress(Progress {
            phase: Phase::Verify,
            done: total,
            total,
        });
        // The keys of KeePass files are sealed under the vault key: under the new one before
        // any copy of the old vault goes (a key file that stays sealed under the old key is
        // said, never silent). A file that does not open for this vault has nothing to move.
        let keys_not_moved = match self.kdbx_keys() {
            Ok(keys) => !self.reseal_kdbx_keys(keys, &vk),
            Err(KeysError::Unusable) => false,
            Err(KeysError::Io(_)) => true,
        };
        if keys_not_moved {
            // A file sealed under the void key is of no use and readable to whoever has that key.
            let _ = std::fs::remove_file(suffixed(&self.path, ".kdbx-keys"));
        }
        // In the file now, or not to be had: the copy goes either way.
        let _ = std::fs::remove_file(&next_keys);
        let mut old_copy_left = std::fs::remove_file(&prev_path)
            .is_err_and(|err| err.kind() != std::io::ErrorKind::NotFound);
        // Copies of this vault that unfinished rekeys left (they open with an older key): the
        // vault just verified replaces them.
        old_copy_left |= self.drop_old_copies(written.state.counter, Some(&prev_path));
        self.vk = vk;
        self.install(written, Some(preamble), Some(slots), entries);
        self.session = Some(session);
        Ok(RekeyReport {
            recovery_code,
            dropped,
            old_copy_left,
            keys_not_moved,
        })
    }

    /// Removes the copies `<vault>.prev`, `.prev.1` … `.prev.99` of this vault (its id) that are
    /// older than `counter`, except `skip`: what rekeys left that did not finish. Other files
    /// under these names stay. Whether one could not be removed.
    fn drop_old_copies(&self, counter: u64, skip: Option<&Path>) -> bool {
        let mut left = false;
        let names = std::iter::once(String::new()).chain((1..100).map(|n| format!(".{n}")));
        for number in names {
            let old = suffixed(&self.path, &format!(".prev{number}"));
            if Some(old.as_path()) == skip {
                continue;
            }
            let older = store::read_file(&old)
                .ok()
                .and_then(|bytes| {
                    format::parse(&bytes, &self.env.policy)
                        .ok()
                        .map(|other| (other.preamble.vault_id, other.state.counter))
                })
                .is_some_and(|(id, at)| id == self.preamble.vault_id && at < counter);
            if older && std::fs::remove_file(&old).is_err() {
                left = true;
            }
        }
        left
    }
}

pub(super) struct Written {
    state: State,
    digest: [u8; 32],
    keyring: KeyringState,
}

pub(super) fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_owned()).unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

pub(super) fn recovery_slot(
    preamble: &Preamble,
    code: &RecoveryCode,
    vk: &LockedBytes,
) -> Result<(SlotHeader, Vec<u8>), Error> {
    let header = SlotHeader {
        id: random()?,
        created: now_unix(),
        label: String::new(),
        kind: SlotKind::Recovery,
    };
    let key = locks::recovery_key(code, &preamble.vault_id, &header.id);
    let sealed = locks::wrap(preamble, &header, &key, vk)?;
    Ok((header, sealed))
}

fn lock_info(header: &SlotHeader) -> LockInfo {
    let (kind, kdf) = match &header.kind {
        SlotKind::Recovery => (LockType::Recovery, None),
        SlotKind::Password {
            kdf, factor: None, ..
        } => (LockType::Password, Some(*kdf)),
        SlotKind::Password {
            kdf,
            factor: Some(f),
            ..
        } => (LockType::PasswordWithFactor(f.kind), Some(*kdf)),
    };
    LockInfo {
        id: header.id,
        label: header.label.clone(),
        created: header.created,
        kind,
        kdf,
    }
}

pub(super) fn clone_entries(entries: &Entries) -> Entries {
    entries
        .iter()
        .map(|(n, (id, e))| (n.clone(), (*id, e.clone())))
        .collect()
}
