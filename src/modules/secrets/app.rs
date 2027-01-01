// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina Secrets in the application (the vault is `secrets/`, the page `settings_secrets.rs`).
//!
//! * The page's work: making the vault, unlocking it (both on a background thread: Argon2 takes
//!   about half a second, a security key waits for its touch), locking, storing, deleting,
//!   changing the password (the derivation on a background thread too), showing a value for a
//!   moment and copying one. The vault answers through a [`Handoff`]: taken once, wiped
//!   (dropped) when nobody takes it.
//! * A copy of a value goes to the clipboard as it is (presentation mode would mask it, and a
//!   pasted password shows nowhere) and never into the clipboard history; copies of terminal
//!   text that hold a value of the vault are not kept either (`modules::clipboard::history::has_secret` sees
//!   them through the redaction), and those kept before the vault knew them are forgotten
//!   when it opens or changes.
//! * When the vault locks itself (idle, screen lock) the page and the card forget what they
//!   showed, and a notice says so.
//! * Presentation mode learns the users and hosts of the vault's entries as names to mask.
//! * "Secret details…" in the palette lists the vault's names (a locked vault opens the page
//!   instead) and opens the secret card (`secret_card.rs`) for the one chosen.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use iced::Task;
use zeroize::Zeroizing;

use crate::i18n::{fill, tr};
use crate::modules::secrets::session::factors::Factors;
use crate::modules::secrets::session::ops::{self, Changed, CreateSpec, Done, Op, OpError};
use crate::modules::secrets::session::{BootTime, VaultState};
use crate::modules::secrets::settings::{self as settings_secrets, Phase, Request, Row, Shown};
use crate::modules::secrets::tools::clip::{Action as ClipAction, Clip};
use crate::modules::secrets::tools::{health, rotation};
use crate::modules::secrets::vault::{
    self as secrets, NewEntry, Password, SecretName, SecretValue,
};
use crate::modules::secrets::vault2::{
    Credential, Env, Error, KdfParams, OpenOptions, RecoveryCode, RekeyReport, Vault,
};
use crate::{updater, App, Message};

/// A result handed from a background thread to the app once.
pub(crate) struct Handoff<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Handoff<T> {
    fn clone(&self) -> Self {
        Handoff(self.0.clone())
    }
}

impl<T> Handoff<T> {
    pub(crate) fn new(value: T) -> Self {
        Handoff(Arc::new(Mutex::new(Some(value))))
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl<T> std::fmt::Debug for Handoff<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handoff(<hidden>)")
    }
}

/// How a vault came to be open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum How {
    Created,
    /// With the password (and the factor), or a recovery code.
    Unlocked,
    /// Quick unlock after the idle lock; `full` is when the vault was last opened in full.
    Quick,
    /// Imported from the vault of 3.0.
    Imported,
    /// A backup was restored.
    Restored,
}

/// An opened vault and what came with it.
pub(crate) struct Opened {
    pub vault: Vault,
    /// The recovery code of a new or imported vault: shown once.
    pub recovery: Option<RecoveryCode>,
    /// Quick unlock: the time of the last full unlock.
    pub full_unlock: Option<BootTime>,
    /// The copy of the vault of 3.0 that the import made first.
    pub backup: Option<std::path::PathBuf>,
}

/// The vault comes back from a job, with its outcome.
pub(crate) struct JobDone {
    /// `None`: the thread died; the vault went with it (wiped).
    pub vault: Option<Vault>,
    pub result: Result<Vec<Done>, OpError>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// A vault was made, unlocked or imported, or why not.
    Opened(How, Handoff<Result<Opened, OpError>>),
    /// A job of `secrets_job` ended.
    Job(Handoff<JobDone>),
    /// A shown value may have to go (every second while one is shown).
    RevealTick,
    /// The security key was touched (or not) for showing this secret.
    Touched(
        String,
        Result<(), crate::modules::secrets::vault::FidoError>,
    ),
    /// The clipboard as it is now, read for the copy of this number (see `secret_clip_due`).
    ClipRead(u64, Option<String>),
    /// A message of the secret card.
    Card(crate::modules::secrets::card::Msg),
    /// A button of the lock bar (`vaultui::lock::bar`).
    Bar(crate::modules::secrets::vaultui::lock::bar::BarMsg),
    /// A background result for the password managers (`secret_sources/`).
    Sources(crate::modules::secrets::sources::app::Done),
    /// How long one Argon2id run with these parameters takes here (`None`: no memory for it).
    Measured(KdfParams, Option<std::time::Duration>),
}

/// What the palette asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    /// "Secret details…": the list of the vault's names.
    List,
    /// The card of this secret.
    Show(String),
}

/// What the Secrets page shows besides the vault's list: results the user has to see once
/// (a recovery code), the progress of a long job, the import. The pages read it, nothing else
/// writes to it but the code in this file.
#[derive(Default)]
pub(crate) struct SecretsUi {
    /// The recovery code of a new vault or of "New recovery code": shown once, wiped when the
    /// user says it is written down ([`App::secrets_recovery_seen`]).
    pub recovery_code: Option<Zeroizing<String>>,
    /// The progress of the running job.
    pub progress: ops::Shared,
    /// What the running job is.
    pub working: Option<Working>,
    /// The import of the vault of 3.0.
    pub import: ImportUi,
    /// The last result of a job: the text, and whether it is an error.
    pub result: Option<(String, bool)>,
    /// The copy that is cleared from the clipboard when its time is up
    /// ([`App::secret_clip_due`]), and the one whose clipboard read is under way.
    pub clip: Option<Clip>,
    pub clip_reading: Option<Clip>,
    pub clip_count: u64,
    /// How long one Argon2id run takes on this device for these parameters (`None`: not enough
    /// memory); measured once per run on a thread, one setting at a time (see
    /// `vaultui::dialogs::app`).
    pub calibrated: Vec<(KdfParams, Option<std::time::Duration>)>,
    /// A measurement runs; the levels of the dialogs are wanted too.
    pub measuring: bool,
    pub measure_levels: bool,
    /// The question about the vault of 3.0 was asked in this run (toast, dialog).
    pub migration_toasted: bool,
    pub migration_opened: bool,
    /// When the folder of the weekly backup was looked at last (Unix seconds).
    pub backup_checked: Option<i64>,
    /// Tests: the thread steps run in place, with this security key in place of the real tools.
    #[cfg(test)]
    pub inline: Option<std::sync::Arc<dyn crate::modules::secrets::vault::Fido2>>,
    /// The lock bar under the tab bar: whether its list of waiting accesses is open.
    pub bar: crate::modules::secrets::vaultui::lock::bar::BarState,
}

impl SecretsUi {
    /// Whether a copy waits to be cleared (the once-a-second check runs for it).
    pub fn clip_pending(&self) -> bool {
        self.clip.is_some()
    }

