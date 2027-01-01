// SPDX-License-Identifier: GPL-3.0-or-later
//! The password managers of the Secrets page ("Sources"), wired into Patina: the system
//! keyring (Secret Service, KeePassXC too), added KeePass files and Bitwarden through `bw`
//! (the read-only providers are `secret_providers/`).
//!
//! * The page lists their entries (names, users, URLs; never values) and unlocks or locks
//!   them on the user's click. Every provider call blocks (a bus, a file and its key
//!   derivation, a program), so each runs on a background thread; the app keeps only what the
//!   last listing said ([`View`]).
//! * The sources are open only while the vault is: they are shown on the unlocked page, and
//!   when the vault locks (by hand, idle time, screen lock) every source is locked too
//!   ([`Sources::lock_all`]: KeePass keys forgotten, `bw lock`, the listings dropped).
//! * Scripts ask for entries by name (`name.rs`: `keyring:…`, `kdbx:…`, `bw:…`) through the
//!   same broker as for vault secrets ([`Lookup`]). An entry has no level of its own: the global
//!   `[secrets] script_access` applies, and never weaker than "confirm" (the card), because a
//!   password manager's whole content would otherwise be open to every program of the user. The
//!   value is read on a thread after the approval.
//! * The password filler offers entries of unlocked KeePass files and Bitwarden for the same
//!   target as the vault's (`app.rs`), read on a thread when chosen. The keyring is the filler's
//!   own lookup already.

pub mod app;
pub mod files;
pub mod name;
pub mod page;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use zeroize::Zeroizing;

pub use files::{KdbxFile, MAX_FILES};
pub use name::{SecretRef, SourceKind, MAX_REF};

use crate::modules::secrets::access::{Fetch, FetchError, Source as BrokerSource};
use crate::modules::secrets::providers::{
    bitwarden::BitwardenProvider, kdbx::KdbxProvider, EntryRef, Listing, LockedPart, ProviderEntry,
    ProviderError, ProviderState, SecretProvider,
};
use crate::modules::secrets::vault::{Approval, Credential, SecretValue, MAX_VALUE};
use crate::modules::secrets::vault2::Vault;

/// How a source is unlocked (what the user gave on the page).
pub enum Unlock {
    /// A locked collection of the keyring (from its listing); the keyring asks.
    Part(EntryRef),
    /// A KeePass file: a password and/or a key file.
    Key {
        password: Option<Zeroizing<Vec<u8>>>,
        key_file: Option<PathBuf>,
    },
    /// Bitwarden's master password.
    Master(Zeroizing<Vec<u8>>),
    /// A KeePass file's composite key, as Patina's vault keeps it ("Unlock with the vault").
    Composite(Zeroizing<[u8; 32]>),
}

/// A provider as the page uses it: read, and unlocked its own way.
pub trait Provider: SecretProvider {
    fn open(&self, how: Unlock) -> Result<(), ProviderError>;
    /// Bitwarden: whether `bw` is logged in at all (`None` for the others).
    fn logged_in(&self) -> Option<bool> {
        None
    }
}

fn wrong_unlock() -> ProviderError {
    ProviderError::Failed("unlock".to_owned())
}

impl<B: crate::modules::secrets::providers::secret_service::ServiceBus> Provider
    for crate::modules::secrets::providers::secret_service::SecretServiceProvider<B>
{
    fn open(&self, how: Unlock) -> Result<(), ProviderError> {
        match how {
            Unlock::Part(part) => self.unlock(&part),
            _ => Err(wrong_unlock()),
        }
    }
}

impl Provider for KdbxProvider {
    fn open(&self, how: Unlock) -> Result<(), ProviderError> {
        match how {
            Unlock::Key { password, key_file } => {
                self.unlock(password.as_ref().map(|p| p.as_slice()), key_file.as_deref())
            }
            Unlock::Composite(key) => self.unlock_with_key(key),
            _ => Err(wrong_unlock()),
        }
    }
}

impl Provider for BitwardenProvider {
    fn open(&self, how: Unlock) -> Result<(), ProviderError> {
        match how {
            Unlock::Master(password) => self.unlock(&password),
            _ => Err(wrong_unlock()),
        }
    }

