// SPDX-License-Identifier: GPL-3.0-or-later
//! The slow work on the vault (Argon2id, a security key's touch, sealing every entry), run on a
//! thread: [`Secrets::start_job`](super::Secrets::start_job) hands the open vault to the thread,
//! [`Secrets::finish_job`](super::Secrets::finish_job) takes it back. While the vault is away
//! it counts as unlocked but cannot be read; a lock meanwhile wipes it when it comes back.
//!
//! One enum says what to do ([`Op`]) and one what came of it ([`Done`]); both carry no secret
//! that is not wiped on drop.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::super::vault::{Fido2, Fido2Cli, NoFido, Password};
#[cfg(not(test))]
use super::super::vault2::{lanes_here, Preset};
use super::super::vault2::{
    BackupLocks, ChangeOptions, Cipher, Env, Error, Id, KdfParams, LockType, NewFactor, Progress,
    RecoveryCode, RekeyReport, Vault,
};
use super::factors::{enroll_key_file, enroll_security_key, EnrollError, Factors};

/// The security key tools, or none (a vault without a key needs none; one with a key then
/// fails with the message that names the package).
pub fn security_key() -> Box<dyn Fido2> {
    match Fido2Cli::find() {
        Ok(cli) => Box::new(cli),
        Err(_) => Box::new(NoFido),
    }
}

/// The key derivation of a new vault: High (tests: the smallest the test environment takes).
pub fn default_params() -> KdfParams {
    #[cfg(test)]
    return KdfParams {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    };
    #[cfg(not(test))]
    return Preset::DEFAULT.params(lanes_here());
}

/// A second factor for a new vault or a new lock.
pub enum FactorChoice {
    None,
    /// The one plugged-in security key (touch twice), with its PIN if it has one.
    SecurityKey {
        pin: Option<Password>,
    },
    KeyFile(PathBuf),
}

/// What a new vault is made of ("Create vault" dialog).
pub struct CreateSpec {
    pub password: Password,
    pub cipher: Cipher,
    pub params: KdfParams,
    pub factor: FactorChoice,
    /// A recovery code (the lock exists in any case while the vault is made; without it the
    /// lock is removed again before anything is shown).
    pub recovery: bool,
    pub label: String,
}

impl CreateSpec {
    /// The defaults of the dialog: High, XChaCha20-Poly1305, no factor, a recovery code.
    pub fn standard(password: Password) -> CreateSpec {
        CreateSpec {
            password,
            cipher: Cipher::XChaCha20Poly1305,
            params: default_params(),
            factor: FactorChoice::None,
            recovery: true,
            label: String::new(),
        }
    }
}

/// Why making a lock failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpError {
    Vault(Error),
    Enroll(EnrollError),
}

impl From<Error> for OpError {
    fn from(err: Error) -> Self {
        OpError::Vault(err)
    }
}

impl From<EnrollError> for OpError {
    fn from(err: EnrollError) -> Self {
        OpError::Enroll(err)
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpError::Vault(err) => err.fmt(f),
            OpError::Enroll(err) => err.fmt(f),
        }
    }
}

fn factor_of(choice: FactorChoice, fido: &dyn Fido2) -> Result<Option<NewFactor>, EnrollError> {
    Ok(match choice {
        FactorChoice::None => None,
        FactorChoice::SecurityKey { pin } => Some(enroll_security_key(fido, pin.as_ref())?),
        FactorChoice::KeyFile(path) => Some(enroll_key_file(&path)?),
    })
}

/// Makes the vault at `path` (blocking). The recovery code is shown once.
pub fn create(
    env: Env,
    path: &Path,
    spec: CreateSpec,
) -> Result<(Vault, Option<RecoveryCode>), OpError> {
    create_with(env, path, spec, security_key().as_ref())
}

/// [`create`] with the security key given (tests pass a fake).
pub fn create_with(
    env: Env,
    path: &Path,
    spec: CreateSpec,
    fido: &dyn Fido2,
) -> Result<(Vault, Option<RecoveryCode>), OpError> {
    let factor = factor_of(spec.factor, fido)?;
    let (mut vault, code) = Vault::create(
        env,
        path,
        &spec.password,
        spec.cipher,
        spec.params,
        factor,
        &spec.label,
    )?;
    if spec.recovery {
        return Ok((vault, Some(code)));
    }
    let recovery = vault
        .status()
        .locks
        .into_iter()
        .find(|lock| lock.kind == LockType::Recovery)
        .map(|lock| lock.id);
    if let Some(id) = recovery {
        vault.remove_lock(&id)?;
    }
    Ok((vault, None))
}

