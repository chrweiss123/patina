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

/// Whether other users can change the backup folder `dir` (or, while it does not exist yet, the
/// nearest folder above it that does): it is writable by the group or by everybody, or it
/// belongs to another user and has no sticky bit. They could delete the backups or put older
/// ones of the same vault in their place (restored, a backup that opens rolls the vault back).
pub fn backup_folder_open_to_others(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const STICKY: u32 = 0o1000;
    let Some(meta) = dir.ancestors().find_map(|dir| std::fs::metadata(dir).ok()) else {
        return false;
    };
    let uid = crate::shellint::effective_uid();
    meta.mode() & 0o022 != 0 || (meta.uid() != uid && meta.mode() & STICKY == 0)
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
        // The name is taken by the write itself: two backups in one second, or a file that
        // appears now, move on to the next name and never replace one.
        for n in 0..1000 {
            let path = if n == 0 {
                dir.join(format!("{base}.pvault"))
            } else {
                dir.join(format!("{base}-{n}.pvault"))
            };
            match store::write_file_in_folder(&path, &file) {
                Err(Error::Exists) => {}
                done => return done.map(|()| path),
            }
        }
        Err(Error::Exists)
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
        let old = match store::read_file(target) {
            Ok(old) => Some(old),
            Err(Error::NoVault) => None,
            Err(err) => return Err(err),
        };
        let old_state = old
            .as_deref()
            .and_then(|old| format::parse(old, &env.policy).ok())
            .map(|parsed| (parsed.preamble.vault_id, parsed.state));
        // The strongest protection the vault has had: what the keyring remembers, and (also
        // without a keyring) what the vault it replaces says of itself.
        let marks = remembered
            .map(|mark| (mark.mem_kib, mark.passes))
            .into_iter()
            .chain(
                old_state
                    .filter(|(id, _)| *id == opened.preamble.vault_id)
                    .map(|(_, state)| (state.mark_mem_kib, state.mark_passes)),
            );
        for (mem_kib, passes) in marks {
            if !options.allow_weaker
                && (opened.state.mark_mem_kib < mem_kib || opened.state.mark_passes < passes)
            {
                return Err(Error::Downgrade);
            }
        }
        let mut state = opened.state;
        let digest = match old {
            Some(old) => {
                // Whatever is there is kept, and its counter counts too.
                if let Some((_, parsed)) = old_state {
                    state.counter = state.counter.max(parsed.counter);
                }
                store::keep_copy(
                    &suffixed(
                        target,
                        &format!(".vor-restore-{}", stamp(super::vault::now_unix())),
                    ),
                    &old,
                    false,
                )?;
                Some(store::sha256(&old))
            }
            None => None,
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
        vault.adopt_kdbx_keys(opened.legacy);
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