    fn logged_in(&self) -> Option<bool> {
        use crate::modules::secrets::providers::bitwarden::Status;
        match self.status() {
            Ok(Status::Unauthenticated) => Some(false),
            _ => Some(true),
        }
    }
}

/// An entry as listed, with the name scripts use for it (`None`: none, or the same name fits
/// another entry too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub entry: ProviderEntry,
    pub script: Option<String>,
}

/// What the last listing of a source said.
#[derive(Clone, Debug, Default)]
pub struct View {
    /// `None`: not looked at yet (since the vault was unlocked).
    pub state: Option<ProviderState>,
    pub entries: Vec<Listed>,
    pub locked: Vec<LockedPart>,
    /// Bitwarden that is not logged in (`bw login` first).
    pub logged_out: bool,
    pub error: Option<String>,
    /// A background step runs for it.
    pub busy: bool,
    /// Script name (and Bitwarden id) → entry index; `None`: fits two entries.
    names: HashMap<String, Option<usize>>,
}

impl View {
    /// Takes a new listing; names that fit two entries fit none.
    fn listed(&mut self, kind: SourceKind, label: &str, listing: Listing) {
        let mut names: HashMap<String, Option<usize>> = HashMap::new();
        let mut add = |name: String, index: usize| {
            names
                .entry(name)
                .and_modify(|slot| {
                    if *slot != Some(index) {
                        *slot = None;
                    }
                })
                .or_insert(Some(index));
        };
        let mut scripts = Vec::with_capacity(listing.entries.len());
        for (index, entry) in listing.entries.iter().enumerate() {
            let script = name::entry_name(kind, label, &entry.group, &entry.name);
            if let Some(script) = &script {
                add(script.clone(), index);
            }
            if kind == SourceKind::Bitwarden {
                add(format!("bw:{}", entry.reference.as_str()), index);
            }
            scripts.push(script);
        }
        self.entries = listing
            .entries
            .into_iter()
            .zip(scripts)
            .map(|(entry, script)| {
                let unique = script
                    .as_ref()
                    .is_some_and(|script| names.get(script).copied().flatten().is_some());
                Listed {
                    entry,
                    script: script.filter(|_| unique),
                }
            })
            .collect();
        self.locked = listing.locked;
        self.names = names;
    }

    fn forget(&mut self) {
        *self = View::default();
    }

    /// Whether the script name `name` leads to exactly this entry (and no other) in this
    /// listing.
    fn leads_to(&self, name: &SecretRef, entry: &EntryRef) -> bool {
        matches!(self.names.get(name.as_str()), Some(Some(at))
            if self.entries.get(*at).is_some_and(|listed| listed.entry.reference == *entry))
    }
}

/// Whether `name` still leads to `entry` in a fresh listing of `provider` (the one the value is
/// about to be read from). The lists of the page are as old as the last look; an entry renamed
/// or replaced since (in KeePassXC, in the keyring, in Bitwarden) must not answer for the name
/// the user approved. `fresh` keeps the listings taken for one read, by provider.
fn still_named(
    fresh: &mut HashMap<String, Result<View, ProviderError>>,
    provider: &dyn Provider,
    (kind, label): (SourceKind, &str),
    name: &SecretRef,
    entry: &EntryRef,
) -> Result<bool, ProviderError> {
    let view = fresh.entry(provider.id()).or_insert_with(|| {
        let mut view = View::default();
        provider.list().map(|listing| {
            view.listed(kind, label, listing);
            view
        })
    });
    match view {
        Ok(view) => Ok(view.leads_to(name, entry)),
        Err(error) => Err(error.clone()),
    }
}

/// Checks that `name` still leads to `entry` (a fresh listing of `provider`), else
/// [`ProviderError::NotFound`].
pub(crate) fn check_named(
    provider: &dyn Provider,
    place: (SourceKind, &str),
    name: &SecretRef,
    entry: &EntryRef,
) -> Result<(), ProviderError> {
    if still_named(&mut HashMap::new(), provider, place, name, entry)? {
        Ok(())
    } else {
        Err(ProviderError::NotFound)
    }
}