/// What to do with the open vault. A change of who can open it (a new password, the first
/// factor, a removed lock, a new recovery code) gives the vault a new key as well: a copy of
/// the file from before opens with the old password, code or key, and without a new key the
/// vault key in it would open the vault of today too. See [`Done::Renewed`].
pub enum Op {
    /// A new key derivation setting for every password lock (`params`), or a new password
    /// (`params: None`, the setting the vault has; the vault gets a new key with it).
    ChangePassword {
        current: Option<Password>,
        new: Password,
        params: Option<KdfParams>,
        allow_weaker: bool,
        drop_unavailable: bool,
    },
    /// Adds a lock that needs the password and a security key (a spare key, or the first one:
    /// then locks without a key are removed, so the key is required, and the vault gets a new
    /// key).
    AddSecurityKey {
        /// The key's PIN.
        pin: Option<Password>,
        current: Option<Password>,
        label: String,
    },
    /// The same with a key file.
    AddKeyFile {
        path: PathBuf,
        current: Option<Password>,
        label: String,
    },
    /// Takes every factor away: one plain password lock remains.
    RemoveFactors {
        current: Option<Password>,
        label: String,
    },
    /// Removes a lock (a lost key); the vault gets a new key.
    RemoveLock {
        id: Id,
        current: Option<Password>,
    },
    /// A new recovery code (the old one is void), with a new vault key.
    NewRecoveryCode {
        current: Option<Password>,
    },
    /// A new vault key, another cipher if given (progress is reported).
    Rekey {
        current: Option<Password>,
        password: Password,
        cipher: Option<Cipher>,
        allow_weaker: bool,
        drop_unavailable: bool,
    },
    Backup {
        dir: PathBuf,
    },
}

/// What an [`Op`] brought.
pub enum Done {
    /// New key derivation settings. The ids of locks dropped for lack of their factor (only
    /// if the user said so).
    PasswordChanged(Vec<Id>),
    /// A spare factor (nothing else changed).
    LockAdded,
    FactorsRemoved,
    Rekeyed(RekeyReport),
    /// A change of who can open the vault, then its new key (with a new recovery code when the
    /// vault has one): the report, or why the key could not be renewed although the change is
    /// saved (a factor of another lock was not at hand).
    Renewed(Changed, Result<RekeyReport, OpError>),
    BackedUp(PathBuf),
}

/// The change that [`Done::Renewed`] followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    Password,
    FirstFactor,
    LockRemoved,
    RecoveryCode,
}

impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Done::PasswordChanged(_) => f.write_str("PasswordChanged"),
            Done::LockAdded => f.write_str("LockAdded"),
            Done::FactorsRemoved => f.write_str("FactorsRemoved"),
            Done::Rekeyed(_) => f.write_str("Rekeyed"),
            Done::Renewed(changed, Ok(_)) => write!(f, "Renewed({changed:?})"),
            Done::Renewed(changed, Err(err)) => write!(f, "Renewed({changed:?}, {err:?})"),
            Done::BackedUp(_) => f.write_str("BackedUp"),
        }
    }
}

/// The progress of a long job, read by the page (about every second).
#[derive(Clone, Default)]
pub struct Shared(Arc<Mutex<Option<Progress>>>);

impl Shared {
    pub fn set(&self, progress: Progress) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(progress);
    }

    pub fn get(&self) -> Option<Progress> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Runs `op` on the vault (blocking) with the factors that exist: the security keys that are
/// plugged in and, for a lock with a key file, `key_file`.
pub fn run(
    vault: &mut Vault,
    op: Op,
    key_file: Option<PathBuf>,
    progress: &Shared,
) -> Result<Done, OpError> {
    run_with(vault, op, key_file, progress, security_key().as_ref())
}

