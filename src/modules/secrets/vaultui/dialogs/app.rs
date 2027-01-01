// SPDX-License-Identifier: GPL-3.0-or-later
//! What the dialogs ask of the application: the threads (create, change, restore, take over a
//! vault of 3.0), the measuring of the key derivation times, the weekly backup and the question
//! about a vault of 3.0 at the first start.

use std::path::{Path, PathBuf};
use std::time::Duration;

use iced::Task;

use super::{Level, Open, Request, Restore, State};
use crate::i18n::tr;
use crate::modules::secrets::app::{Handoff, How, Msg as SecretsMsg, Opened, Working};
use crate::modules::secrets::session::factors::Factors;
use crate::modules::secrets::session::ops::{self, Op, OpError};
use crate::modules::secrets::session::VaultState;
use crate::modules::secrets::settings::Shown;
use crate::modules::secrets::vault::{Fido2, SecretValue};
use crate::modules::secrets::vault2::{Credential, Error, KdfParams, RestoreOptions, Vault};
use crate::{updater, App, Message};

/// How often the backup folder is looked at (seconds).
const BACKUP_LOOK: i64 = 600;
/// A weekly backup is due when the newest is older than this (seconds).
const WEEK: i64 = 7 * 86_400;

/// Whether the folder holds no backup of the last seven days (`now`: Unix seconds).
pub fn backup_due(dir: &Path, now: i64) -> bool {
    // A folder that is not there is made by the backup; one that cannot be read says nothing
    // about its backups, and a new file every ten minutes would pile up in it.
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) => return err.kind() == std::io::ErrorKind::NotFound,
    };
    let newest = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("patina-vault-") && name.ends_with(".pvault")
        })
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .filter_map(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|age| i64::try_from(age.as_secs()).unwrap_or(i64::MAX))
        .max();
    newest.is_none_or(|time| now.saturating_sub(time) >= WEEK)
}

/// How long one Argon2id run takes here (tests: a fixed number, never a real run).
fn measure_once(params: KdfParams) -> Option<Duration> {
    #[cfg(test)]
    return Some(Duration::from_millis(u64::from(params.passes) * 100));
    #[cfg(not(test))]
    return crate::modules::secrets::vault2::calibrate(
        params,
        &crate::modules::secrets::vault2::Policy::CURRENT,
    )
    .ok();
}

impl App {
    fn dialogs_mut(&mut self) -> Option<&mut State> {
        self.settings_dialog
            .as_mut()
            .map(|dialog| &mut dialog.secrets.dialogs)
    }

    fn dialogs_shown(&self) -> Shown {
        self.settings_dialog
            .as_ref()
            .map(|dialog| dialog.secrets.shown.clone())
            .unwrap_or_default()
    }

    /// The dialog cannot go on: it says why and takes input again.
    fn dialog_failed(&mut self, text: &str) {
        if let Some(dialogs) = self.dialogs_mut() {
            dialogs.failed(text);
        }
    }

    /// A new job starts: the outcome of the last one is not the answer to it.
    /// The password typed into the dialog is wiped (after a takeover that failed).
    pub(crate) fn dialog_wipe_password(&mut self) {
        if let Some(dialogs) = self.dialogs_mut() {
            dialogs.form.password.clear();
        }
    }

    fn dialog_fresh(&mut self) {
        self.secrets_ui.result = None;
        self.secrets_ui.recovery_code = None;
    }

