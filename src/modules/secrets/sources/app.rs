// SPDX-License-Identifier: GPL-3.0-or-later
//! The password managers in the application: the page's work on background threads, the lock
//! together with the vault (and the unlock with it, for a KeePass file whose key the vault
//! keeps), copying and showing a value of the entries table, the access log for the page, and
//! the entries for the password filler.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use iced::Task;
use zeroize::Zeroizing;

use super::page::{EntryRow, LogRow, Request, Shown, SourceRow, Status, Want};
use super::{
    lock_providers, KdbxFile, Provider, Read, Resolved, SecretRef, Source, SourceKind, Unlock,
    MAX_FILES,
};
use crate::i18n::{fill, tr};
use crate::modules::filler::password::{self as password, Choice, Target};
use crate::modules::secrets::access::log::{Decision, Record};
use crate::modules::secrets::providers::{Listing, ProviderError, ProviderState};
use crate::{updater, App, Message};

/// The ids of the filler's choices from a password manager start so (then the script name).
pub const FILLER_ID: &str = "source:";

/// How often the page reads the access log again while it is shown.
const LOG_EVERY: Duration = Duration::from_secs(5);

/// What a background step found out about a source.
#[derive(Clone, Debug)]
pub struct Looked {
    pub epoch: u64,
    pub id: String,
    pub state: ProviderState,
    /// The listing (only while unlocked).
    pub listing: Option<Result<Listing, ProviderError>>,
    pub logged_out: bool,
    /// Why the step asked for (an unlock) failed.
    pub error: Option<ProviderError>,
    /// An unlock was asked for and succeeded (the provider holds a key or session now).
    pub opened: bool,
}

/// Background results for the app (inside `secrets_app::Msg::Sources`).
#[derive(Clone, Debug)]
pub enum Done {
    Looked(Looked),
    /// `bw` was looked for in `$PATH`.
    Bitwarden(Option<PathBuf>),
    /// The value of a filler choice was read (blocks): handed to the filler only if the vault
    /// has not locked since (`epoch` is the one it was asked in).
    Filled {
        epoch: u64,
        serial: u64,
        send: bool,
        result: Result<crate::modules::filler::app::SecretBox, String>,
    },
    /// The newest lines of the access log.
    Log(Vec<Record>),
    /// A value for the entries table was read (blocks): copied or shown only if the vault has
    /// not locked since (`epoch`). `reveal`: shown on the page, else copied.
    Read {
        epoch: u64,
        key: (String, String),
        want: Want,
        reveal: bool,
        result: Result<Read, String>,
    },
}

fn done(done: Done) -> Message {
    Message::Secrets(crate::modules::secrets::app::Msg::Sources(done))
}

/// Unlocks the provider if asked, then looks at it (blocks: on a background thread).
pub(super) fn look(provider: &dyn Provider, epoch: u64, unlock: Option<Unlock>) -> Looked {
    let asked = unlock.is_some();
    let error = unlock.and_then(|how| provider.open(how).err());
    let opened = asked && error.is_none();
    let state = provider.state();
    let listing = (state == ProviderState::Unlocked).then(|| provider.list());
    let logged_out = state == ProviderState::Locked && provider.logged_in() == Some(false);
    Looked {
        epoch,
        id: provider.id(),
        state,
        listing,
        logged_out,
        error,
        opened,
    }
}

/// Runs [`look`] on a background thread.
fn look_task(provider: Arc<dyn Provider>, epoch: u64, unlock: Option<Unlock>) -> Task<Message> {
    let id = provider.id();
    Task::perform(
        updater::blocking(move || look(provider.as_ref(), epoch, unlock)),
        move |result| {
            done(Done::Looked(result.unwrap_or_else(|error| Looked {
                epoch,
                id: id.clone(),
                state: ProviderState::Locked,
                listing: None,
                logged_out: false,
                error: Some(ProviderError::Failed(error)),
                opened: false,
            })))
        },
    )
}

/// The filler's value of `entry` (blocks: on a background thread), checked like a keyring's.
pub(super) fn fill_job(
    provider: &dyn Provider,
    entry: &crate::modules::secrets::providers::EntryRef,
) -> Result<crate::modules::filler::app::SecretBox, String> {
    let secret = provider.value(entry).map_err(|error| error.message())?;
    crate::modules::filler::app::checked_secret(password::Secret::new(secret.expose().to_vec()))
}

/// [`fill_job`] for the entry the offer's `name` led to, once the source's fresh listing says
/// the name still leads to it (an entry renamed since the page listed it is not typed).
pub(super) fn fill_named(
    provider: &dyn Provider,
    place: (SourceKind, &str),
    name: &SecretRef,
    entry: &crate::modules::secrets::providers::EntryRef,
) -> Result<crate::modules::filler::app::SecretBox, String> {
    super::check_named(provider, place, name, entry).map_err(|error| error.message())?;
    fill_job(provider, entry)
}

