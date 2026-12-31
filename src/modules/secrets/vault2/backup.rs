// SPDX-License-Identifier: GPL-3.0-or-later
//! Encrypted backups: the vault in its own format, already encrypted, in a folder the user
//! chose; and the restore from such a file.
//!
//! A backup holds the locks the user picks (for instance the password lock and the recovery
//! lock, but not the lock of a security key that stays at home), sealed under the same vault
//! key, so any lock of the file opens it. Files are 600 and named
//! `patina-vault-YYYYMMDD-HHMMSS.pvault` (UTC); the folder is made 700.
//!
//! A restore never lowers the counter: the restored vault is written with a counter above
//! everything seen (the file's, the keyring's, the replaced file's), so an old copy of the vault
//! from before the restore cannot be put back unnoticed afterwards.

use std::path::{Path, PathBuf};

#[cfg(test)]
use super::format::Id;
use super::format::{self};
use super::image;
use super::store;
use super::vault::{keyring_read, open_bytes, suffixed, Credential, Env, MarkRule, Vault};
use super::Error;

/// Which locks a backup holds.
#[derive(Clone, Debug)]
pub enum BackupLocks {
    All,
    #[cfg(test)]
    Only(Vec<Id>),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RestoreOptions {
    /// The backup may have weaker key derivation than the keyring remembers.
    pub allow_weaker: bool,
}

/// `YYYYMMDD-HHMMSS` of a Unix time (UTC).
fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

impl Vault {
    /// Writes a backup into `dir` and returns its path.
    pub fn backup(&self, dir: &Path, locks: &BackupLocks) -> Result<PathBuf, Error> {
        let slots: Vec<_> = match locks {
            BackupLocks::All => self.slots.clone(),
            #[cfg(test)]
            BackupLocks::Only(ids) => {
                let slots: Vec<_> = self
                    .slots
                    .iter()
                    .filter(|(h, _)| ids.contains(&h.id))
                    .cloned()
                    .collect();
                if slots.len() != ids.len() {
                    return Err(Error::NoSuchLock);
                }
                slots
            }
        };
        if slots.is_empty() {
            return Err(Error::LastLock);
        }
        let entries = super::vault::clone_entries(&self.entries);
        let file = image::build(
            &self.preamble,
            &self.state,
            &slots,
            &entries,
            &self.vk,
            &mut |_, _| {},
        )?;
        let base = format!("patina-vault-{}", stamp(super::vault::now_unix()));
        let mut path = dir.join(format!("{base}.pvault"));
        let mut n = 1;
        while std::fs::symlink_metadata(&path).is_ok() {
            path = dir.join(format!("{base}-{n}.pvault"));
            n += 1;
        }
        store::write_file_in_folder(&path, &file)?;
        Ok(path)
    }

    /// Restores `backup` as the vault at `target` (blocking). The backup is checked completely
    /// (structure, parameters, seal, every entry) with `credential`; a file it replaces is kept
    /// as `<target>.vor-restore-<time>`.
    pub fn restore(
        env: Env,
        backup: &Path,
        target: &Path,
        credential: Credential<'_>,
        options: RestoreOptions,
    ) -> Result<Vault, Error> {
        let file = store::read_file(backup).map_err(|err| {
            if err == Error::NoVault {
                Error::BackupInvalid
            } else {
                err
            }
        })?;
        let opened = open_bytes(&file, &env, &credential).map_err(|err| match err {
            Error::Format | Error::Corrupt | Error::TooLarge => Error::BackupInvalid,
            other => other,
        })?;
        let (keyring, remembered) = keyring_read(&env, &opened.preamble.vault_id);
        if let Some(mark) = remembered {
            if !options.allow_weaker
                && (opened.state.mark_mem_kib < mark.mem_kib
                    || opened.state.mark_passes < mark.passes)
            {
                return Err(Error::Downgrade);
            }
        }
        let mut state = opened.state;
        let digest = match store::read_file(target) {
            Ok(old) => {
                // Whatever is there is kept, and its counter counts too.
                if let Ok(parsed) = format::parse(&old, &env.policy) {
                    state.counter = state.counter.max(parsed.state.counter);
                }
                // Never over an earlier copy: two restores in one second keep both.
                let base = format!(".vor-restore-{}", stamp(super::vault::now_unix()));
                let mut kept = suffixed(target, &base);
                for n in 1..1000 {
                    if std::fs::symlink_metadata(&kept).is_err() {
                        break;
                    }
                    kept = suffixed(target, &format!("{base}-{n}"));
                }
                if std::fs::symlink_metadata(&kept).is_ok() {
                    return Err(Error::Exists);
                }
                store::write_file(&kept, &old)?;
                Some(store::sha256(&old))
            }
            Err(Error::NoVault) => None,
            Err(err) => return Err(err),
        };
        let mut vault = Vault {
            env,
            path: target.to_owned(),
            preamble: opened.preamble,
            state,
            slots: opened.slots,
            vk: opened.vk,
            entries: opened.entries,
            digest,
            session: opened.session,
            by_key: matches!(credential, Credential::VaultKey(_)),
            keyring,
        };
        let entries = super::vault::clone_entries(&vault.entries);
        let rule = if options.allow_weaker {
            MarkRule::Reset
        } else {
            MarkRule::Raise
        };
        let written = vault.write_out(
            &vault.preamble,
            &vault.vk,
            &vault.slots,
            &entries,
            rule,
            &mut |_| {},
        )?;
        let slots = vault.slots.clone();
        vault.install(written, None, Some(slots), entries);
        Ok(vault)
    }

    /// Checks a backup file without restoring it: structure, seal and every entry, with the
    /// credential. Returns the number of entries.
    #[cfg(test)]
    pub fn check_backup(
        env: &Env,
        backup: &Path,
        credential: Credential<'_>,
    ) -> Result<usize, Error> {
        let file = store::read_file(backup).map_err(|err| {
            if err == Error::NoVault {
                Error::BackupInvalid
            } else {
                err
            }
        })?;
        let opened = open_bytes(&file, env, &credential).map_err(|err| match err {
            Error::Format | Error::Corrupt | Error::TooLarge => Error::BackupInvalid,
            other => other,
        })?;
        Ok(opened.entries.len())
    }
}