    pub(crate) fn secrets_dialog_request(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::Measure => {
                self.secrets_ui.measure_levels = true;
                self.secrets_measure_next()
            }
            Request::Create => self.dialog_create(),
            Request::Job => self.dialog_job(),
            Request::Restore => self.dialog_restore(),
            Request::Import => self.dialog_import(),
            Request::CodeSeen => {
                self.secrets_recovery_seen();
                Task::none()
            }
            Request::CopyCode => match self.secrets_ui.recovery_code.clone() {
                Some(code) => {
                    let value = SecretValue::new(code.as_bytes());
                    self.copy_secret(&value)
                }
                None => Task::none(),
            },
        }
    }

    fn dialog_create(&mut self) -> Task<Message> {
        let Some((spec, backup)) = self.dialogs_mut().and_then(State::take_create) else {
            self.dialog_failed(tr("The settings of the vault are not valid."));
            return Task::none();
        };
        self.dialog_fresh();
        let remember = match backup {
            Some(dir) => self.dialog_backup_setting(dir, true),
            None => Task::none(),
        };
        Task::batch([self.secrets_create_vault(spec), remember])
    }

    fn dialog_job(&mut self) -> Task<Message> {
        let shown = self.dialogs_shown();
        let Some(job) = self
            .dialogs_mut()
            .and_then(|dialogs| dialogs.take_job(&shown))
        else {
            self.dialog_failed(tr("There is nothing to do."));
            return Task::none();
        };
        self.dialog_fresh();
        let remember = match job.backup_setting {
            Some((dir, weekly)) => self.dialog_backup_setting(dir, weekly),
            None => Task::none(),
        };
        Task::batch([self.secrets_job(job.ops, job.key_file), remember])
    }

    /// Keeps the folder of the backups and the weekly tick in the settings.
    fn dialog_backup_setting(&mut self, dir: String, weekly: bool) -> Task<Message> {
        let mut settings = self.settings.clone();
        settings.secrets.backup_dir = dir;
        settings.secrets.backup_weekly = weekly;
        self.update_message(Message::settings_changed(settings))
    }

    fn dialog_import(&mut self) -> Task<Message> {
        if !matches!(self.secrets.state(), VaultState::MigrationPending(_)) {
            self.dialog_failed(tr("There is no vault of the earlier version to take over."));
            return Task::none();
        }
        let Some((password, spec)) = self.dialogs_mut().and_then(State::take_import) else {
            return Task::none();
        };
        self.dialog_fresh();
        self.secrets_import(password, spec)
    }

    /// Restores a backup: the vault is locked first, the backup is checked completely, and the
    /// restored vault is the open one.
    fn dialog_restore(&mut self) -> Task<Message> {
        if matches!(self.secrets.state(), VaultState::Busy) {
            self.dialog_failed(tr("Wait until the running change of the vault is done."));
            return Task::none();
        }
        let Some(target) = self.secrets.path().map(Path::to_path_buf) else {
            self.dialog_failed(tr("There is no place for a vault."));
            return Task::none();
        };
        let Some(restore) = self.dialogs_mut().and_then(State::take_restore) else {
            return Task::none();
        };
        self.dialog_fresh();
        self.secrets.lock();
        self.secrets.begin_unlock();
        self.secrets_ui.working = Some(Working::Unlocking);
        let injected = self.secrets_fido();
        let work = move || restore_job(restore, &target, injected);
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            self.secrets_opened(How::Restored, work());
            return Task::none();
        }
        Task::perform(updater::blocking(work), |result| {
            let result =
                result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
            Message::Secrets(SecretsMsg::Opened(How::Restored, Handoff::new(result)))
        })
    }

    // ----- measuring ----------------------------------------------------------------------

    /// The next key derivation setting that is wanted and not measured yet: the vault's own
    /// (the unlock time of the page) and, while a dialog shows the levels, theirs.
    fn secrets_measure_wanted(&self) -> Option<KdfParams> {
        let mut wanted: Vec<KdfParams> = Vec::new();
        if let Some(vault) = self.secrets.vault() {
            wanted.extend(vault.status().locks.iter().find_map(|lock| lock.kdf));
        }
        if self.secrets_ui.measure_levels {
            wanted.extend(Level::ALL.iter().filter_map(|level| level.params()));
        }
        wanted.into_iter().find(|params| {
            !self
                .secrets_ui
                .calibrated
                .iter()
                .any(|(known, _)| known == params)
        })
    }

    /// Measures the next wanted setting, one at a time so the runs do not disturb each other.
    pub(crate) fn secrets_measure_next(&mut self) -> Task<Message> {
        if !self.secrets_on() || self.secrets_ui.measuring {
            return Task::none();
        }
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            while let Some(next) = self.secrets_measure_wanted() {
                self.secrets_ui.calibrated.push((next, measure_once(next)));
            }
            self.secrets_page_refresh();
            return Task::none();
        }
        let Some(next) = self.secrets_measure_wanted() else {
            return Task::none();
        };
        self.secrets_ui.measuring = true;
        Task::perform(updater::blocking(move || measure_once(next)), move |time| {
            Message::Secrets(SecretsMsg::Measured(next, time.unwrap_or(None)))
        })
    }

    // ----- what the page shows besides the vault --------------------------------------------

    /// The parts of [`Shown`] the dialogs need that do not depend on the vault being open.
    pub(crate) fn secrets_extra_shown(&self, shown: &mut Shown) {
        shown.calibrated = self.secrets_ui.calibrated.clone();
        shown.legacy = self.secrets.legacy_info();
        shown.import_backup = self
            .secrets_ui
            .import
            .backup
            .as_ref()
            .map(|path| path.display().to_string());
        shown.backup_dir = self.settings.secrets.backup_dir.clone();
        shown.backup_weekly = self.settings.secrets.backup_weekly;
    }

    // ----- the weekly backup ------------------------------------------------------------------

    /// Writes the weekly backup when the vault is open and the newest one in the folder is
    /// older than a week (the folder is looked at every ten minutes).
    pub(crate) fn secrets_weekly_backup(&mut self) -> Task<Message> {
        let secrets = &self.settings.secrets;
        if !secrets.backup_weekly
            || !secrets.backup_dir.starts_with('/')
            || self.secrets_ui.working.is_some()
            || !matches!(self.secrets.state(), VaultState::Unlocked)
        {
            return Task::none();
        }
        let now = self.secrets.clock().unix();
        if self
            .secrets_ui
            .backup_checked
            .is_some_and(|last| now.saturating_sub(last) < BACKUP_LOOK)
        {
            return Task::none();
        }
        self.secrets_ui.backup_checked = Some(now);
        let dir = PathBuf::from(&self.settings.secrets.backup_dir);
        if !backup_due(&dir, now) {
            return Task::none();
        }
        self.secrets_job(vec![Op::Backup { dir }], None)
    }

    // ----- the question about the vault of 3.0 --------------------------------------------------

    /// A vault of 3.0 waits to be taken over: once per run a toast says so, and the first time
    /// the Secrets page is open the question comes up as a dialog. Declining closes it; the
    /// banner on the page stays until the vault is taken over.
    pub(crate) fn secrets_first_start(&mut self) -> Task<Message> {
        if !self.secrets_on()
            || (self.secrets_ui.migration_toasted && self.secrets_ui.migration_opened)
        {
            return Task::none();
        }
        if matches!(self.secrets.state(), VaultState::Unreadable(_)) {
            // No question to ask (nothing can be taken over): the toast says where to look.
            self.secrets_ui.migration_toasted = true;
            self.secrets_ui.migration_opened = true;
            self.show_toast(
                tr("Vault found, but it cannot be read. Settings → Password manager → Vault says more.").to_owned(),
            );
            return Task::none();
        }
        if self.secrets.legacy_info().is_none() {
            // Nothing to take over (and nothing will appear in this run).
            self.secrets_ui.migration_toasted = true;
            self.secrets_ui.migration_opened = true;
            return Task::none();
        }
        if !self.secrets_ui.migration_toasted {
            self.secrets_ui.migration_toasted = true;
            self.show_toast(
                tr("A vault of the earlier version was found. Settings → Password manager → Vault takes it over.")
                    .to_owned(),
            );
        }
        let on_page = self.settings_dialog.as_ref().is_some_and(|dialog| {
            dialog.category.section() == crate::settings_ui::Section::Passwords
        });
        if !on_page || self.secrets_ui.migration_opened {
            return Task::none();
        }
        self.secrets_ui.migration_opened = true;
        let request = self
            .settings_dialog
            .as_mut()
            .and_then(|dialog| dialog.open_vault_dialog(Open::Migrate));
        match request {
            Some(request) => self.secrets_dialog_request(request),
            None => Task::none(),
        }
    }
}

/// The restore on its thread: the backup is opened with the credential the user gave.
fn restore_job(
    restore: Restore,
    target: &Path,
    injected: Option<std::sync::Arc<dyn Fido2>>,
) -> Result<Opened, OpError> {
    let real;
    let fido: &dyn Fido2 = match &injected {
        Some(fido) => fido.as_ref(),
        None => {
            real = ops::security_key();
            real.as_ref()
        }
    };
    let factors = Factors {
        fido,
        key_file: restore.key_file,
    };
    let credential = match (&restore.password, &restore.code) {
        (Some(password), _) => Credential::Password {
            password,
            factors: &factors,
        },
        (None, Some(Ok(code))) => Credential::Recovery(code),
        (None, Some(Err(err))) => return Err(OpError::Vault(err.clone())),
        (None, None) => return Err(OpError::Vault(Error::Unlock)),
    };
    Vault::restore(
        crate::modules::secrets::app::env(),
        &restore.file,
        target,
        credential,
        RestoreOptions {
            allow_weaker: restore.allow_weaker,
        },
    )
    .map(|vault| Opened {
        vault,
        recovery: None,
        full_unlock: None,
        backup: None,
    })
    .map_err(OpError::from)
}
