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
pub mod name;
pub mod page;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use zeroize::Zeroizing;

pub use name::{SecretRef, SourceKind, MAX_REF};

use crate::secret_access::{Fetch, FetchError, Source as BrokerSource};
use crate::secret_providers::{
    bitwarden::BitwardenProvider, kdbx::KdbxProvider, EntryRef, Listing, LockedPart, ProviderEntry,
    ProviderError, ProviderState, SecretProvider,
};
use crate::secrets::{Approval, Credential, SecretValue, Vault, MAX_VALUE};

/// Most KeePass files on the page.
pub const MAX_FILES: usize = 16;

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

impl<B: crate::secret_providers::secret_service::ServiceBus> Provider
    for crate::secret_providers::secret_service::SecretServiceProvider<B>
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
        use crate::secret_providers::bitwarden::Status;
        match self.status() {
            Ok(Status::Unauthenticated) => Some(false),
            _ => Some(true),
        }
    }
}

/// A KeePass file as remembered in the settings (never its password).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdbxFile {
    pub path: PathBuf,
    pub key_file: Option<PathBuf>,
}

impl KdbxFile {
    /// As written in `[secrets] kdbx_files`: the path, then a tab and the key file if any.
    pub fn to_config(&self) -> String {
        match &self.key_file {
            Some(key) => format!("{}\t{}", self.path.display(), key.display()),
            None => self.path.display().to_string(),
        }
    }

    /// One item of `[secrets] kdbx_files`, if it is two absolute paths at most (text, no line
    /// breaks, at most 4096 bytes each).
    pub fn from_config(item: &str) -> Option<KdbxFile> {
        let (path, key) = match item.split_once('\t') {
            Some((path, key)) => (path, Some(key)),
            None => (item, None),
        };
        let checked = |text: &str| {
            let ok = text.starts_with('/')
                && text.len() <= 4096
                && !text.contains(['\t', '\n', '\r', '\0']);
            ok.then(|| PathBuf::from(text))
        };
        Some(KdbxFile {
            path: checked(path)?,
            key_file: match key {
                Some(key) => Some(checked(key)?),
                None => None,
            },
        })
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
    pub log: Vec<crate::secret_access::log::Record>,
    pub log_read: Option<std::time::Instant>,
    /// The vault was unlocked when the sources last looked: its lock is to be followed.
    pub vault_open: bool,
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
        }
        open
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
        self.vault.credential()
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
            Read(Arc<dyn Provider>, EntryRef),
            Gone,
        }
        let plans: Vec<Plan> = names
            .iter()
            .map(|name| match name.vault_name() {
                Some(_) => Plan::Have(BrokerSource::value(self.vault, name)),
                None => match self.sources.resolve(name) {
                    Resolved::Entry(index, entry) => {
                        Plan::Read(self.sources.list[index].provider(), entry)
                    }
                    _ => Plan::Gone,
                },
            })
            .collect();
        Some(Box::new(move || {
            let mut values = Vec::with_capacity(plans.len());
            for (index, plan) in plans.into_iter().enumerate() {
                let value = match plan {
                    Plan::Have(value) => value.ok_or(FetchError::NotFound(index))?,
                    Plan::Gone => return Err(FetchError::NotFound(index)),
                    Plan::Read(provider, entry) => match Lookup::read(provider.as_ref(), &entry) {
                        Ok(value) => value,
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
            Ok(values)
        }))
    }
}