/// Locks `providers` on a thread of its own (nothing waits for it; failures are logged).
fn lock_in_background(providers: Vec<Arc<dyn Provider>>) {
    let spawned = std::thread::Builder::new()
        .name("secrets-lock".to_owned())
        .spawn(move || lock_providers(&providers));
    if spawned.is_err() {
        log::warn!("secrets: the password managers could not be locked (no thread)");
    }
}

/// The decision of a log line for the page.
fn decision_text(decision: Decision) -> &'static str {
    match decision {
        Decision::Allowed => tr("Allowed"),
        Decision::NotDelivered => tr("Allowed, not delivered"),
        Decision::DeniedUser => tr("Denied"),
        Decision::DeniedBlocked => tr("Blocked"),
        Decision::DeniedNoKey => tr("Denied: no security key"),
        Decision::DeniedTouch => tr("Denied: no touch"),
        Decision::NotFound => tr("Not found"),
        Decision::Locked => tr("Locked"),
        Decision::Timeout => tr("No answer in time"),
        Decision::Busy => tr("Busy"),
        Decision::Bad => tr("Not understood"),
        Decision::Cancelled => tr("Cancelled"),
    }
}

/// Whether a URL of a password manager's entry may name an SSH login: `ssh://`/`sftp://`, and
/// for a KeePass file also a bare host or `user@host` (a web address is no reason to offer a
/// password at an SSH prompt). Bitwarden fills in a bare host as a web address, so there the
/// scheme has to say it.
pub(super) fn login_url(url: &str, bare: bool) -> bool {
    let rest = match url.split_once("://") {
        None if bare && !url.is_empty() => url,
        None => return false,
        Some((scheme, rest))
            if scheme.eq_ignore_ascii_case("ssh") || scheme.eq_ignore_ascii_case("sftp") =>
        {
            rest
        }
        Some(_) => return false,
    };
    // The part before the host must be a clean user name (`user@host`): a backslash, a second
    // `@`, a password (`user:secret@`) or a look-alike (`evil.example\@good.example`) makes the
    // address mean one host to one reader and another to the next, so it is not offered.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    match authority.split_once('@') {
        Some((user, host)) => crate::hosts::launch::validate_user(user) && !host.contains('@'),
        None => !authority.contains('\\'),
    }
}

/// The KeePass files of the settings: unusable items left out, and a file whose path or name
/// (the `<file>` of `kdbx:<file>/…`) an earlier one has (a hand-edited config), so that every
/// script name leads to one file.
fn configured(settings: &crate::config::Settings) -> Vec<KdbxFile> {
    let mut files: Vec<KdbxFile> = Vec::new();
    for file in settings
        .secrets
        .kdbx_files
        .iter()
        .filter_map(|item| KdbxFile::from_config(item))
    {
        let label = super::name::kdbx_label(&file.path);
        let twin = files
            .iter()
            .any(|known| known.path == file.path || super::name::kdbx_label(&known.path) == label);
        if twin {
            log::warn!("secrets: a second KeePass file named {label:?} is left out");
        } else {
            files.push(file);
        }
    }
    files
}