    /// The measured unlock time, if it was measured for `kdf`.
    pub fn unlock_time_of(&self, kdf: KdfParams) -> Option<std::time::Duration> {
        self.calibrated
            .iter()
            .find(|(measured, _)| *measured == kdf)
            .and_then(|(_, time)| *time)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Working {
    Creating,
    Unlocking,
    Quick,
    Job,
    Importing,
}

#[derive(Default)]
pub(crate) struct ImportUi {
    /// The copy of the old vault made before the import.
    pub backup: Option<std::path::PathBuf>,
    pub error: Option<String>,
}

#[cfg(test)]
thread_local! {
    /// One counter store per test (a thread), so what the vault remembers (the strongest
    /// settings it had, the newest counter) holds from one step of a test to the next.
    static TEST_ENV: Env = crate::modules::secrets::vault2::test_env();
}

pub(crate) fn env() -> Env {
    #[cfg(not(test))]
    return Env::system();
    #[cfg(test)]
    return TEST_ENV.with(Env::clone);
}

fn entry_again_of(entry: &NewEntry) -> NewEntry {
    NewEntry {
        value: entry.value.clone(),
        user: entry.user.clone(),
        note: entry.note.clone(),
        approval: entry.approval,
        used_in: entry.used_in.clone(),
    }
}

fn entry_again(entry: &secrets::Entry) -> NewEntry {
    NewEntry {
        value: entry.value().clone(),
        user: entry.user().map(str::to_owned),
        note: entry.note().to_owned(),
        approval: entry.approval(),
        used_in: entry.used_in().to_vec(),
    }
}

/// Opens the vault (on a background thread).
pub(crate) fn unlock_job(
    path: &std::path::Path,
    password: &Password,
    key_file: Option<std::path::PathBuf>,
) -> Result<Opened, OpError> {
    let fido = ops::security_key();
    let factors = Factors {
        fido: fido.as_ref(),
        key_file,
    };
    let vault = Vault::open(
        env(),
        path,
        Credential::Password {
            password,
            factors: &factors,
        },
        OpenOptions::default(),
    )?;
    Ok(Opened {
        vault,
        recovery: None,
        full_unlock: None,
        backup: None,
    })
}

/// The operations of a job, one after the other (a thread). `fido`: tests pass a fake key.
fn run_job(
    mut vault: Vault,
    operations: Vec<Op>,
    key_file: Option<std::path::PathBuf>,
    progress: &ops::Shared,
    fido: Option<Arc<dyn crate::modules::secrets::vault::Fido2>>,
) -> JobDone {
    let mut done = Vec::new();
    for op in operations {
        let result = match &fido {
            Some(fido) => ops::run_with(&mut vault, op, key_file.clone(), progress, fido.as_ref()),
            None => ops::run(&mut vault, op, key_file.clone(), progress),
        };
        match result {
            Ok(one) => done.push(one),
            Err(err) => {
                return JobDone {
                    vault: Some(vault),
                    result: Err(err),
                }
            }
        }
    }
    JobDone {
        vault: Some(vault),
        result: Ok(done),
    }
}

impl App {
    /// Whether the module is on (see `modules.toml`). Off, the vault stays locked and nothing of
    /// it answers.
    pub(crate) fn secrets_on(&self) -> bool {
        self.modules.is_enabled(super::ID)
    }

    /// The lock rules that apply now: the settings, tightened by the system policy.
    pub(crate) fn secret_rules(&self) -> crate::modules::secrets::session::LockRules {
        self.settings
            .secrets
            .effective(&crate::policy::current().secrets)
    }

    /// The module was switched off: the vault is locked (key and values wiped, the file stays),
    /// the password managers lock with it, scripts are not served and every card, form and
    /// background answer that could bring a value back is dropped. The filler needs this module,
    /// so it went off before (see `password_stop`).
    pub(crate) fn secrets_stop_all(&mut self) {
        self.secrets.quit();
        // The managers follow the lock (`secrets_sync`); their listings are forgotten.
        let task = self.secrets_sync();
        self.command_tasks.push(task);
        self.secret_access.stop();
        super::access::stop();
        for win in self.windows_mut() {
            win.secret_card = None;
        }
        self.secrets_ui = SecretsUi::default();
        if let Some(dialog) = &mut self.settings_dialog {
            // What was typed on the page (a password, a PIN, a value) is wiped with it.
            dialog.secrets = settings_secrets::State::default();
        }
    }

    /// The security key tools tests stand in for the real ones (`None`: the real ones).
    pub(crate) fn secrets_fido(&self) -> Option<Arc<dyn crate::modules::secrets::vault::Fido2>> {
        #[cfg(test)]
        return self.secrets_ui.inline.clone();
        #[cfg(not(test))]
        None
    }

    /// What the "Secrets" page shows of the vault now.
    pub(crate) fn secrets_page_refresh(&mut self) {
        let rules = self.secret_rules();
        let job = settings_secrets::JobInfo {
            working: self.secrets_ui.working,
            progress: self
                .secrets_ui
                .working
                .and_then(|_| self.secrets_ui.progress.get()),
            result: self.secrets_ui.result.clone(),
            recovery_code: self
                .secrets_ui
                .recovery_code
                .as_ref()
                .map(|code| settings_secrets::Typed::new(code.to_string())),
        };
        let extras = self.secrets_extras_shown();
        let mut shown = match self.secrets.vault() {
            Some(vault) => {
                let due = self.secrets_rotation_due();
                let status = vault.status();
                let kdf = status.locks.iter().find_map(|lock| lock.kdf);
                let factors = status
                    .locks
                    .iter()
                    .filter_map(|lock| match lock.kind {
                        crate::modules::secrets::vault2::LockType::PasswordWithFactor(kind) => {
                            Some(settings_secrets::FactorChip {
                                id: lock.id,
                                kind,
                                label: lock.label.clone(),
                            })
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                Shown {
                    phase: Phase::Unlocked,
                    has_key: !factors.is_empty(),
                    rows: vault
                        .entries()
                        .map(|(name, entry)| Row {
                            name: name.as_str().to_owned(),
                            user: entry.user().map(str::to_owned),
                            used_in: entry.used_in().to_vec(),
                            approval: entry.approval(),
                            changed: entry.changed(),
                            overdue_days: due
                                .iter()
                                .find(|due| due.name == name.as_str())
                                .map(rotation::Due::overdue_days),
                        })
                        .collect(),
                    info: settings_secrets::Info {
                        cipher: Some(status.cipher),
                        unlock: kdf.and_then(|kdf| self.secrets_ui.unlock_time_of(kdf)),
                        kdf,
                        factors,
                        recovery: status.locks.iter().any(|lock| {
                            lock.kind == crate::modules::secrets::vault2::LockType::Recovery
                        }),
                        counter_missing: matches!(
                            status.keyring,
                            crate::modules::secrets::vault2::KeyringState::Missing(_)
                        ),
                        memory_weak: status.memory_lock
                            == crate::modules::secrets::vault2::MemoryLock::NotLocked
                            || !status.hardening.dumpable_off
                            || !status.hardening.core_limit_zero,
                        minutes_left: self.secrets.status(&rules).minutes_left,
                    },
                    job,
                    ..Shown::default()
                }
            }
            None => match self.secrets.state() {
                VaultState::Unavailable => Shown {
                    phase: Phase::Unavailable,
                    job,
                    ..Shown::default()
                },
                VaultState::Locked => Shown {
                    phase: Phase::Locked,
                    quick: self.secrets.quick_offer(),
                    job,
                    ..Shown::default()
                },
                // Unlocked, but at work: the list comes back with the vault.
                VaultState::Busy | VaultState::Unlocked => Shown {
                    phase: Phase::Unlocked,
                    job,
                    ..self
                        .settings_dialog
                        .as_ref()
                        .map(|dialog| dialog.secrets.shown.clone())
                        .unwrap_or_default()
                },
                VaultState::Unreadable(_) => Shown {
                    phase: Phase::Unreadable,
                    unreadable: self.secrets.unreadable_path().map(|(path, which)| {
                        settings_secrets::UnreadableFile {
                            path: path.display().to_string(),
                            legacy: which == crate::modules::secrets::session::Which::Legacy,
                        }
                    }),
                    job,
                    ..Shown::default()
                },
                VaultState::NoVault | VaultState::MigrationPending(_) => Shown {
                    job,
                    ..Shown::default()
                },
            },
        };
        let columns = self.settings.secrets.table_columns.clone();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.secrets.table.show_only(&columns);
        }
        shown.extras = extras;
        shown.clip_secs = rules.clipboard_clear.map(|after| after.as_secs());
        self.secrets_extra_shown(&mut shown);
        if let Some(dialog) = &mut self.settings_dialog {
            if dialog.secrets.shown != shown {
                dialog.secrets.show(shown);
            }
        }
        self.secret_sources_page_refresh();
    }

    fn secrets_page(&mut self) -> Option<&mut settings_secrets::State> {
        self.settings_dialog
            .as_mut()
            .map(|dialog| &mut dialog.secrets)
    }

    fn secrets_finished(&mut self, text: &str, error: bool) {
        self.secrets_ui.result = Some((text.to_owned(), error));
        if let Some(page) = self.secrets_page() {
            page.finished(text.to_owned(), error);
        }
    }

    /// The vault opened or changed: copies kept before that hold one of its values go.
    fn secrets_forget_clips(&self) {
        self.clips
            .borrow_mut()
            .forget(|text| !secrets::mask::finds(text).is_empty());
    }

    /// The user wrote the recovery code down: it is wiped.
    pub(crate) fn secrets_recovery_seen(&mut self) {
        self.secrets_ui.recovery_code = None;
    }

    // ----- commands for the pages (the UI of the Secrets page and its dialogs) --------------

    /// Makes the vault (a thread). The result arrives as `Msg::Opened(How::Created, ..)`.
    pub(crate) fn secrets_create_vault(&mut self, spec: CreateSpec) -> Task<Message> {
        let Some(path) = self.secrets.path().map(std::path::Path::to_path_buf) else {
            self.secrets_finished(tr("There is no vault yet."), true);
            return Task::none();
        };
        // Nothing is made over a file that is there (also one the page does not offer to
        // replace); the vault itself refuses again at the moment it writes.
        if matches!(
            self.secrets.state(),
            VaultState::Locked
                | VaultState::Busy
                | VaultState::Unlocked
                | VaultState::Unreadable(crate::modules::secrets::session::Which::Current)
        ) {
            self.secrets_finished(&Error::Exists.to_string(), true);
            return Task::none();
        }
        self.secrets_ui.working = Some(Working::Creating);
        let fido = self.secrets_fido();
        let make = move || {
            match fido {
                Some(fido) => ops::create_with(env(), &path, spec, fido.as_ref()),
                None => ops::create(env(), &path, spec),
            }
            .map(|(vault, recovery)| Opened {
                vault,
                recovery,
                full_unlock: None,
                backup: None,
            })
        };
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            self.secrets_opened(How::Created, make());
            return Task::none();
        }
        Task::perform(updater::blocking(make), |result| {
            let result =
                result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
            Message::Secrets(Msg::Opened(How::Created, Handoff::new(result)))
        })
    }

    /// Unlocks with the password; `key_file` for a lock whose factor is a key file.
    pub(crate) fn secrets_unlock_with(
        &mut self,
        password: Password,
        key_file: Option<std::path::PathBuf>,
    ) -> Task<Message> {
        let Some(path) = self.secrets.path().map(std::path::Path::to_path_buf) else {
            return Task::none();
        };
        // A screen lock while it runs keeps the vault locked (see `Secrets::opened`).
        self.secrets.begin_unlock();
        self.secrets_ui.working = Some(Working::Unlocking);
        Task::perform(
            updater::blocking(move || unlock_job(&path, &password, key_file)),
            |result| {
                let result =
                    result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
                Message::Secrets(Msg::Opened(How::Unlocked, Handoff::new(result)))
            },
        )
    }

    /// Unlocks with the recovery code.
    pub(crate) fn secrets_unlock_recovery(&mut self, code: RecoveryCode) -> Task<Message> {
        let Some(path) = self.secrets.path().map(std::path::Path::to_path_buf) else {
            return Task::none();
        };
        self.secrets.begin_unlock();
        self.secrets_ui.working = Some(Working::Unlocking);
        Task::perform(
            updater::blocking(move || {
                Vault::open(
                    env(),
                    &path,
                    Credential::Recovery(&code),
                    OpenOptions::default(),
                )
                .map(|vault| Opened {
                    vault,
                    recovery: None,
                    full_unlock: None,
                    backup: None,
                })
                .map_err(OpError::from)
            }),
            |result| {
                let result =
                    result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
                Message::Secrets(Msg::Opened(How::Unlocked, Handoff::new(result)))
            },
        )
    }

    /// Quick unlock after the idle lock (the page offers it while
    /// `secrets.status(..).quick` says so).
    pub(crate) fn secrets_quick_unlock(&mut self) -> Task<Message> {
        let Some(job) = self.secrets.quick_job() else {
            return Task::none();
        };
        self.secrets.begin_unlock();
        self.secrets_ui.working = Some(Working::Quick);
        Task::perform(
            updater::blocking(move || {
                job.run(env())
                    .map(|(vault, full)| Opened {
                        vault,
                        recovery: None,
                        full_unlock: Some(full),
                        backup: None,
                    })
                    .map_err(OpError::from)
            }),
            |result| {
                let result =
                    result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
                Message::Secrets(Msg::Opened(How::Quick, Handoff::new(result)))
            },
        )
    }

    /// Runs `ops` one after the other on the open vault (a thread). While it runs the vault
    /// cannot be read; the progress is `secrets_ui.progress`. The result arrives as
    /// `Msg::Job`; [`App::secrets_message`] puts the vault back and says what came of it.
    pub(crate) fn secrets_job(
        &mut self,
        operations: Vec<Op>,
        key_file: Option<std::path::PathBuf>,
    ) -> Task<Message> {
        let Some(vault) = self.secrets.start_job() else {
            self.secrets_finished(
                tr("Unlock the vault first (Settings → Password manager → Vault)."),
                true,
            );
            return Task::none();
        };
        self.secrets_ui.working = Some(Working::Job);
        let progress = self.secrets_ui.progress.clone();
        let fido = self.secrets_fido();
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            let done = run_job(vault, operations, key_file, &progress, fido);
            self.secrets_job_done(done);
            return Task::none();
        }
        Task::perform(
            updater::blocking(move || run_job(vault, operations, key_file, &progress, fido)),
            |result| match result {
                Ok(done) => Message::Secrets(Msg::Job(Handoff::new(done))),
                // The thread panicked: the vault is gone with it (wiped); nothing comes back.
                Err(_) => Message::Secrets(Msg::Job(Handoff::new(JobDone {
                    vault: None,
                    result: Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))),
                }))),
            },
        )
    }

    /// Imports the vault of 3.0 (a thread): `password` opens the old one and becomes the new
    /// one's password. A copy of the old file is made first, the old file stays untouched.
    pub(crate) fn secrets_import(&mut self, password: Password, spec: CreateSpec) -> Task<Message> {
        let (Some(new), Some(old)) = (
            self.secrets.path().map(std::path::Path::to_path_buf),
            self.secrets.legacy_path().map(std::path::Path::to_path_buf),
        ) else {
            return Task::none();
        };
        self.secrets_ui.working = Some(Working::Importing);
        self.secrets_ui.import = ImportUi::default();
        let progress = self.secrets_ui.progress.clone();
        let injected = self.secrets_fido();
        let work = move || {
            let real;
            let fido: &dyn crate::modules::secrets::vault::Fido2 = match &injected {
                Some(fido) => fido.as_ref(),
                None => {
                    real = ops::security_key();
                    real.as_ref()
                }
            };
            crate::modules::secrets::vault2::migrate_legacy(
                env(),
                &old,
                &new,
                &password,
                fido,
                (spec.cipher, spec.params),
                &mut |p| progress.set(p),
            )
            .map(|migrated| Opened {
                vault: migrated.vault,
                recovery: Some(migrated.recovery_code),
                full_unlock: None,
                backup: Some(migrated.backup),
            })
            .map_err(OpError::from)
        };
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            self.secrets_opened(How::Imported, work());
            return Task::none();
        }
        Task::perform(updater::blocking(work), |result| {
            let result =
                result.unwrap_or(Err(OpError::Vault(Error::Io(std::io::ErrorKind::Other))));
            Message::Secrets(Msg::Opened(How::Imported, Handoff::new(result)))
        })
    }

    // ----- what the old page of this module asks for ---------------------------------------

    /// Something the "Secrets" page asks for.
    pub(crate) fn secrets_request(&mut self, request: Request) -> Task<Message> {
        if !self.secrets_on() {
            return Task::none();
        }
        let task = match request {
            Request::Unlock => self.secrets_unlock(),
            Request::UnlockRecovery => self.secrets_unlock_by_code(),
            Request::QuickUnlock => self.secrets_quick_unlock(),
            Request::Lock => {
                if self.secrets.lock() {
                    self.secrets_page_refresh();
                    self.secrets_finished(tr("The vault is locked."), false);
                }
                Task::none()
            }
            Request::Edit(name) => {
                self.secrets.touch();
                let entry = SecretName::new(&name)
                    .ok()
                    .and_then(|key| self.secrets.vault()?.get(&key).cloned());
                if let (Some(entry), Some(page)) = (entry, self.secrets_page()) {
                    page.edit(&name, &entry);
                }
                Task::none()
            }
            Request::Save => {
                self.secrets_save();
                Task::none()
            }
            Request::Delete(name) => {
                let result = match (SecretName::new(&name), self.secrets.vault_mut()) {
                    (Ok(key), Some(vault)) => vault.remove(&key).map(|_| ()),
                    _ => Err(Error::NoVault),
                };
                match result {
                    Ok(()) => self.secrets_finished(tr("The secret is deleted."), false),
                    Err(err) => self.secrets_finished(&err.to_string(), true),
                }
                Task::none()
            }
            Request::Rotate(name) => {
                self.secrets.touch();
                let entry = SecretName::new(&name)
                    .ok()
                    .and_then(|key| self.secrets.vault()?.get(&key).cloned());
                if let (Some(entry), Some(page)) = (entry, self.secrets_page()) {
                    page.rotate(&name, &entry);
                }
                Task::none()
            }
            Request::Rename(from, to) => {
                self.secrets_rename(&from, &to);
                Task::none()
            }
            Request::Reveal(name, touch) => {
                self.secrets.touch();
                if touch {
                    self.secrets_reveal_after_touch(name)
                } else {
                    self.secrets_reveal(&name);
                    Task::none()
                }
            }
            Request::Copy(name) => {
                self.secrets.touch();
                // A vault name is copied at once; an entry of a password manager (`kdbx:…`,
                // `bw:…`, `keyring:…`) is read on a thread first.
                match crate::modules::secrets::sources::SecretRef::new(&name) {
                    Ok(crate::modules::secrets::sources::SecretRef::Vault(key)) => {
                        let value = self
                            .secrets
                            .vault()
                            .and_then(|vault| Some(vault.get(&key)?.value().clone()));
                        match value {
                            Some(value) => self.copy_secret(&value),
                            None => Task::none(),
                        }
                    }
                    Ok(entry) => self.secret_sources_copy_named(&entry),
                    Err(_) => Task::none(),
                }
            }
            Request::Sources(request) => self.secret_sources_request(request),
            Request::Dialog(request) => self.secrets_dialog_request(request),
            Request::Extras(request) => self.secrets_extras_request(request),
            Request::Columns(columns) => {
                let mut settings = self.settings.clone();
                settings.secrets.table_columns = columns;
                self.update_message(Message::settings_changed(settings))
            }
        };
        self.secrets_page_refresh();
        task
    }

    fn secrets_unlock(&mut self) -> Task<Message> {
        let Some((password, key_file)) = self.secrets_page().map(|page| page.take_unlock()) else {
            return Task::none();
        };
        self.secrets_unlock_with(password, key_file)
    }

    fn secrets_unlock_by_code(&mut self) -> Task<Message> {
        let Some(code) = self.secrets_page().map(|page| page.take_recovery()) else {
            return Task::none();
        };
        match RecoveryCode::parse(&code) {
            Ok(code) => self.secrets_unlock_recovery(code),
            Err(err) => {
                self.secrets_finished(&err.to_string(), true);
                Task::none()
            }
        }
    }

    /// Shows the value of `name` on the page for a moment (never while presentation mode is on).
    fn secrets_reveal(&mut self, name: &str) {
        let entry = SecretName::new(name)
            .ok()
            .and_then(|key| self.secrets.vault()?.get(&key).cloned());
        if let (Some(entry), false) = (entry, self.present.on) {
            if let Some(page) = self.secrets_page() {
                page.reveal(name, entry.value(), Instant::now());
            }
        }
    }

    /// A secret of the level "ask and touch": the security key is touched first (a thread),
    /// then [`Msg::Touched`] shows the value.
    fn secrets_reveal_after_touch(&mut self, name: String) -> Task<Message> {
        use crate::modules::secrets::access::broker::Source;
        let credentials = self
            .secrets
            .vault()
            .map(Source::credentials)
            .unwrap_or_default();
        if credentials.is_empty() {
            self.secrets_finished(
                tr("This secret asks for a security key, but the vault has none."),
                true,
            );
            return Task::none();
        }
        let fido = self.secrets_fido();
        let touch = move || {
            let fido: Arc<dyn crate::modules::secrets::vault::Fido2> = match fido {
                Some(fido) => fido,
                None => match crate::modules::secrets::vault::Fido2Cli::find() {
                    Ok(cli) => Arc::new(cli),
                    Err(err) => return Err(err),
                },
            };
            let mut last = crate::modules::secrets::vault::FidoError::NotConfirmed;
            for credential in &credentials {
                match fido.touch(credential) {
                    Ok(()) => return Ok(()),
                    Err(err) => last = err,
                }
            }
            Err(last)
        };
        #[cfg(test)]
        if self.secrets_ui.inline.is_some() {
            return self.secrets_message(Msg::Touched(name, touch()));
        }
        let shown = name.clone();
        Task::perform(updater::blocking(touch), move |result| {
            let result =
                result.unwrap_or(Err(crate::modules::secrets::vault::FidoError::NotConfirmed));
            Message::Secrets(Msg::Touched(shown.clone(), result))
        })
    }

    /// The new name of a secret: out with the old, in with the new (or back).
    fn secrets_rename(&mut self, from: &str, to: &str) {
        let result = (|| -> Result<(), Error> {
            let from = SecretName::new(from).map_err(Error::Name)?;
            let to = SecretName::new(to).map_err(Error::Name)?;
            let vault = self.secrets.vault_mut().ok_or(Error::NoVault)?;
            let before = vault.get(&from).map(entry_again).ok_or(Error::NoVault)?;
            if from.same_ignoring_case(&to) {
                return vault.put_renamed(&from, to, entry_again_of(&before));
            }
            if vault.get(&to).is_some() {
                return Err(Error::NameTaken);
            }
            vault.put(to, entry_again_of(&before))?;
            vault.remove(&from)?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.secrets.sync_mask();
                self.secrets_forget_clips();
                if let Some(page) = self.secrets_page() {
                    page.renamed(Ok(tr("The secret is renamed.").to_owned()));
                }
            }
            Err(err) => {
                let text = match err {
                    Error::NameTaken => tr("A secret with this name exists already.").to_owned(),
                    other => other.to_string(),
                };
                if let Some(page) = self.secrets_page() {
                    page.renamed(Err(text));
                }
            }
        }
    }

    fn secrets_save(&mut self) {
        let Some((original, name, entry)) = self.secrets_page().and_then(|page| page.take_save())
        else {
            return;
        };
        let result = (|| -> Result<(), Error> {
            let vault = self.secrets.vault_mut().ok_or(Error::NoVault)?;
            let renamed = original.as_ref().filter(|old| **old != name);
            if renamed.is_none() && original.is_none() && vault.get(&name).is_some() {
                return Err(Error::NameTaken);
            }
            match renamed {
                // Another case of the same name: one write replaces the old by the new.
                Some(old) if old.same_ignoring_case(&name) => {
                    vault.put_renamed(old, name, entry)?;
                }
                Some(old) => {
                    if vault.get(&name).is_some() {
                        return Err(Error::NameTaken);
                    }
                    vault.put(name, entry)?;
                    vault.remove(old)?;
                }
                None => vault.put(name, entry)?,
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.secrets.sync_mask();
                self.secrets_forget_clips();
                if let Some(page) = self.secrets_page() {
                    page.saved(tr("The secret is saved.").to_owned());
                }
            }
            Err(err) => {
                let text = match err {
                    Error::NameTaken => tr("A secret with this name exists already.").to_owned(),
                    other => other.to_string(),
                };
                if let Some(page) = self.secrets_page() {
                    page.save_failed(text);
                }
            }
        }
    }

    pub(crate) fn secrets_message(&mut self, message: Msg) -> Task<Message> {
        if !self.secrets_on() {
            // An unlock that was on its way finishes into nothing: the vault it opened is
            // dropped (wiped) here, never installed.
            match message {
                Msg::Opened(_, result) => drop(result.take()),
                Msg::Job(done) => drop(done.take()),
                _ => {}
            }
            return Task::none();
        }
        match message {
            Msg::Opened(how, result) => {
                let Some(result) = result.take() else {
                    return Task::none();
                };
                let refocus = self.secrets_refocus(how, result.is_err());
                self.secrets_opened(how, result);
                // How long one unlock takes with the vault's own settings.
                self.secrets_page_refresh();
                return Task::batch([
                    self.secrets_measure_next(),
                    refocus.map_or_else(Task::none, iced::widget::operation::focus),
                ]);
            }
            Msg::Measured(params, time) => {
                self.secrets_ui.measuring = false;
                self.secrets_ui.calibrated.push((params, time));
                self.secrets_page_refresh();
                return self.secrets_measure_next();
            }
            Msg::Job(done) => {
                let Some(done) = done.take() else {
                    return Task::none();
                };
                self.secrets_job_done(done);
            }
            Msg::RevealTick => {
                let now = Instant::now();
                if let Some(page) = self.secrets_page() {
                    page.expire(now);
                }
                for win in self.windows_mut() {
                    if let Some(card) = &mut win.secret_card {
                        card.expire(now);
                    }
                }
            }
            Msg::Touched(name, result) => match result {
                Ok(()) => self.secrets_reveal(&name),
                Err(err) => self.secrets_finished(err.message(), true),
            },
            Msg::ClipRead(token, current) => return self.secret_clip_read(token, current),
            Msg::Bar(message) => return self.secrets_lock_bar_message(message),
            Msg::Card(message) => return self.secret_card_message(message),
            Msg::Sources(done) => return self.secret_sources_done(done),
        }
        self.secrets_page_refresh();
        Task::none()
    }

    /// The field that gets the keyboard back after a failed unlock. The notice with the reason
    /// appears above the form and shifts it in the widget tree, so the text field loses its real
    /// focus while the ring still shows it: it is given back by id.
    pub(crate) fn secrets_refocus(&self, how: How, failed: bool) -> Option<&'static str> {
        let page = self
            .settings_dialog
            .as_ref()
            .map(|dialog| &dialog.secrets)?;
        (failed && how == How::Unlocked && !page.dialogs.is_open()).then_some(if page.options {
            settings_secrets::RECOVERY_FIELD
        } else {
            settings_secrets::PASSWORD_FIELD
        })
    }

    /// A job ended: the vault is back (or wiped, if the vault locked meanwhile).
    fn secrets_job_done(&mut self, done: JobDone) {
        self.secrets_ui.working = None;
        let JobDone { vault, result } = done;
        if !self.secrets.finish_job(vault) {
            // The change was written before the lock came. A new recovery code it made (the old
            // one is void by now) is still owed to the user: it is shown, not dropped.
            let owed = result.ok().and_then(|done| {
                done.into_iter().find_map(|one| match one {
                    Done::Rekeyed(report) | Done::Renewed(_, Ok(report)) => report.recovery_code,
                    _ => None,
                })
            });
            match owed {
                Some(code) => {
                    self.secrets_ui.recovery_code = Some(code.to_text());
                    self.secrets_finished(
                        tr("The vault was locked while it worked, after the change was saved. Write the new recovery code down, then unlock the vault again."),
                        false,
                    );
                }
                None => self.secrets_finished(tr("The vault was locked while it worked."), true),
            }
            return;
        }
        self.secrets_forget_clips();
        let outcome = match result {
            Ok(done) => {
                let mut text = tr("The change is saved.").to_owned();
                let mut failed = false;
                for one in done {
                    match one {
                        Done::Rekeyed(report) => {
                            text = self.secrets_new_key(report, tr("The vault has a new key."));
                        }
                        Done::Renewed(changed, Ok(report)) => {
                            let first = match changed {
                                Changed::Password => {
                                    tr("The password is changed and the vault has a new key.")
                                }
                                Changed::FirstFactor => {
                                    tr("The lock is added and the vault has a new key.")
                                }
                                Changed::LockRemoved => {
                                    tr("The lock is removed and the vault has a new key.")
                                }
                                Changed::RecoveryCode => {
                                    tr("The vault has a new recovery code and a new key.")
                                }
                            };
                            text = self.secrets_new_key(report, first);
                        }
                        Done::Renewed(_, Err(err)) => {
                            failed = true;
                            text = fill(
                                tr("The change is saved, but the vault could not get a new key: {error} Until it gets one, a copy of the vault from before unlocks its entries with the old password, code or key. Use \"New cipher or new key\" once every key and key file is at hand."),
                                &[("error", &err.to_string())],
                            );
                        }
                        Done::PasswordChanged(dropped) => {
                            text = tr("The password is changed.").to_owned();
                            if !dropped.is_empty() {
                                text = fill(
                                    tr("The password is changed. {count} lock(s) without their key were removed."),
                                    &[("count", &dropped.len().to_string())],
                                );
                            }
                        }
                        Done::BackedUp(path) => {
                            let name = path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            text = fill(tr("The backup is written: {name}"), &[("name", &name)]);
                        }
                        Done::LockAdded | Done::FactorsRemoved => {}
                    }
                }
                if failed {
                    Err(text)
                } else {
                    Ok(text)
                }
            }
            Err(err) => Err(err.to_string()),
        };
        match outcome {
            Ok(text) => self.secrets_finished(&text, false),
            Err(text) => self.secrets_finished(&text, true),
        }
    }

    /// The text for a new vault key (`first`, or what went wrong beside it); a new recovery
    /// code is shown.
    fn secrets_new_key(&mut self, report: RekeyReport, first: &str) -> String {
        if let Some(code) = &report.recovery_code {
            self.secrets_ui.recovery_code = Some(code.to_text());
        }
        if report.old_copy_left {
            return tr("The vault has a new key, but the copy of the old vault next to it (the file ending in .prev) could not be removed. It still opens with the old password: delete it yourself.").to_owned();
        }
        if report.keys_not_moved {
            return tr("The vault has a new key, but the keys of the KeePass files could not be moved to it and were removed. Unlock those files by hand and switch on \"Unlock with the vault\" again.").to_owned();
        }
        if !report.dropped.is_empty() {
            return fill(
                tr("The vault has a new key. {count} lock(s) without their key were removed."),
                &[("count", &report.dropped.len().to_string())],
            );
        }
        first.to_owned()
    }

    /// A vault was made, unlocked or imported (or why not).
    pub(crate) fn secrets_opened(&mut self, how: How, result: Result<Opened, OpError>) {
        self.secrets_ui.working = None;
        match result {
            Ok(opened) => {
                let Opened {
                    vault,
                    recovery,
                    full_unlock,
                    backup,
                } = opened;
                let accepted = match full_unlock {
                    Some(full) => self.secrets.opened_quick(vault, full),
                    None => self.secrets.opened(vault),
                };
                if !accepted {
                    // The screen was locked while it ran. The vault is on the disk by now: the
                    // recovery code it was made with (shown once) must not be dropped.
                    if how == How::Imported {
                        self.secrets.imported();
                        self.secrets_ui.import.backup = backup;
                    }
                    match recovery {
                        Some(code) => {
                            self.secrets_ui.recovery_code = Some(code.to_text());
                            self.secrets_finished(
                                tr("The screen was locked meanwhile, after the vault was made. Write the recovery code down, then unlock the vault again."),
                                false,
                            );
                        }
                        None => self.secrets_finished(
                            tr("The screen was locked meanwhile: unlock the vault again."),
                            true,
                        ),
                    }
                    self.secrets_page_refresh();
                    return;
                }
                if how == How::Imported {
                    self.secrets.imported();
                    self.secrets_ui.import.backup = backup;
                }
                if let Some(code) = recovery {
                    self.secrets_ui.recovery_code = Some(code.to_text());
                }
                self.secrets_forget_clips();
                let text = match how {
                    How::Created => tr("The vault is created and unlocked."),
                    How::Imported => tr("The vault of the earlier version is taken over."),
                    How::Restored => tr("The backup is restored and the vault is unlocked."),
                    How::Unlocked | How::Quick => tr("The vault is unlocked."),
                };
                self.secrets_finished(text, false);
            }
            Err(err) => {
                if how == How::Imported {
                    self.secrets_ui.import.error = Some(err.to_string());
                    // The password was wrong (or the file is): it is typed again, not edited.
                    self.dialog_wipe_password();
                }
                self.secrets_finished(&err.to_string(), true);
            }
        }
        self.secrets_page_refresh();
    }

    /// The regular check (every second while it matters): locks by the rules, says so.
    pub(crate) fn secrets_tick(&mut self) {
        let rules = self.secret_rules();
        let Some(reason) = self.secrets.tick(&rules) else {
            return;
        };
        self.secrets_page_refresh();
        self.show_toast(reason.text().to_owned());
    }

    /// The once-a-second work of the dialogs: the progress bar of a long job moves, and the
    /// weekly backup is written when it is due.
    pub(crate) fn secrets_dialogs_tick(&mut self) -> Task<Message> {
        if self.secrets_ui.working.is_some() {
            self.secrets_page_refresh();
        }
        self.secrets_weekly_backup()
    }

    /// Whether a value is shown for a moment (the reveal timer runs).
    pub(crate) fn secrets_revealing(&self) -> bool {
        self.settings_dialog.as_ref().is_some_and(|dialog| {
            dialog.secrets.revealed.is_some() || dialog.secrets.table.revealed.is_some()
        }) || self.windows().any(|win| {
            win.secret_card
                .as_ref()
                .is_some_and(|card| card.revealed.is_some())
        })
    }

    /// After every message: the masking follows the vault; a locked vault closes the cards and
    /// locks the password managers (`secret_sources/`).
    pub(crate) fn secrets_sync(&mut self) -> Task<Message> {
        // Whatever opened the vault while the module is off, it does not stay open.
        if !self.secrets_on() {
            self.secrets.lock();
        }
        self.secrets.sync_mask();
        if self.secrets.mask_changed() {
            self.secrets_forget_clips();
        }
        if !self.secrets.is_unlocked() {
            for win in self.windows_mut() {
                win.secret_card = None;
            }
        }
        let sources = self.secret_sources_sync();
        let filler = self.password_vault_sync();
        let first = self.secrets_first_start();
        Task::batch([sources, filler, first])
    }

    /// "Secret details…" and its list.
    pub(crate) fn secrets_command(&mut self, command: Cmd) -> Task<Message> {
        use crate::palette_entries::{Command, Kind, PaletteEntry};
        if !self.secrets_on() {
            return Task::none();
        }
        let Some(vault) = self.secrets.vault() else {
            // Locked or none yet: the page that unlocks or makes it.
            self.show_toast(
                tr("Unlock the vault first (Settings → Password manager → Vault).").to_owned(),
            );
            self.open_settings();
            return self.settings_message(crate::settings_ui::Message::Select(
                crate::settings_ui::Category::Secrets,
            ));
        };
        match command {
            Cmd::List => {
                if vault.is_empty() {
                    self.show_toast(tr("The vault holds no secrets yet.").to_owned());
                    return Task::none();
                }
                let entries = vault
                    .entries()
                    .map(|(name, entry)| PaletteEntry {
                        id: format!("secret:{name}"),
                        kind: Kind::Secret,
                        title: name.as_str().to_owned(),
                        alt_title: None,
                        hint: entry
                            .user()
                            .map(str::to_owned)
                            .or_else(|| crate::modules::secrets::card::used_text(entry.used_in())),
                        shortcut: None,
                        command: Command::Secrets(Cmd::Show(name.as_str().to_owned())),
                        dimmed: false,
                    })
                    .collect();
                self.open_palette_list(entries, Kind::Secret)
            }
            Cmd::Show(name) => {
                let entry = SecretName::new(&name)
                    .ok()
                    .and_then(|key| vault.get(&key))
                    .map(|entry| crate::modules::secrets::card::State::new(&name, entry));
                self.secrets.touch();
                self.w.secret_card = entry;
                Task::none()
            }
        }
    }

    fn secret_card_message(
        &mut self,
        message: crate::modules::secrets::card::Msg,
    ) -> Task<Message> {
        use crate::modules::secrets::card::Msg as CardMsg;
        let Some(name) = self.w.secret_card.as_ref().map(|card| card.name.clone()) else {
            return Task::none();
        };
        let value = SecretName::new(&name)
            .ok()
            .and_then(|key| Some(self.secrets.vault()?.get(&key)?.value().clone()));
        self.secrets.touch();
        match message {
            CardMsg::Close => self.w.secret_card = None,
            CardMsg::Reveal => {
                let presenting = self.present.on;
                if let Some(card) = &mut self.w.secret_card {
                    match (&card.revealed, value) {
                        (Some(_), _) => card.revealed = None,
                        (None, Some(value)) if !presenting => card.reveal(&value, Instant::now()),
                        _ => {}
                    }
                }
            }
            CardMsg::Copy => {
                if let Some(value) = value {
                    return self.copy_secret(&value);
                }
            }
        }
        Task::none()
    }

    /// Keys while the secret card is open.
    pub(crate) fn secret_card_key(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
    ) -> Task<Message> {
        let Some(card) = self.w.secret_card.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(|message| Message::Secrets(Msg::Card(message)));
        match message {
            Some(message) => Task::batch([task, self.secret_card_message(message)]),
            None => task,
        }
    }

    /// Copies a value of the vault: as it is (not masked), never into the clipboard history,
    /// and out of the clipboard again after the time of the rule if it is still there.
    pub(crate) fn copy_secret(&mut self, value: &SecretValue) -> Task<Message> {
        let Some(text) = value.as_str() else {
            self.show_toast(tr("This value is no text; it cannot be copied.").to_owned());
            return Task::none();
        };
        let after = self.secret_rules().clipboard_clear;
        self.secrets_ui.clip = after.and_then(|after| {
            self.secrets_ui.clip_count += 1;
            Clip::new(text, Instant::now(), after, self.secrets_ui.clip_count)
        });
        self.secrets_ui.clip_reading = None;
        self.show_toast(match after {
            // No random numbers for the digest: nothing is tracked, so nothing is promised.
            Some(_) if self.secrets_ui.clip.is_none() => tr(
                "Copied. It could not be set to leave the clipboard by itself: clear the clipboard yourself.",
            )
            .to_owned(),
            Some(after) => fill(
                tr("Copied. It leaves the clipboard after {seconds} s if it is still there."),
                &[("seconds", &after.as_secs().to_string())],
            ),
            None => {
                tr("Copied. The clipboard history does not keep values of the vault.").to_owned()
            }
        });
        #[cfg(test)]
        self.present.copies.borrow_mut().push(text.to_owned());
        iced::clipboard::write(text.to_owned())
    }

    /// The once-a-second check: a copy whose time is up has the clipboard read; the answer
    /// decides ([`App::secret_clip_read`]).
    pub(crate) fn secret_clip_due(&mut self, now: Instant) -> Task<Message> {
        if !self
            .secrets_ui
            .clip
            .as_ref()
            .is_some_and(|clip| clip.is_due(now))
        {
            return Task::none();
        }
        let clip = self.secrets_ui.clip.take();
        let token = clip.as_ref().map_or(0, |clip| clip.token);
        self.secrets_ui.clip_reading = clip;
        iced::clipboard::read().map(move |current| Message::Secrets(Msg::ClipRead(token, current)))
    }

    /// The clipboard as it is: emptied only if it still holds the copy of this number.
    pub(crate) fn secret_clip_read(
        &mut self,
        token: u64,
        current: Option<String>,
    ) -> Task<Message> {
        let Some(clip) = self
            .secrets_ui
            .clip_reading
            .take()
            .filter(|c| c.token == token)
        else {
            return Task::none();
        };
        match clip.decide(current.as_deref()) {
            ClipAction::Clear => {
                self.show_toast(tr("The copied secret was removed from the clipboard.").to_owned());
                iced::clipboard::write(String::new())
            }
            ClipAction::Leave => Task::none(),
        }
    }

    /// Patina ends while a copy waits: the clipboard is read once more and emptied if it still
    /// holds that copy (a clipboard manager would keep the secret for good). Nothing waits:
    /// no task.
    pub(crate) fn secrets_quit_clip(&mut self) -> Task<Message> {
        let clip = (self.secrets_ui.clip.take()).or_else(|| self.secrets_ui.clip_reading.take());
        let Some(clip) = clip else {
            return Task::none();
        };
        iced::clipboard::read().then(move |current| match clip.decide(current.as_deref()) {
            ClipAction::Clear => iced::clipboard::write(String::new()),
            ClipAction::Leave => Task::none(),
        })
    }

    /// The health check of the vault (needs it unlocked): duplicates, old, unused, without a
    /// place of use. Names and numbers only.
    pub(crate) fn secrets_health(&self) -> Option<health::Report> {
        let vault = self.secrets.vault()?;
        let log = crate::modules::secrets::access::log::recent(
            crate::modules::secrets::access::log::KEEP,
        );
        let usage = health::Usage::from_log(log.iter());
        let limits = health::Limits {
            old_days: self.settings.secrets.rotation_days,
            ..health::Limits::default()
        };
        Some(health::check(
            vault.entries().map(|(name, entry)| (name.as_str(), entry)),
            &usage,
            crate::clock::now_secs(),
            limits,
        ))
    }

    /// The secrets that are due for a change by the global limit or their own (needs the vault
    /// unlocked).
    pub(crate) fn secrets_rotation_due(&self) -> Vec<rotation::Due> {
        let Some(vault) = self.secrets.vault() else {
            return Vec::new();
        };
        rotation::due(
            vault.entries().map(|(name, entry)| (name.as_str(), entry)),
            i64::try_from(crate::clock::now_secs()).unwrap_or(i64::MAX),
            self.settings.secrets.rotation_days,
        )
    }

    /// The users and hosts of the vault's entries and of the entries the password managers
    /// listed, for presentation mode (nothing while locked).
    pub(crate) fn secrets_names(&self) -> (Vec<String>, Vec<String>) {
        let mut hosts = Vec::new();
        let mut users = Vec::new();
        if let Some(vault) = self.secrets.vault() {
            for (_, entry) in vault.entries() {
                users.extend(entry.user().map(str::to_owned));
                for reference in entry.used_in() {
                    if let Some((user, host)) =
                        crate::modules::filler::password::reference_target(reference)
                    {
                        hosts.push(host.to_owned());
                        users.extend(user.map(str::to_owned));
                    }
                }
            }
        }
        // The entries the unlocked password managers listed (users, and the hosts of their URLs).
        for source in &self.secret_sources.list {
            for listed in &source.view.entries {
                users.extend(Some(listed.entry.user.clone()).filter(|user| !user.is_empty()));
                hosts.extend(crate::urlhost::host_of(&listed.entry.url));
            }
        }
        (hosts, users)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::secrets::settings::{Field, Msg as PageMsg, Typed};
    use crate::palette_entries;
    use crate::settings_ui::{Category, Message as SettingsMessage};

    fn typed(text: &str) -> Typed {
        Typed::new(text.to_owned())
    }

    fn page_msg(app: &mut App, msg: PageMsg) {
        let _ = app.update(Message::Settings(SettingsMessage::Secrets(msg)));
    }

    /// An app whose vault lives in `dir`, with the settings open at the "Secrets" page.
    fn app_in(dir: &crate::test_dir::TempDir) -> App {
        let mut app = crate::test_env::app();
        app.secrets =
            crate::modules::secrets::session::Secrets::new(Some(dir.path().join("vault")));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        app
    }

    fn page(app: &App) -> &settings_secrets::State {
        &app.settings_dialog.as_ref().unwrap().secrets
    }

    /// A vault through the dialog "Create vault" (its steps run in place, with a key in memory).
    fn create(app: &mut App, password: &str) {
        use crate::modules::secrets::vaultui::dialogs::{Field as DField, Msg as DMsg, Open, Tick};
        app.secrets_ui.inline = Some(std::sync::Arc::new(
            crate::modules::secrets::session::testing::fake_key::FakeKey::new(7),
        ));
        let mut dialog = |msg: DMsg| page_msg(app, PageMsg::Dialog(msg));
        dialog(DMsg::Open(Open::Create));
        dialog(DMsg::Input(DField::Password, typed(password)));
        dialog(DMsg::Input(DField::Repeat, typed(password)));
        dialog(DMsg::Tick(Tick::Recovery, false));
        dialog(DMsg::Tick(Tick::Understood, true));
        dialog(DMsg::Submit);
        dialog(DMsg::Submit);
        assert!(app.secrets.is_unlocked());
        assert!(!page(app).dialogs.is_open());
    }

    fn unlock(app: &mut App, password: &str) {
        page_msg(app, PageMsg::Input(Field::Password, typed(password)));
        page_msg(app, PageMsg::Unlock);
        assert!(page(app).password.is_empty(), "the field is wiped at once");
        let path = app.secrets.path().unwrap().to_path_buf();
        let result = unlock_job(&path, &Password::new(password.as_bytes()), None);
        let _ = app.update(Message::Secrets(Msg::Opened(
            How::Unlocked,
            Handoff::new(result),
        )));
    }

    fn save(app: &mut App, name: &str, value: &str, user: &str, used: &str) {
        page_msg(app, PageMsg::New);
        page_msg(app, PageMsg::Input(Field::Name, typed(name)));
        page_msg(app, PageMsg::Input(Field::Value, typed(value)));
        page_msg(app, PageMsg::Input(Field::User, typed(user)));
        page_msg(app, PageMsg::Input(Field::UsedIn, typed(used)));
        page_msg(app, PageMsg::Save);
    }

    #[test]
    fn create_lock_wrong_password_unlock_edit_delete_through_the_page() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        assert_eq!(page(&app).shown.phase, Phase::NoVault);
        create(&mut app, "correct horse battery");
        assert!(app.secrets.is_unlocked());
        assert_eq!(page(&app).shown.phase, Phase::Unlocked);
        save(
            &mut app,
            "db",
            "Lychee-Tea-5",
            "admin",
            "admin@db.example.com",
        );
        assert!(page(&app).editor.is_none(), "{:?}", page(&app).editor);
        assert_eq!(page(&app).shown.rows.len(), 1);
        assert_eq!(page(&app).shown.rows[0].used_in, ["admin@db.example.com"]);
        // The value is masked by presentation mode, the user and host are names it knows.
        assert_eq!(secrets::mask::finds("x Lychee-Tea-5"), vec![2..14]);
        let (hosts, users) = app.secrets_names();
        assert_eq!(
            (hosts, users),
            (
                vec!["db.example.com".to_owned()],
                vec!["admin".to_owned(), "admin".to_owned()]
            )
        );
        // A second secret with the same name is refused, the editor stays.
        save(&mut app, "db", "other", "", "");
        assert!(page(&app).editor.as_ref().unwrap().error.is_some());
        page_msg(&mut app, PageMsg::CancelEdit);
        // Edit: the entry comes into the editor; rename it.
        page_msg(&mut app, PageMsg::Edit("db".into()));
        let editor = page(&app).editor.as_ref().unwrap();
        assert_eq!(editor.value.as_str(), "Lychee-Tea-5");
        assert_eq!(editor.user.as_str(), "admin");
        page_msg(&mut app, PageMsg::Input(Field::Name, typed("DB-main")));
        page_msg(&mut app, PageMsg::Save);
        assert_eq!(page(&app).shown.rows[0].name, "DB-main");
        // Lock: the page forgets, the masking too.
        page_msg(&mut app, PageMsg::Lock);
        assert!(!app.secrets.is_unlocked());
        assert_eq!(page(&app).shown.phase, Phase::Locked);
        assert!(page(&app).shown.rows.is_empty());
        assert!(secrets::mask::finds("Lychee-Tea-5").is_empty());
        // A wrong password: an error, the field empty, still locked.
        unlock(&mut app, "wrong horse battery");
        assert!(!app.secrets.is_unlocked());
        assert!(page(&app).result.as_ref().is_some_and(|(_, error)| *error));
        assert_eq!(page(&app).busy, None);
        unlock(&mut app, "correct horse battery");
        assert!(app.secrets.is_unlocked());
        // Delete asks first.
        page_msg(&mut app, PageMsg::AskDelete("DB-main".into()));
        page_msg(&mut app, PageMsg::Delete);
        assert!(page(&app).shown.rows.is_empty());
        // Closing the dialog drops the page and all its buffers.
        let _ = app.close_settings();
        assert!(app.settings_dialog.is_none());
    }

    #[test]
    fn show_reveals_for_a_moment_and_copy_skips_the_clipboard_history() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        app.settings.terminal.clipboard_history_minutes = 30;
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        page_msg(&mut app, PageMsg::Reveal("api".into()));
        let shown = page(&app).revealed.as_ref().unwrap();
        assert_eq!(shown.value.as_str(), "Tamarind-99");
        assert!(app.secrets_revealing());
        // Time is up: gone.
        app.settings_dialog
            .as_mut()
            .unwrap()
            .secrets
            .revealed
            .as_mut()
            .unwrap()
            .until = Instant::now();
        let _ = app.update(Message::Secrets(Msg::RevealTick));
        assert!(page(&app).revealed.is_none());
        // Copy: on the clipboard as it is, not in the history.
        page_msg(&mut app, PageMsg::Copy("api".into()));
        assert_eq!(
            app.present.copies.borrow().last().map(String::as_str),
            Some("Tamarind-99")
        );
        assert!(app.clips.borrow().is_empty());
        // A copy of terminal text that holds the value is not kept either; other text is.
        app.clip_keep("echo Tamarind-99");
        assert!(app.clips.borrow().is_empty());
        app.clip_keep("echo hello");
        assert!(!app.clips.borrow().is_empty());
        // Presentation mode: no reveal.
        let _ = app.present_toggle();
        page_msg(&mut app, PageMsg::Reveal("api".into()));
        assert!(page(&app).revealed.is_none());
    }

    #[test]
    fn a_copied_secret_is_cleared_after_the_time_only_if_it_is_still_on_the_clipboard() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        // Default rule: 30 seconds. Nothing is due at once, and the tick for it runs.
        page_msg(&mut app, PageMsg::Copy("api".into()));
        assert!(app.secrets_ui.clip_pending());
        let now = Instant::now();
        let _ = app.secret_clip_due(now);
        assert!(app.secrets_ui.clip_pending(), "not due yet");
        assert!(app.secrets_ui.clip_reading.is_none());
        // Due: the clipboard is being read, the copy is no longer waiting.
        let _ = app.secret_clip_due(now + std::time::Duration::from_secs(31));
        assert!(!app.secrets_ui.clip_pending());
        let token = app.secrets_ui.clip_reading.as_ref().unwrap().token;
        // The user copied something else meanwhile: left alone (nothing to write).
        let toasts = app.w.toast.is_some();
        let _ = app.secret_clip_read(token, Some("something else".into()));
        assert!(app.secrets_ui.clip_reading.is_none());
        assert_eq!(app.w.toast.is_some(), toasts);
        // A newer copy makes an older answer void.
        page_msg(&mut app, PageMsg::Copy("api".into()));
        let _ = app.secret_clip_due(now + std::time::Duration::from_secs(120));
        let current = app.secrets_ui.clip_reading.as_ref().unwrap().token;
        assert_ne!(current, token);
        let _ = app.secret_clip_read(token, Some("Tamarind-99".into()));
        assert!(
            app.secrets_ui.clip_reading.is_none(),
            "an old answer takes it"
        );
        // Still ours: cleared (the toast says so).
        page_msg(&mut app, PageMsg::Copy("api".into()));
        let _ = app.secret_clip_due(now + std::time::Duration::from_secs(240));
        let token = app.secrets_ui.clip_reading.as_ref().unwrap().token;
        let _ = app.secret_clip_read(token, Some("Tamarind-99".into()));
        assert_eq!(
            app.w.toast.as_ref().map(|t| t.text.as_str()),
            Some("The copied secret was removed from the clipboard.")
        );
    }

    #[test]
    fn quitting_with_a_copy_waiting_has_the_clipboard_read_to_clear_it() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        assert_eq!(app.secrets_quit_clip().units(), 0, "nothing copied");
        page_msg(&mut app, PageMsg::Copy("api".into()));
        assert!(app.secrets_ui.clip_pending());
        assert!(app.secrets_quit_clip().units() > 0);
        assert!(!app.secrets_ui.clip_pending());
        // The copy was already being read when Patina ends: the same.
        page_msg(&mut app, PageMsg::Copy("api".into()));
        let _ = app.secret_clip_due(Instant::now() + std::time::Duration::from_secs(31));
        assert!(app.secrets_ui.clip_reading.is_some());
        assert!(app.secrets_quit_clip().units() > 0);
        assert!(app.secrets_ui.clip_reading.is_none());
    }

    #[test]
    fn the_rule_off_means_a_copy_is_not_tracked() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        app.settings.secrets.clipboard_clear_seconds = 0;
        page_msg(&mut app, PageMsg::Copy("api".into()));
        assert!(!app.secrets_ui.clip_pending());
    }

    #[test]
    fn a_copy_in_presentation_mode_is_neither_kept_in_the_history_nor_in_the_log() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        app.settings.terminal.clipboard_history_minutes = 30;
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        let _ = app.present_toggle();
        assert!(app.present.on);
        // The explicit copy of a value stays: it goes to the clipboard as it is, and only there.
        page_msg(&mut app, PageMsg::Copy("api".into()));
        assert_eq!(
            app.present.copies.borrow().last().map(String::as_str),
            Some("Tamarind-99")
        );
        assert!(app.clips.borrow().is_empty());
        // Whatever is copied from a pane afterwards, with the value in it, is not kept either,
        // with presentation mode on or off.
        app.clip_keep("echo Tamarind-99");
        let _ = app.present_toggle();
        app.clip_keep("echo Tamarind-99");
        app.clip_keep("echo Tamarind-");
        assert!(app
            .clips
            .borrow()
            .entries()
            .all(|entry| !entry.text.contains("Tamarind-99")),);
        // The evidence log writes the value as a placeholder (see the recorder's tests).
        let mut line = "pasted: tamarind-99".to_owned();
        assert_eq!(secrets::mask::redact_in_place(&mut line), 1);
        assert_eq!(line, "pasted: [SECRET]");
    }

    #[test]
    fn copies_kept_before_the_vault_knew_a_value_are_forgotten() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        app.settings.terminal.clipboard_history_minutes = 30;
        app.clip_keep("mysql -pGuava-Juice-3");
        app.clip_keep("ls");
        create(&mut app, "correct horse battery");
        save(&mut app, "mysql", "Guava-Juice-3", "", "");
        let kept: Vec<String> = app
            .clips
            .borrow()
            .entries()
            .map(|e| e.text.to_string())
            .collect();
        assert_eq!(kept, ["ls"]);
    }

    /// The recovery code of a vault that was just made or rekeyed is shown once; a lock that
    /// comes while the work runs must not eat it (the file has the new code by then, and a
    /// rekey has voided the old one).
    #[test]
    fn a_lock_while_a_job_runs_still_shows_the_new_recovery_code() {
        use crate::modules::secrets::vault2::{test_env, Credential, OpenOptions};
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        let vault = app.secrets.start_job().expect("the vault");
        let progress = app.secrets_ui.progress.clone();
        let op = Op::NewRecoveryCode {
            current: Some(Password::new(b"correct horse battery")),
        };
        let done = run_job(vault, vec![op], None, &progress, app.secrets_fido());
        app.secrets.lock();
        app.secrets_job_done(done);
        assert!(!app.secrets.is_unlocked());
        let code = app
            .secrets_ui
            .recovery_code
            .clone()
            .expect("the code is kept");
        let (text, error) = app.secrets_ui.result.clone().expect("a result");
        assert!(!error, "{text}");
        let code = RecoveryCode::parse(&code).expect("a code");
        let path = dir.path().join("vault");
        Vault::open(
            test_env(),
            &path,
            Credential::Recovery(&code),
            OpenOptions::default(),
        )
        .expect("the code on the screen is the code in the file");
        // A job that made no code says only that the lock came.
        let other = crate::test_dir::TempDir::new();
        let mut app = app_in(&other);
        create(&mut app, "correct horse battery");
        let vault = app.secrets.start_job().expect("the vault");
        let op = Op::AddKeyFile {
            current: Some(Password::new(b"correct horse battery")),
            path: dir.path().join("no-such-file"),
            label: String::new(),
        };
        let done = run_job(vault, vec![op], None, &progress, app.secrets_fido());
        app.secrets.lock();
        app.secrets_job_done(done);
        assert!(app.secrets_ui.recovery_code.is_none());
        assert!(app
            .secrets_ui
            .result
            .clone()
            .is_some_and(|(_, error)| error));
    }

    #[test]
    fn a_screen_lock_while_a_vault_is_made_still_shows_its_recovery_code() {
        use crate::modules::secrets::session::signals::fake::FakeSignals;
        use crate::modules::secrets::session::Secrets;
        use crate::modules::secrets::vault2::{test_env, Cipher};
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        let signals = FakeSignals::default();
        let path = dir.path().join("vault");
        app.secrets = Secrets::new(Some(path.clone())).with_signals(Box::new(signals.clone()));
        app.secrets.begin_unlock();
        let (vault, code) = Vault::create(
            test_env(),
            &path,
            &Password::new(b"correct horse battery"),
            Cipher::XChaCha20Poly1305,
            crate::modules::secrets::session::testing::SMALL,
            None,
            "",
        )
        .expect("a vault");
        let shown = code.to_text().to_string();
        signals.screen_lock();
        app.secrets_opened(
            How::Created,
            Ok(Opened {
                vault,
                recovery: Some(code),
                full_unlock: None,
                backup: None,
            }),
        );
        assert!(!app.secrets.is_unlocked(), "the lock won");
        assert_eq!(app.secrets_ui.recovery_code.as_deref(), Some(&shown));
        assert!(app
            .secrets_ui
            .result
            .clone()
            .is_some_and(|(_, error)| !error));
    }

    #[test]
    fn a_lock_by_the_idle_time_clears_the_page() {
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        save(&mut app, "api", "Tamarind-99", "", "");
        page_msg(&mut app, PageMsg::Reveal("api".into()));
        // As the timer finds it after the idle time.
        app.secrets.lock();
        app.secrets_page_refresh();
        assert!(page(&app).revealed.is_none());
        assert_eq!(page(&app).shown.phase, Phase::Locked);
    }

    #[test]
    fn show_secret_lists_the_names_and_the_card_reveals_copies_and_closes() {
        use crate::modal::Modal;
        use crate::palette_entries::Command;
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        app.settings.terminal.clipboard_history_minutes = 30;
        let _ = app.close_settings();
        // No vault yet: the page opens instead.
        let _ = app.run_palette_command(Command::Secrets(Cmd::List));
        assert!(app.settings_dialog.is_some());
        assert_eq!(page(&app).shown.phase, Phase::NoVault);
        create(&mut app, "correct horse battery");
        save(&mut app, "db", "Sapote-31", "admin", "admin@db.example.com");
        let _ = app.close_settings();
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(entries.iter().any(|e| e.id == "cmd:secrets.details"));
        assert!(
            !entries.iter().any(|e| e.id.starts_with("secret:")),
            "names only in the list"
        );
        let _ = app.run_palette_command(Command::Secrets(Cmd::List));
        let palette = app.w.palette.as_ref().expect("the list");
        assert_eq!(palette.rows().len(), 1);
        assert_eq!(palette.entry_at(0).unwrap().title, "db");
        assert_eq!(palette.entry_at(0).unwrap().hint.as_deref(), Some("admin"));
        let _ = app.palette_run(0);
        assert!(app.is_open(Modal::SecretCard));
        let card = app.w.secret_card.as_ref().unwrap();
        assert_eq!(card.user.as_deref(), Some("admin"));
        assert!(card.revealed.is_none(), "hidden at first");
        let card_msg = |app: &mut App, msg| {
            let _ = app.update(Message::Secrets(Msg::Card(msg)));
        };
        card_msg(&mut app, crate::modules::secrets::card::Msg::Reveal);
        let shown = app
            .w
            .secret_card
            .as_ref()
            .unwrap()
            .revealed
            .as_ref()
            .unwrap();
        assert_eq!(shown.0.as_str(), "Sapote-31");
        assert!(app.secrets_revealing());
        card_msg(&mut app, crate::modules::secrets::card::Msg::Copy);
        assert_eq!(
            app.present.copies.borrow().last().map(String::as_str),
            Some("Sapote-31")
        );
        assert!(app.clips.borrow().is_empty());
        // Escape closes.
        let _ = app.update(crate::test_env::key_press(
            iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            iced::keyboard::Modifiers::empty(),
            None,
        ));
        assert!(!app.is_open(Modal::SecretCard));
        // A lock closes an open card.
        let _ = app.run_palette_command(Command::Secrets(Cmd::Show("db".into())));
        card_msg(&mut app, crate::modules::secrets::card::Msg::Reveal);
        app.secrets.lock();
        let _ = app.update(Message::Secrets(Msg::RevealTick));
        assert!(app.w.secret_card.is_none());
    }

    #[test]
    fn the_module_is_translated() {
        crate::i18n::tests::assert_translated(include_str!("app.rs"));
    }
    fn palette_has_secret_details(app: &App) -> bool {
        palette_entries::build(&app.palette_snapshot())
            .iter()
            .any(|e| e.id == "cmd:secrets.details")
    }

    #[test]
    fn switching_the_module_off_locks_the_vault_and_nothing_brings_it_back() {
        use crate::modules::secrets::access::proto::{Answer, Denied};
        use crate::modules::secrets::access::tests::{incoming, show_card};
        use crate::palette_entries::Command;
        let dir = crate::test_dir::TempDir::new();
        let mut app = app_in(&dir);
        create(&mut app, "correct horse battery");
        save(&mut app, "db", "Sapote-31", "admin", "admin@db.example.com");
        let _ = app.run_palette_command(Command::Secrets(Cmd::Show("db".to_owned())));
        assert!(app.w.secret_card.is_some());
        show_card(&mut app, "deploy.sh", false);
        assert!(app.secret_access.is_open());
        assert!(!secrets::mask::finds("x Sapote-31").is_empty());
        let _ = app.close_settings();
        assert!(palette_has_secret_details(&app));
        let path = app.secrets.path().unwrap().to_path_buf();

        let _ = app.switch_module("secrets", false);
        // The key and the values are gone from memory, the masking and the cards with them.
        assert!(!app.secrets.is_unlocked() && app.secrets.vault().is_none());
        assert!(secrets::mask::finds("Sapote-31").is_empty());
        assert!(app.w.secret_card.is_none());
        assert!(
            !app.secret_access.is_open(),
            "the waiting request was answered"
        );
        // The filler needs the vault's module and went with it; the command is gone.
        assert!(!app.modules.is_enabled("filler"));
        assert!(!palette_has_secret_details(&app));
        let _ = app.run_user_command("secrets.details");
        assert!(app.w.secret_card.is_none() && app.w.palette.is_none());
        // The file stays where it was.
        assert!(path.exists());
        // An unlock that was on its way finishes into nothing.
        let opened = unlock_job(&path, &Password::new(b"correct horse battery"), None);
        let _ = app.update(Message::Secrets(Msg::Opened(
            How::Unlocked,
            Handoff::new(opened),
        )));
        assert!(!app.secrets.is_unlocked());
        // The page asks for nothing: no unlock, no card.
        let _ = app.secrets_request(Request::Unlock);
        let _ = app.secrets_command(Cmd::Show("db".to_owned()));
        assert!(!app.secrets.is_unlocked() && app.w.secret_card.is_none());
        // A script that asks is refused at once.
        let (request, answer) = incoming(&["db"]);
        let _ = app.update(Message::SecretAccess(
            crate::modules::secrets::access::app::Msg::Incoming(request),
        ));
        let reply = answer.try_recv().expect("answered at once");
        assert!(
            matches!(reply.answer, Answer::Denied(Denied::Blocked)),
            "{:?}",
            reply.answer
        );
        assert!(!app.secret_access.is_open());
        // The page and its settings: the page is gone, the values stay.
        app.open_settings();
        assert!(!app
            .settings_dialog
            .as_ref()
            .unwrap()
            .schema
            .sections
            .iter()
            .any(|section| section.id == "secrets"));
        assert!(app.settings.secrets.lock_after_minutes > 0);
        let _ = app.close_settings();

        // On again: the vault is still locked; the password opens it as before.
        let _ = app.switch_module("secrets", true);
        assert!(!app.secrets.is_unlocked(), "switching on never unlocks");
        assert!(palette_has_secret_details(&app));
        app.open_settings();
        let _ = app.update(Message::Settings(SettingsMessage::Select(
            Category::Secrets,
        )));
        unlock(&mut app, "correct horse battery");
        assert!(app.secrets.is_unlocked());
        assert_eq!(page(&app).shown.rows.len(), 1);
    }

    #[test]
    fn the_texts_of_the_module_come_in_german() {
        let modules = crate::modules::ModulesApp::open(None);
        let id = patina_ids::ModuleId("secrets".to_owned());
        let text = |lang, msg: &str| modules.text(lang, &id, &patina_ids::MsgRef::new(msg));
        assert_eq!(
            text(crate::i18n::Lang::En, "cmd-secrets-details"),
            "Secret details…"
        );
        assert_eq!(
            text(crate::i18n::Lang::De, "cmd-secrets-details"),
            "Secret-Details …"
        );
        assert_eq!(text(crate::i18n::Lang::De, "module-title"), "Geheimnisse");
    }
}