/// One password manager of the page.
pub struct Source {
    pub kind: SourceKind,
    /// The KeePass file (and key file) of a `Kdbx` source.
    pub file: Option<KdbxFile>,
    /// The file name without `.kdbx` (the `<file>` of `kdbx:<file>/…`); empty for the others.
    pub label: String,
    provider: Arc<dyn Provider>,
    pub view: View,
    /// Patina unlocked it since the last lock (whatever the listing says since): the vault's
    /// lock locks it.
    pub opened: bool,
    /// The unlock with the vault's key was started (or the user locked it by hand) since the
    /// vault was unlocked: it is not tried again until the next unlock of the vault.
    pub auto_done: bool,
}

impl Source {
    pub fn new(kind: SourceKind, file: Option<KdbxFile>, provider: Arc<dyn Provider>) -> Source {
        let label = file
            .as_ref()
            .map(|file| name::kdbx_label(&file.path))
            .unwrap_or_default();
        Source {
            kind,
            file,
            label,
            provider,
            view: View::default(),
            opened: false,
            auto_done: false,
        }
    }

    /// A stable id of the source (the provider's).
    pub fn id(&self) -> String {
        self.provider.id()
    }

    pub fn provider(&self) -> Arc<dyn Provider> {
        self.provider.clone()
    }

    pub fn unlocked(&self) -> bool {
        self.view.state == Some(ProviderState::Unlocked)
    }

    /// Whether this source holds what the script name `entry` (after `kind:`) points into.
    fn holds(&self, kind: SourceKind, entry: &str) -> bool {
        self.kind == kind
            && (kind != SourceKind::Kdbx
                || entry
                    .strip_prefix(self.label.as_str())
                    .is_some_and(|rest| rest.starts_with('/')))
    }
}

/// Where a name a script asks for leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    /// This entry of the source at this index.
    Entry(usize, EntryRef),
    /// Its source is locked (or not looked at yet).
    Locked,
    /// No such entry (or the name fits two).
    Missing,
}

/// The password managers of this Patina.
#[derive(Default)]
pub struct Sources {
    pub list: Vec<Source>,
    /// Counts the locks: a background result of an older epoch is dropped.
    pub epoch: u64,
    /// `bw` was looked for (once per Patina).
    pub bw_looked: bool,
    /// The newest lines of the access log as last read, and when.
    pub log: Vec<crate::modules::secrets::access::log::Record>,
    pub log_read: Option<std::time::Instant>,
    /// The vault was unlocked when the sources last looked: its lock is to be followed.
    pub vault_open: bool,
    /// Tests: the reads of the entries table started (source, reference, what, reveal); a
    /// test runs the job itself, as a task would.
    #[cfg(test)]
    pub started: Vec<(String, String, Want, bool)>,
    /// Tests: the sources an unlock with the vault's key was started for.
    #[cfg(test)]
    pub auto_unlocks: Vec<String>,
}