impl App {
    /// Whether the page with the sources is on screen.
    fn secrets_page_shown(&self) -> bool {
        self.settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.category == crate::settings_ui::Category::SecretsEntries)
    }

    fn sources_page(&mut self) -> Option<&mut super::page::State> {
        self.settings_dialog
            .as_mut()
            .map(|dialog| &mut dialog.secrets.sources)
    }

    /// The key file next to the vault, read: `linked` follows it. One that does not match is
    /// told once per unlock (when there are KeePass files), and nothing opens with it.
    fn secret_sources_keys(&mut self) -> crate::modules::secrets::vault2::Keys {
        let read = self.secrets.vault().map(|vault| vault.kdbx_keys());
        match read {
            Some(Ok(keys)) => {
                self.secret_sources.linked = keys.keys().cloned().collect();
                keys
            }
            Some(Err(error)) => {
                self.secret_sources.linked.clear();
                if !std::mem::replace(&mut self.secret_sources.keys_told, true) {
                    self.show_toast(error.to_string());
                }
                Default::default()
            }
            None => Default::default(),
        }
    }

    fn sources_finished(&mut self, text: String, error: bool) {
        if let Some(page) = self.sources_page() {
            page.finished(text, error);
        }
    }

    /// After every message: a locked vault locks the sources; an unlocked one has its sources
    /// (as the settings name them) looked at once, and the page its access log.
    pub(crate) fn secret_sources_sync(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        if !self.secrets.is_unlocked() {
            if self.secret_sources.vault_open || self.secret_sources.any_open() {
                let providers = self.secret_sources.lock_all();
                if let Some(dialog) = self.settings_dialog.as_mut() {
                    dialog.secrets.sources.locked();
                    // No name of a source stays in the table either.
                    dialog.secrets.table.locked();
                }
                lock_in_background(providers);
            }
        } else {
            self.secret_sources.vault_open = true;
            tasks = self.secret_sources_follow_settings();
            let epoch = self.secret_sources.epoch;
            // KeePass files whose key the vault keeps open with it (looked at once per unlock).
            let due: Vec<(usize, String)> = self
                .secret_sources
                .list
                .iter()
                .enumerate()
                .filter(|(_, source)| {
                    source.kind == SourceKind::Kdbx && !source.auto_done && !source.view.busy
                })
                .map(|(at, source)| (at, source.id()))
                .collect();
            // The key file is read when the vault opened (which files are linked) and again
            // when a linked file is due; what it holds stays in memory only for this step.
            let mut stored = crate::modules::secrets::vault2::Keys::new();
            let linked_due = due
                .iter()
                .any(|(_, id)| self.secret_sources.linked.contains(id));
            let any_file = self
                .secret_sources
                .list
                .iter()
                .any(|source| source.kind == SourceKind::Kdbx);
            if linked_due || (any_file && !self.secret_sources.keys_loaded) {
                self.secret_sources.keys_loaded = true;
                stored = self.secret_sources_keys();
            }
            let mut keys = Vec::new();
            for (at, id) in due {
                self.secret_sources.list[at].auto_done = true;
                if self.secret_sources.list[at].view.state == Some(ProviderState::Unlocked) {
                    continue;
                }
                if let Some(key) = stored.remove(&id) {
                    keys.push((at, key));
                }
            }
            for (at, key) in keys {
                #[cfg(test)]
                {
                    let id = self.secret_sources.list[at].id();
                    self.secret_sources.auto_unlocks.push(id);
                }
                let source = &mut self.secret_sources.list[at];
                source.view.busy = true;
                tasks.push(look_task(
                    source.provider(),
                    epoch,
                    Some(Unlock::Composite(key)),
                ));
            }
            for source in &mut self.secret_sources.list {
                if source.view.state.is_none() && !source.view.busy {
                    source.view.busy = true;
                    tasks.push(look_task(source.provider(), epoch, None));
                }
            }
        }
        // The log of the "Scripts" section (shown locked and unlocked).
        if self.secrets_page_shown()
            && self
                .secret_sources
                .log_read
                .is_none_or(|at| at.elapsed() >= LOG_EVERY)
        {
            self.secret_sources.log_read = Some(Instant::now());
            tasks.push(Task::perform(
                updater::blocking(|| {
                    crate::modules::secrets::access::log::recent(super::page::LOG_ROWS)
                }),
                |result| done(Done::Log(result.unwrap_or_default())),
            ));
        }
        if tasks.is_empty() {
            Task::none()
        } else {
            self.secret_sources_page_refresh();
            Task::batch(tasks)
        }
    }

    /// The sources follow the settings: the keyring, the KeePass files named there, Bitwarden
    /// once `bw` was found (looked for once, on a thread). Never in tests (they add their own).
    fn secret_sources_follow_settings(&mut self) -> Vec<Task<Message>> {
        let mut tasks = Vec::new();
        let sources = &mut self.secret_sources;
        #[cfg(not(test))]
        if !sources.list.iter().any(|s| s.kind == SourceKind::Keyring) {
            sources.list.insert(
                0,
                Source::new(
                    SourceKind::Keyring,
                    None,
                    Arc::new(
                        crate::modules::secrets::providers::secret_service::SecretServiceProvider::new(
                            crate::keyring::Keyring::session(),
                        ),
                    ),
                ),
            );
        }
        if !cfg!(test) && !sources.bw_looked {
            sources.bw_looked = true;
            tasks.push(Task::perform(
                updater::blocking(|| {
                    crate::modules::secrets::providers::bitwarden::BitwardenProvider::find()
                        .program()
                        .map(PathBuf::from)
                }),
                |result| done(Done::Bitwarden(result.ok().flatten())),
            ));
        }
        let files = configured(&self.settings);
        // Gone from the settings: locked (on a thread) and dropped.
        let mut gone = Vec::new();
        sources.list.retain(|source| {
            let keep = source.kind != SourceKind::Kdbx
                || source
                    .file
                    .as_ref()
                    .is_some_and(|file| files.contains(file));
            if !keep {
                gone.push(source.provider());
            }
            keep
        });
        if !gone.is_empty() {
            lock_in_background(gone);
        }
        // The key file forgets the keys of KeePass files that are no longer in the list.
        let known: Vec<String> = files
            .iter()
            .map(|file| {
                crate::modules::secrets::providers::SecretProvider::id(
                    &crate::modules::secrets::providers::kdbx::KdbxProvider::new(file.path.clone()),
                )
            })
            .collect();
        if self
            .secret_sources
            .linked
            .iter()
            .any(|id| !known.contains(id))
        {
            let forgot = self.secrets.vault().map(|vault| {
                vault.update_kdbx_keys(|keys| keys.retain(|id, _| known.contains(id)))
            });
            match forgot {
                Some(Ok(())) => self.secret_sources.linked.retain(|id| known.contains(id)),
                Some(Err(error)) => log::warn!(
                    "secrets: the key of a removed KeePass file stays in its file ({error:?})"
                ),
                None => {}
            }
        }
        let sources = &mut self.secret_sources;
        for file in files {
            let known = sources
                .list
                .iter()
                .any(|source| source.file.as_ref() == Some(&file));
            if !known {
                let provider = Arc::new(
                    crate::modules::secrets::providers::kdbx::KdbxProvider::new(file.path.clone()),
                );
                let at = sources
                    .list
                    .iter()
                    .position(|source| source.kind == SourceKind::Bitwarden)
                    .unwrap_or(sources.list.len());
                sources
                    .list
                    .insert(at, Source::new(SourceKind::Kdbx, Some(file), provider));
            }
        }
        tasks
    }

    /// A background result.
    pub(crate) fn secret_sources_done(&mut self, result: Done) -> Task<Message> {
        match result {
            Done::Looked(looked) => self.secret_sources_looked(looked),
            Done::Bitwarden(Some(program)) => {
                let sources = &mut self.secret_sources;
                if !sources.list.iter().any(|s| s.kind == SourceKind::Bitwarden) {
                    sources.list.push(Source::new(
                        SourceKind::Bitwarden,
                        None,
                        Arc::new(
                            crate::modules::secrets::providers::bitwarden::BitwardenProvider::with_program(
                                Some(program),
                            ),
                        ),
                    ));
                }
            }
            Done::Bitwarden(None) => {}
            Done::Filled {
                epoch,
                serial,
                send,
                result,
            } => {
                let result = self.filled(epoch, result);
                self.password_fetched(serial, send, result);
            }
            Done::Log(records) => {
                self.secret_sources.log = records;
            }
            Done::Read {
                epoch,
                key,
                want,
                reveal,
                result,
            } => {
                let task = self.secret_sources_read(epoch, key, want, reveal, result);
                self.secret_sources_page_refresh();
                return task;
            }
        }
        self.secret_sources_page_refresh();
        Task::none()
    }

    /// A value of the entries table as it came from its thread: copied (cleared from the
    /// clipboard after the rule's time) or shown for a moment, only while the vault is still
    /// the one it was read under; else dropped (and wiped).
    fn secret_sources_read(
        &mut self,
        epoch: u64,
        key: (String, String),
        want: Want,
        reveal: bool,
        result: Result<Read, String>,
    ) -> Task<Message> {
        self.secrets_tick();
        if epoch != self.secret_sources.epoch || !self.secrets.is_unlocked() {
            drop(result);
            return Task::none();
        }
        match result {
            Err(text) => {
                self.sources_finished(text, true);
                Task::none()
            }
            Ok(read) if reveal => {
                if !self.present.on {
                    let value = read.value();
                    let valid_for = match &read {
                        Read::Otp(code) => Some(code.valid_for),
                        Read::Password(_) => None,
                    };
                    if let Some(page) = self.settings_dialog.as_mut() {
                        page.secrets.table.reveal(
                            crate::modules::secrets::vaultui::table::Key::Entry(key.0, key.1),
                            want,
                            &value,
                            valid_for,
                            Instant::now(),
                        );
                    }
                }
                Task::none()
            }
            Ok(read) => self.copy_secret(&read.value()),
        }
    }

    /// Starts reading `want` of entry `reference` of source `id` on a thread.
    fn secret_sources_read_start(
        &mut self,
        id: &str,
        reference: &str,
        want: Want,
        reveal: bool,
    ) -> Task<Message> {
        let epoch = self.secret_sources.epoch;
        let Some(source) = self.secret_sources.find(id) else {
            return Task::none();
        };
        // Only an entry the last listing showed, of a source that is open.
        let listed = source.unlocked()
            && source
                .view
                .entries
                .iter()
                .any(|listed| listed.entry.reference.as_str() == reference);
        if !listed {
            self.sources_finished(
                crate::modules::secrets::providers::ProviderError::Locked.message(),
                true,
            );
            return Task::none();
        }
        let entry = crate::modules::secrets::providers::EntryRef::new(reference);
        let job = super::read_job(source.provider(), entry, want, self.secrets.lock_count());
        let key = (id.to_owned(), reference.to_owned());
        #[cfg(test)]
        self.secret_sources
            .started
            .push((key.0.clone(), key.1.clone(), want, reveal));
        Task::perform(updater::blocking(job), move |result| {
            let result = result.and_then(|inner| {
                inner.map_err(|error| match (error, want) {
                    (ProviderError::NoValue, Want::Otp) => {
                        tr("The entry has no one-time code.").to_owned()
                    }
                    (error, _) => error.message(),
                })
            });
            done(Done::Read {
                epoch,
                key,
                want,
                reveal,
                result,
            })
        })
    }

    /// Copies the entry a script name leads to (`Request::Copy` of the page with a `kdbx:`,
    /// `bw:` or `keyring:` name).
    pub(crate) fn secret_sources_copy_named(&mut self, name: &SecretRef) -> Task<Message> {
        match self.secret_sources.resolve(name) {
            Resolved::Entry(index, entry) => {
                let id = self.secret_sources.list[index].id();
                self.secret_sources_read_start(&id, entry.as_str(), Want::Password, false)
            }
            Resolved::Locked => {
                self.show_toast(ProviderError::Locked.message());
                Task::none()
            }
            Resolved::Missing => {
                self.show_toast(ProviderError::NotFound.message());
                Task::none()
            }
        }
    }

    /// "Unlock with the vault" on: the key file next to the vault keeps the composite key of the
    /// open KeePass file (never its password); off: the key file forgets it.
    fn secret_sources_link(&mut self, id: &str, on: bool) {
        let key = self
            .secret_sources
            .find(id)
            .filter(|source| source.kind == SourceKind::Kdbx)
            .map(|source| source.provider().remembered_key());
        let Some(key) = key else {
            return;
        };
        let id = id.to_owned();
        let result = match (on, key) {
            (true, None) => {
                self.sources_finished(
                    tr("Unlock the file first; then it can unlock with the vault.").to_owned(),
                    true,
                );
                return;
            }
            (true, Some(key)) => self.secrets.vault().map(|vault| {
                vault.update_kdbx_keys(|keys| {
                    keys.insert(id.clone(), key);
                })
            }),
            (false, _) => self.secrets.vault().map(|vault| {
                vault.update_kdbx_keys(|keys| {
                    keys.remove(&id);
                })
            }),
        };
        match result {
            Some(Ok(())) if on => {
                self.secret_sources.linked.insert(id);
                self.secret_sources.keys_loaded = true;
                self.sources_finished(
                    tr("This file now opens and closes with the vault.").to_owned(),
                    false,
                );
            }
            Some(Ok(())) => {
                self.secret_sources.linked.remove(&id);
                self.sources_finished(
                    tr("The vault no longer keeps the key of this file.").to_owned(),
                    false,
                );
            }
            Some(Err(error)) => self.sources_finished(error.to_string(), true),
            None => self.sources_finished(tr("The vault is locked.").to_owned(), true),
        }
    }

    /// The filler's value as it came from its thread: kept only while the vault is still the
    /// one it was read under. A screen lock the regular check has not seen yet wins over it;
    /// a vault locked meanwhile types nothing (the value is dropped, and wiped with it).
    pub(super) fn filled(
        &mut self,
        epoch: u64,
        result: Result<crate::modules::filler::app::SecretBox, String>,
    ) -> Result<crate::modules::filler::app::SecretBox, String> {
        self.secrets_tick();
        if epoch == self.secret_sources.epoch && self.secrets.is_unlocked() {
            result
        } else {
            drop(result);
            Err(tr("The vault is locked.").to_owned())
        }
    }

    fn secret_sources_looked(&mut self, looked: Looked) {
        let Looked {
            epoch,
            id,
            state,
            listing,
            logged_out,
            error,
            opened,
        } = looked;
        // An unlock that ended: a screen lock the regular check has not seen yet wins over it.
        if opened {
            self.secrets_tick();
        }
        // A result from before the last lock, or the vault locked meanwhile: dropped. An unlock
        // that finished after the lock is undone (its key forgotten again), whatever the state
        // looked like.
        if epoch != self.secret_sources.epoch || !self.secrets.is_unlocked() {
            if opened || state == ProviderState::Unlocked {
                if let Some(source) = self.secret_sources.find(&id) {
                    lock_in_background(vec![source.provider()]);
                }
            }
            return;
        }
        let Some(source) = self.secret_sources.find_mut(&id) else {
            return;
        };
        source.opened |= opened;
        let (kind, label) = (source.kind, source.label.clone());
        let view = &mut source.view;
        view.busy = false;
        view.logged_out = logged_out;
        view.error = error.as_ref().map(ProviderError::message);
        match listing {
            Some(Ok(listing)) => {
                view.state = Some(ProviderState::Unlocked);
                view.listed(kind, &label, listing);
            }
            Some(Err(failure)) => {
                // A key that no longer opens the file was forgotten: locked again.
                let locked = matches!(failure, ProviderError::Locked | ProviderError::WrongKey);
                view.state = Some(if locked { ProviderState::Locked } else { state });
                view.listed(kind, &label, Listing::default());
                if !matches!(failure, ProviderError::Locked) && view.error.is_none() {
                    view.error = Some(failure.message());
                }
            }
            None => {
                view.state = Some(state);
                view.listed(kind, &label, Listing::default());
            }
        }
    }

    /// What the "Sources" and "Scripts" sections show now.
    pub(crate) fn secret_sources_page_refresh(&mut self) {
        let sources = self
            .secret_sources
            .list
            .iter()
            .map(|source| {
                let view = &source.view;
                let status = match view.state {
                    None => Status::Looking,
                    Some(ProviderState::Missing) => Status::Missing,
                    Some(ProviderState::Locked) if view.logged_out => Status::LoggedOut,
                    Some(ProviderState::Locked) => Status::Locked,
                    Some(ProviderState::Unlocked) => Status::Unlocked,
                };
                // The provider's name: translated, or the file name (no I/O).
                let title = source.provider.label();
                let detail = source.file.as_ref().map(|file| match &file.key_file {
                    Some(key) => fill(
                        tr("{path} · key file {key}"),
                        &[
                            ("path", &file.path.display().to_string()),
                            ("key", &key.display().to_string()),
                        ],
                    ),
                    None => file.path.display().to_string(),
                });
                SourceRow {
                    id: source.id(),
                    kind: source.kind,
                    title,
                    detail,
                    status,
                    busy: view.busy,
                    error: view.error.clone(),
                    entries: view
                        .entries
                        .iter()
                        .map(|listed| EntryRow {
                            name: listed.entry.name.clone(),
                            user: listed.entry.user.clone(),
                            url: listed.entry.url.clone(),
                            group: listed.entry.group.clone(),
                            script: listed.script.clone(),
                            reference: listed.entry.reference.as_str().to_owned(),
                            has_otp: listed.entry.has_otp,
                            modified: listed.entry.modified,
                        })
                        .collect(),
                    locked: view
                        .locked
                        .iter()
                        .map(|part| (part.reference.as_str().to_owned(), part.label.clone()))
                        .collect(),
                    key_file: source
                        .file
                        .as_ref()
                        .and_then(|file| file.key_file.as_ref())
                        .map(|key| key.display().to_string()),
                    linked: source.kind == SourceKind::Kdbx
                        && self.secret_sources.linked.contains(&source.id()),
                }
            })
            .collect();
        let log = self
            .secret_sources
            .log
            .iter()
            .map(|record| LogRow {
                time: crate::logging::iso_time(record.time),
                decision: decision_text(record.decision).to_owned(),
                // The file keeps every name of a request; a line of the page is cut (with '…').
                names: crate::cleantext::one_line_max(&record.names, 600),
                program: format!("{} ({})", record.exe, record.pid),
            })
            .collect();
        let shown = Shown {
            sources,
            level: self.settings.secrets.script_access,
            log,
        };
        if let Some(dialog) = self.settings_dialog.as_mut() {
            if dialog.secrets.sources.shown != shown {
                dialog.secrets.show_sources(shown);
            }
        }
    }

    /// Something the "Sources" or "Scripts" section asks for.
    pub(crate) fn secret_sources_request(&mut self, request: Request) -> Task<Message> {
        // A screen lock (or the idle time) the regular check has not seen yet locks the vault
        // first: then nothing is unlocked or read on its behalf.
        if matches!(
            request,
            Request::Unlock(_)
                | Request::UnlockPart(..)
                | Request::Add
                | Request::Copy(..)
                | Request::Reveal(..)
                | Request::Link(..)
        ) {
            self.secrets_tick();
        }
        self.secrets.touch();
        let epoch = self.secret_sources.epoch;
        let unlocked = self.secrets.is_unlocked();
        let task = match request {
            _ if !unlocked => Task::none(),
            Request::Refresh => {
                self.secret_sources.log_read = None;
                let mut tasks = Vec::new();
                for source in &mut self.secret_sources.list {
                    if !source.view.busy {
                        source.view.busy = true;
                        tasks.push(look_task(source.provider(), epoch, None));
                    }
                }
                Task::batch(tasks)
            }
            Request::Unlock(id) => {
                let Some((password, key_file)) = self.sources_page().map(|page| page.take_unlock())
                else {
                    return Task::none();
                };
                let Some(source) = self.secret_sources.find_mut(&id) else {
                    return Task::none();
                };
                if source.view.busy {
                    return Task::none();
                }
                let password = Zeroizing::new(password.as_str().as_bytes().to_vec());
                let how = match source.kind {
                    SourceKind::Kdbx => Unlock::Key {
                        password: (!password.is_empty()).then_some(password),
                        key_file: key_file.map(PathBuf::from),
                    },
                    SourceKind::Bitwarden => Unlock::Master(password),
                    SourceKind::Keyring => return Task::none(),
                };
                source.view.busy = true;
                look_task(source.provider(), epoch, Some(how))
            }
            Request::UnlockPart(id, part) => {
                let Some(source) = self.secret_sources.find_mut(&id) else {
                    return Task::none();
                };
                // Only a collection the listing named as locked.
                let Some(reference) = source
                    .view
                    .locked
                    .iter()
                    .find(|locked| locked.reference.as_str() == part)
                    .map(|locked| locked.reference.clone())
                else {
                    return Task::none();
                };
                if source.view.busy {
                    return Task::none();
                }
                source.view.busy = true;
                look_task(source.provider(), epoch, Some(Unlock::Part(reference)))
            }
            Request::Lock(id) => {
                let Some(source) = self.secret_sources.find_mut(&id) else {
                    return Task::none();
                };
                source.view.busy = true;
                source.opened = false;
                // Locked by hand: not opened again with the vault's key until its next unlock.
                source.auto_done = true;
                let provider = source.provider();
                Task::perform(
                    updater::blocking(move || {
                        lock_providers(std::slice::from_ref(&provider));
                        look(provider.as_ref(), epoch, None)
                    }),
                    move |result| {
                        done(Done::Looked(result.unwrap_or_else(|error| Looked {
                            epoch,
                            id: id.clone(),
                            state: ProviderState::Locked,
                            listing: None,
                            logged_out: false,
                            error: Some(ProviderError::Failed(error)),
                            opened: false,
                        })))
                    },
                )
            }
            Request::Add => self.secret_sources_add(epoch),
            Request::Copy(id, reference, want) => {
                self.secret_sources_read_start(&id, &reference, want, false)
            }
            Request::Reveal(id, reference, want) => {
                if self.present.on {
                    Task::none()
                } else {
                    self.secret_sources_read_start(&id, &reference, want, true)
                }
            }
            Request::Link(id, on) => {
                self.secret_sources_link(&id, on);
                Task::none()
            }
            // A user name or a URL: no secret, copied like any text (masked in presentation
            // mode).
            Request::CopyText(text) => {
                self.show_toast(tr("Copied.").to_owned());
                self.copy_to_clipboard(text)
            }
            Request::Remove(id) => {
                let file = self
                    .secret_sources
                    .find(&id)
                    .and_then(|source| source.file.clone());
                match file {
                    Some(file) => {
                        let mut settings = self.settings.clone();
                        // Every item for this path goes, also one with another key file: the
                        // list shows a path once (`configured`), so a twin left behind would
                        // take the place of the source that was just removed.
                        settings.secrets.kdbx_files.retain(|item| {
                            KdbxFile::from_config(item).is_none_or(|other| other.path != file.path)
                        });
                        // The source goes (and is locked) when the settings no longer name it.
                        let task = self.update_message(Message::settings_changed(settings));
                        let follow = self.secret_sources_follow_settings();
                        self.sources_finished(
                            tr("The file is removed from the list.").to_owned(),
                            false,
                        );
                        Task::batch(std::iter::once(task).chain(follow))
                    }
                    None => Task::none(),
                }
            }
        };
        self.secret_sources_page_refresh();
        task
    }

    /// "Add and unlock": the file goes into the settings (its paths, never the password), then
    /// it is unlocked on a thread.
    fn secret_sources_add(&mut self, epoch: u64) -> Task<Message> {
        let Some((path, key_file, password)) = self.sources_page().map(|page| page.take_add())
        else {
            return Task::none();
        };
        let candidate = match &key_file {
            Some(key) => format!("{path}\t{key}"),
            None => path.clone(),
        };
        let Some(file) = KdbxFile::from_config(&candidate) else {
            self.sources_finished(
                tr("These paths cannot be used (full paths without tabs or line breaks).")
                    .to_owned(),
                true,
            );
            return Task::none();
        };
        let files = configured(&self.settings);
        let label = super::name::kdbx_label(&file.path);
        let problem = if files.iter().any(|known| known.path == file.path) {
            Some(tr("This file is in the list already."))
        } else if files
            .iter()
            .any(|known| super::name::kdbx_label(&known.path) == label)
        {
            Some(tr("A file with the same name is in the list already; scripts could not tell them apart. Rename one of them."))
        } else if files.len() >= MAX_FILES {
            Some(tr("At most 16 KeePass files."))
        } else {
            None
        };
        if let Some(problem) = problem {
            self.sources_finished(problem.to_owned(), true);
            return Task::none();
        }
        let mut settings = self.settings.clone();
        settings.secrets.kdbx_files.push(file.to_config());
        let saved = self.update_message(Message::settings_changed(settings));
        let follow = self.secret_sources_follow_settings();
        let Some(source) = self
            .secret_sources
            .list
            .iter_mut()
            .find(|source| source.file.as_ref() == Some(&file))
        else {
            return Task::batch(std::iter::once(saved).chain(follow));
        };
        source.view.busy = true;
        let password = Zeroizing::new(password.as_str().as_bytes().to_vec());
        let how = Unlock::Key {
            password: (!password.is_empty()).then_some(password),
            key_file: file.key_file.clone(),
        };
        let unlock = look_task(source.provider(), epoch, Some(how));
        Task::batch(std::iter::once(saved).chain(follow).chain([unlock]))
    }

    /// Entries of unlocked KeePass files and Bitwarden for the filler's `target`: a host and
    /// user named by their URL (and user), under the same rules as the vault's entries. None
    /// while the vault is locked, none for SSH keys.
    pub(crate) fn secret_sources_filler_choices(&self, target: &Target) -> Vec<Choice> {
        if !self.secrets.is_unlocked() || matches!(target, Target::Key(_)) {
            return Vec::new();
        }
        let mut labels: HashMap<String, String> = HashMap::new();
        let mut entries: Vec<(String, Option<String>, Vec<String>)> = Vec::new();
        for source in &self.secret_sources.list {
            if source.kind == SourceKind::Keyring || !source.unlocked() {
                continue;
            }
            let title = match source.kind {
                SourceKind::Bitwarden => "Bitwarden".to_owned(),
                _ => source.label.clone(),
            };
            for listed in &source.view.entries {
                let bare = source.kind == SourceKind::Kdbx;
                let (Some(script), true) = (&listed.script, login_url(&listed.entry.url, bare))
                else {
                    continue;
                };
                labels.insert(script.clone(), format!("{title}: {}", listed.entry.name));
                let user = Some(listed.entry.user.clone()).filter(|user| !user.is_empty());
                entries.push((script.clone(), user, vec![listed.entry.url.clone()]));
            }
        }
        password::vault_choices(
            target,
            entries
                .iter()
                .map(|(name, user, used_in)| password::VaultEntry {
                    name,
                    user: user.as_deref(),
                    used_in,
                }),
        )
        .into_iter()
        .filter_map(|choice| {
            let script = choice.id.strip_prefix(password::VAULT_ID)?;
            Some(Choice {
                id: format!("{FILLER_ID}{script}"),
                label: labels.get(script)?.clone(),
            })
        })
        .collect()
    }

    /// Reads the filler's choice `id` (a [`FILLER_ID`] one) on a thread; the answer comes as
    /// the filler's own `Fetched`, checked like a keyring's secret.
    pub(crate) fn secret_sources_fill(
        &mut self,
        serial: u64,
        send: bool,
        id: &str,
    ) -> Task<Message> {
        use crate::modules::filler::app::Msg as FillMsg;
        let fail = |text: &str| {
            let text = text.to_owned();
            Task::done(Message::Password(FillMsg::Fetched(serial, send, Err(text))))
        };
        if !self.secrets.is_unlocked() {
            return fail(tr("The vault is locked."));
        }
        let name = id
            .strip_prefix(FILLER_ID)
            .and_then(|name| SecretRef::new(name).ok());
        let resolved = name.as_ref().map(|name| self.secret_sources.resolve(name));
        let (provider, entry, kind, label) = match resolved {
            Some(Resolved::Entry(index, entry)) => {
                let source = &self.secret_sources.list[index];
                (source.provider(), entry, source.kind, source.label.clone())
            }
            Some(Resolved::Locked) => return fail(&ProviderError::Locked.message()),
            _ => return fail(&ProviderError::NotFound.message()),
        };
        let Some(name) = name else {
            return fail(&ProviderError::NotFound.message());
        };
        self.secrets.touch();
        let epoch = self.secret_sources.epoch;
        Task::perform(
            updater::blocking(move || fill_named(provider.as_ref(), (kind, &label), &name, &entry)),
            move |result| {
                let result = result.and_then(|inner| inner);
                done(Done::Filled {
                    epoch,
                    serial,
                    send,
                    result,
                })
            },
        )
    }
}