/// [`run`] with the security key given (tests pass a fake).
pub fn run_with(
    vault: &mut Vault,
    op: Op,
    key_file: Option<PathBuf>,
    progress: &Shared,
    fido: &dyn Fido2,
) -> Result<Done, OpError> {
    let factors = Factors { fido, key_file };
    // Whatever changes who can open the vault asks for the password first: also in a vault
    // that a quick unlock opened (no password was typed for it), and a form that left it out
    // is refused here, not in the form.
    match &op {
        Op::ChangePassword { current, .. } | Op::Rekey { current, .. } => {
            vault.confirm_password(current.as_ref(), &factors)?;
        }
        // These seal locks for the password (a new lock, or every lock for the new key): it
        // must be the vault's, also in a vault the recovery code opened.
        Op::AddSecurityKey { current, .. }
        | Op::AddKeyFile { current, .. }
        | Op::RemoveFactors { current, .. }
        | Op::RemoveLock { current, .. }
        | Op::NewRecoveryCode { current } => {
            vault.password_session(current.as_ref(), &factors)?;
        }
        Op::Backup { .. } => {}
    }
    match op {
        Op::ChangePassword {
            current,
            new,
            params,
            allow_weaker,
            drop_unavailable,
        } => {
            let options = ChangeOptions {
                allow_weaker,
                drop_unavailable,
                ..ChangeOptions::default()
            };
            let Some(params) = params else {
                // A new password: every lock sealed for it under a new vault key, in one write.
                let report =
                    vault.rekey(current.as_ref(), &new, None, &factors, options, &mut |p| {
                        progress.set(p)
                    })?;
                return Ok(Done::Renewed(Changed::Password, Ok(report)));
            };
            let dropped =
                vault.change_password(current.as_ref(), &new, params, &factors, options)?;
            Ok(Done::PasswordChanged(dropped))
        }
        Op::AddSecurityKey {
            pin,
            label,
            current,
        } => {
            let factor = enroll_security_key(fido, pin.as_ref())?;
            add_with_factor(vault, factor, &label, current.as_ref(), &factors, progress)
        }
        Op::AddKeyFile {
            path,
            label,
            current,
        } => {
            let factor = enroll_key_file(&path)?;
            add_with_factor(vault, factor, &label, current.as_ref(), &factors, progress)
        }
        Op::RemoveFactors { label, .. } => {
            vault.add_plain_lock(&label)?;
            let with_factor: Vec<Id> = vault
                .status()
                .locks
                .iter()
                .filter(|lock| matches!(lock.kind, LockType::PasswordWithFactor(_)))
                .map(|lock| lock.id)
                .collect();
            for id in with_factor {
                vault.remove_lock(&id)?;
            }
            Ok(Done::FactorsRemoved)
        }
        Op::RemoveLock { id, current } => {
            vault.remove_lock(&id)?;
            let renewed = renew(vault, current.as_ref(), &factors, progress, false);
            Ok(Done::Renewed(Changed::LockRemoved, renewed))
        }
        Op::NewRecoveryCode { current } => {
            // The code comes with the new key: nothing is written when that fails.
            let report = renew(vault, current.as_ref(), &factors, progress, true)?;
            Ok(Done::Renewed(Changed::RecoveryCode, Ok(report)))
        }
        Op::Rekey {
            current,
            password,
            cipher,
            allow_weaker,
            drop_unavailable,
        } => {
            let options = ChangeOptions {
                allow_weaker,
                drop_unavailable,
                ..ChangeOptions::default()
            };
            let report = vault.rekey(
                current.as_ref(),
                &password,
                cipher,
                &factors,
                options,
                &mut |p| progress.set(p),
            )?;
            Ok(Done::Rekeyed(report))
        }
        Op::Backup { dir } => Ok(Done::BackedUp(vault.backup(&dir, &BackupLocks::All)?)),
    }
}

/// A new lock with a factor; when the vault had locks without one, they go (the factor is
/// then required) and the vault gets a new key (a copy from before would otherwise still give
/// its key to the password alone). A spare key (the vault has factor locks already) removes
/// nothing.
fn add_with_factor(
    vault: &mut Vault,
    factor: NewFactor,
    label: &str,
    current: Option<&Password>,
    factors: &Factors<'_>,
    progress: &Shared,
) -> Result<Done, OpError> {
    let plain: Vec<Id> = vault
        .status()
        .locks
        .iter()
        .filter(|lock| lock.kind == LockType::Password)
        .map(|lock| lock.id)
        .collect();
    vault.add_factor_lock(factor, label)?;
    for old in &plain {
        vault.remove_lock(old)?;
    }
    if plain.is_empty() {
        return Ok(Done::LockAdded);
    }
    let renewed = renew(vault, current, factors, progress, false);
    Ok(Done::Renewed(Changed::FirstFactor, renewed))
}

/// A new vault key after a change of the locks: every lock sealed again for the password
/// (`current`, the vault's, checked before), a new recovery code (`recovery`: also when the
/// vault had none). Needs the factor of every factor lock; nothing is dropped.
fn renew(
    vault: &mut Vault,
    current: Option<&Password>,
    factors: &Factors<'_>,
    progress: &Shared,
    recovery: bool,
) -> Result<RekeyReport, OpError> {
    let password = current.ok_or(Error::PasswordNeeded)?;
    let options = ChangeOptions {
        recovery,
        ..ChangeOptions::default()
    };
    Ok(
        vault.rekey(Some(password), password, None, factors, options, &mut |p| {
            progress.set(p)
        })?,
    )
}