impl Sources {
    pub fn find(&self, id: &str) -> Option<&Source> {
        self.list.iter().find(|source| source.id() == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Source> {
        self.list.iter_mut().find(|source| source.id() == id)
    }

    /// Where `name` leads (vault names lead nowhere here).
    pub fn resolve(&self, name: &SecretRef) -> Resolved {
        let Some((kind, entry)) = name.entry() else {
            return Resolved::Missing;
        };
        let Some((index, source)) = self
            .list
            .iter()
            .enumerate()
            .find(|(_, source)| source.holds(kind, entry))
        else {
            return Resolved::Missing;
        };
        match source.view.state {
            Some(ProviderState::Unlocked) => {}
            Some(ProviderState::Missing) => return Resolved::Missing,
            Some(ProviderState::Locked) | None => return Resolved::Locked,
        }
        match source.view.names.get(name.as_str()) {
            Some(Some(at)) => source.view.entries.get(*at).map_or(Resolved::Missing, |e| {
                Resolved::Entry(index, e.entry.reference.clone())
            }),
            Some(None) => Resolved::Missing,
            // Maybe in a locked collection of the keyring.
            None if !source.view.locked.is_empty() => Resolved::Locked,
            None => Resolved::Missing,
        }
    }

    /// Whether any source is open or holds a listing (then a vault lock has work to do).
    pub fn any_open(&self) -> bool {
        self.list
            .iter()
            .any(|source| source.view.state.is_some() || !source.view.entries.is_empty())
    }

    /// The vault locked: every listing goes now, and the providers are to be locked on a
    /// background thread. Every KeePass file (forgetting a key costs nothing, whatever its
    /// listing said), the others only when Patina unlocked them (`bw lock` would also end a
    /// session the user opened in a terminal). The decision follows what Patina did, not the
    /// last listing: a source whose file or program failed to answer still holds its key.
    /// Results of steps still running are dropped when they come (an unlock among them is
    /// undone then).
    pub fn lock_all(&mut self) -> Vec<Arc<dyn Provider>> {
        self.epoch += 1;
        self.vault_open = false;
        let open = self
            .list
            .iter()
            .filter(|source| source.kind == SourceKind::Kdbx || source.opened || source.unlocked())
            .map(Source::provider)
            .collect();
        for source in &mut self.list {
            source.view.forget();
            source.opened = false;
            source.auto_done = false;
        }
        open
    }
}

/// The vault's name for the key of the KeePass file of source `id` (`kdbx:<hash>`): one of
/// Patina's own names (`_kdbx.<hash>`), never listed or given to a script.
pub fn vault_key_name(id: &str) -> Option<crate::modules::secrets::vault::SecretName> {
    let hash = id.strip_prefix("kdbx:")?;
    crate::modules::secrets::vault::SecretName::reserved(&format!("kdbx.{hash}")).ok()
}

/// Whether `name` is the vault's name of a KeePass file's key ([`vault_key_name`]).
pub fn is_vault_key_name(name: &crate::modules::secrets::vault::SecretName) -> bool {
    name.as_str().starts_with("_kdbx.")
}

pub use page::Want;

/// What the entries table read of an entry: a password or a one-time code. Never printed.
#[derive(Clone)]
pub enum Read {
    Password(SecretValue),
    Otp(crate::modules::secrets::providers::OtpCode),
}

impl std::fmt::Debug for Read {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Read(***)")
    }
}

impl Read {
    /// The text to copy or show.
    pub fn value(&self) -> SecretValue {
        match self {
            Read::Password(value) => value.clone(),
            Read::Otp(code) => SecretValue::new(code.code.as_bytes()),
        }
    }
}

/// A job that reads `want` of `entry` for the entries table (run it on a thread). A password
/// goes into the masking like every value read from a password manager; a value read while the
/// vault locked is dropped (and wiped). Take it on the UI thread: it holds the masking's handle
/// and the lock count of then.
pub fn read_job(
    provider: Arc<dyn Provider>,
    entry: EntryRef,
    want: Want,
    locks: Arc<AtomicU64>,
) -> impl FnOnce() -> Result<Read, ProviderError> + Send + 'static {
    let opened_at = locks.load(Ordering::SeqCst);
    let mask = crate::modules::secrets::vault::mask::handle();
    move || {
        let read = match want {
            Want::Password => Read::Password(Lookup::read(provider.as_ref(), &entry)?),
            Want::Otp => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |since| since.as_secs());
                Read::Otp(provider.otp(&entry, now)?)
            }
        };
        if locks.load(Ordering::SeqCst) != opened_at {
            return Err(ProviderError::Locked);
        }
        if let Read::Password(value) = &read {
            mask.learn(std::slice::from_ref(value));
        }
        Ok(read)
    }
}

/// Locks `providers` (on a background thread: `bw lock` is a program, a KeePass file may be
/// in the middle of its key derivation). Failures are logged, nothing else can be done.
pub fn lock_providers(providers: &[Arc<dyn Provider>]) {
    for provider in providers {
        if let Err(error) = provider.lock() {
            log::warn!(
                "secrets: locking {} failed: {}",
                provider.id(),
                error.message()
            );
        }
    }
}

/// The source names are looked up in while the vault is unlocked: the vault's secrets and the
/// entries of the unlocked password managers.
pub struct Lookup<'a> {
    pub vault: &'a Vault,
    pub sources: &'a Sources,
    /// The vault's lock counter ([`crate::modules::secrets::session::Secrets::lock_count`]): a value read on a
    /// thread is dropped when it changed meanwhile.
    pub locks: Arc<AtomicU64>,
}

impl Lookup<'_> {
    /// The value of a provider entry, read now (blocks): as vault value, or why not.
    fn read(provider: &dyn Provider, entry: &EntryRef) -> Result<SecretValue, ProviderError> {
        let secret = provider.value(entry)?;
        let bytes = secret.expose();
        if bytes.is_empty() || bytes.len() > MAX_VALUE {
            return Err(ProviderError::NoValue);
        }
        Ok(SecretValue::new(bytes))
    }
}

impl BrokerSource for Lookup<'_> {
    fn level(&self, name: &SecretRef) -> Option<Approval> {
        match name.vault_name() {
            Some(_) => BrokerSource::level(self.vault, name),
            // No level of its own: the global level applies, never weaker than the card.
            None => match self.sources.resolve(name) {
                Resolved::Entry(..) => Some(Approval::Confirm),
                Resolved::Locked | Resolved::Missing => None,
            },
        }
    }

    fn value(&self, name: &SecretRef) -> Option<SecretValue> {
        // Entries of password managers are read on a thread ([`BrokerSource::fetch`]).
        name.vault_name()?;
        BrokerSource::value(self.vault, name)
    }

    fn credential(&self) -> Option<Credential> {
        BrokerSource::credential(self.vault)
    }

    fn credentials(&self) -> Vec<Credential> {
        BrokerSource::credentials(self.vault)
    }

    fn locked(&self, name: &SecretRef) -> bool {
        self.sources.resolve(name) == Resolved::Locked
    }

    fn fetch(&self, names: &[SecretRef]) -> Option<Fetch> {
        if names.iter().all(|name| name.vault_name().is_some()) {
            return None;
        }
        enum Plan {
            Have(Option<SecretValue>),
            /// The source, the entry, and the name that led to it (with the source's kind and
            /// file label to check it again).
            Read(Arc<dyn Provider>, EntryRef, SecretRef, SourceKind, String),
            Gone,
        }
        let plans: Vec<Plan> = names
            .iter()
            .map(|name| match name.vault_name() {
                Some(_) => Plan::Have(BrokerSource::value(self.vault, name)),
                None => match self.sources.resolve(name) {
                    Resolved::Entry(index, entry) => {
                        let source = &self.sources.list[index];
                        Plan::Read(
                            source.provider(),
                            entry,
                            name.clone(),
                            source.kind,
                            source.label.clone(),
                        )
                    }
                    _ => Plan::Gone,
                },
            })
            .collect();
        let locks = self.locks.clone();
        let opened_at = locks.load(Ordering::SeqCst);
        let mask = crate::modules::secrets::vault::mask::handle();
        Some(Box::new(move || {
            let mut values = Vec::with_capacity(plans.len());
            // What the managers gave: masked from now on (presentation mode, exports, copies,
            // the evidence log, the assistant), like the vault's own values.
            let mut read = Vec::new();
            let mut fresh = HashMap::new();
            for (index, plan) in plans.into_iter().enumerate() {
                let value = match plan {
                    Plan::Have(value) => value.ok_or(FetchError::NotFound(index))?,
                    Plan::Gone => return Err(FetchError::NotFound(index)),
                    Plan::Read(provider, entry, name, kind, label) => match still_named(
                        &mut fresh,
                        provider.as_ref(),
                        (kind, &label),
                        &name,
                        &entry,
                    )
                    .and_then(|same| {
                        if same {
                            Lookup::read(provider.as_ref(), &entry)
                        } else {
                            // Renamed, replaced or gone since the page listed it.
                            Err(ProviderError::NotFound)
                        }
                    }) {
                        Ok(value) => {
                            read.push(value.clone());
                            value
                        }
                        Err(ProviderError::NotFound | ProviderError::NoValue) => {
                            return Err(FetchError::NotFound(index))
                        }
                        Err(error) => {
                            log::warn!(
                                "secrets: {} could not be read for a script: {}",
                                provider.id(),
                                error.message()
                            );
                            return Err(FetchError::Locked);
                        }
                    },
                };
                values.push(value);
            }
            // The vault locked while the values were read (an approval just before the lock):
            // they are dropped (and wiped), nothing is delivered behind a locked vault.
            if locks.load(Ordering::SeqCst) != opened_at {
                return Err(FetchError::Locked);
            }
            mask.learn(&read);
            Ok(values)
        }))
    }
}
