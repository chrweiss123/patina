// SPDX-License-Identifier: GPL-3.0-or-later
//! Relay management in the running window: one [`Slot`] per registered relay, the jobs that
//! sync it or send a change (off the UI thread, each on its own short connection), and the
//! snapshots for the settings page.
//!
//! A job takes the relay's slot out, works on it and hands it back with [`Msg`]; meanwhile the
//! page keeps showing the last snapshot as busy and refuses a second click.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::Task;
use patina_link::AccessKey;

use super::keys::TeamKeys;
use super::ledger::{self, Context, Problem, Slot};
use super::page::Request;
use super::transport::{
    Bounded, Connector, Limit, RelayConnector, JOB_DEADLINE, JOB_LOG_BYTES, SHARE_JOB_DEADLINE,
};
use super::view::Snapshot;
use crate::remote::paths::access::AccessStore;
use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::{Relay, RelayFingerprint};
use crate::{App, Message};

/// A slot travelling back from its job, with the job's token (see [`Manager::start`]).
#[derive(Clone)]
pub struct Returned {
    pub(super) slot: Arc<Mutex<Option<Slot>>>,
    pub(super) token: u64,
}

impl std::fmt::Debug for Returned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Returned(..)")
    }
}

/// A finished job: the relay's name and its slot.
pub type Msg = (String, Returned);

/// What a job does.
#[derive(Clone, Debug)]
pub enum Job {
    Sync,
    Activate(zeroize::Zeroizing<String>),
    Act(patina_link::team::Action),
    /// One switch, made into an action on the state it is signed on.
    Toggle(super::page::Toggle, bool),
    Invite {
        name: String,
        uses: u32,
        days: u32,
    },
    /// A step of the team library source "Relay" (`share.rs`).
    Share(super::share::Work),
}

/// What came back to [`Manager::finished`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finished {
    /// The job the relay waited for: its slot is back (or usable again if the job died).
    Done,
    /// The job of a relay removed while it ran: its keyring item and cache are to be deleted
    /// (again) – see [`Manager::cleanup`] – and [`Manager::cleaned`] be called with `token`
    /// once that is done. Nothing of it goes to the pages.
    Removed {
        token: u64,
        fingerprint: RelayFingerprint,
    },
    /// No job the manager waits for (ignored).
    Unknown,
}

/// A relay that a running job or a pending cleanup belongs to.
#[derive(Clone, Debug)]
struct Owner {
    name: String,
    fingerprint: RelayFingerprint,
}

/// The management of every registered relay.
///
/// Every job has its own token: a job's slot comes back only into the relay that started it,
/// never into a relay removed and added again meanwhile (same name or same fingerprint).
pub struct Manager {
    slots: BTreeMap<String, Slot>,
    /// The token of each relay's running job.
    running: BTreeMap<String, (u64, RelayFingerprint)>,
    /// Jobs of relays removed while they ran, by token: what such a job writes is deleted
    /// again when it comes back.
    forgotten: BTreeMap<u64, Owner>,
    /// Those deletions, by token, until they are done.
    cleaning: BTreeMap<u64, Owner>,
    next_token: u64,
    pub(crate) connector: Arc<dyn Connector>,
    pub(crate) keys: Arc<dyn TeamKeys>,
    /// The folder of the cache files (`None`: no cache, e.g. in tests).
    pub(crate) cache: Option<PathBuf>,
}

impl Default for Manager {
    fn default() -> Self {
        Self {
            slots: BTreeMap::new(),
            running: BTreeMap::new(),
            forgotten: BTreeMap::new(),
            cleaning: BTreeMap::new(),
            next_token: 0,
            connector: Arc::new(RelayConnector),
            keys: super::keys::session_keys(),
            cache: crate::logging::state_dir().map(|d| d.join("team")),
        }
    }
}

impl Manager {
    /// The snapshot of a relay for the page.
    pub fn snapshot(&self, relay: &str) -> Snapshot {
        let mut snap = self.slots.get(relay).map(Snapshot::of).unwrap_or_default();
        snap.busy |= self.held(relay, None);
        snap
    }

    /// Whether a job of `relay` runs, or it waits until a removed relay's job or data
    /// deletion with its name or fingerprint is done (see [`Manager::start`]).
    pub fn busy(&self, relay: &Relay) -> bool {
        self.slots.get(&relay.name).is_some_and(|s| s.busy)
            || self.held(&relay.name, Some(&relay.fingerprint))
    }

    /// Whether a relay with this fingerprint is still being removed: its removal, the job it
    /// had running, or the deletion after that job is not done yet.
    pub fn removing(&self, fingerprint: &RelayFingerprint) -> bool {
        self.forgotten
            .values()
            .chain(self.cleaning.values())
            .any(|o| o.fingerprint == *fingerprint)
    }

    /// Tests: the tokens of the data deletions not done yet.
    #[cfg(test)]
    pub fn cleaning_tokens(&self) -> Vec<u64> {
        self.cleaning.keys().copied().collect()
    }

    /// Whether a job of a removed relay with this name (or fingerprint) still runs, or its data
    /// is still being deleted.
    fn held(&self, name: &str, fingerprint: Option<&RelayFingerprint>) -> bool {
        self.forgotten
            .values()
            .chain(self.cleaning.values())
            .any(|o| o.name == name || Some(&o.fingerprint) == fingerprint)
    }

    /// The slot of a relay (for other parts that use the verified state, e.g. the team
    /// library).
    #[allow(dead_code, reason = "the team library builds on it")]
    pub fn slot(&self, relay: &str) -> Option<&Slot> {
        self.slots.get(relay)
    }

    /// Whether the last sync of `relay` said this device is an Active member without remote
    /// access and session sharing: the relay then refuses its forwarding (`AccessDenied`).
    pub fn forwarding_off(&self, relay: &str) -> bool {
        self.slots
            .get(relay)
            .and_then(|s| s.status.as_ref())
            .is_some_and(super::view::forwarding_off)
    }

    /// Starts `job` for `relay` unless one runs; `None` when busy. Also `None` while a job of
    /// a removed relay with the same name or fingerprint still runs or its data is being
    /// deleted: the relay added again starts clean, after that deletion, and nothing of the
    /// old job lands in it.
    ///
    /// Returns the job and the message to send if the job dies before it returns.
    pub fn start(
        &mut self,
        relay: Relay,
        store: Arc<dyn AccessStore>,
        job: Job,
    ) -> Option<(impl FnOnce() -> Msg + Send + 'static, Msg)> {
        if self.held(&relay.name, Some(&relay.fingerprint)) {
            return None;
        }
        let slot = self.slots.entry(relay.name.clone()).or_default();
        if slot.busy {
            return None;
        }
        slot.invitation = None;
        let mut work = slot.clone();
        slot.busy = true;
        work.busy = false;
        let token = self.next_token;
        self.next_token += 1;
        self.running
            .insert(relay.name.clone(), (token, relay.fingerprint.clone()));
        let returned = Returned {
            slot: Arc::new(Mutex::new(None)),
            token,
        };
        let lost = (relay.name.clone(), returned.clone());
        let connector = Arc::clone(&self.connector);
        let keys = Arc::clone(&self.keys);
        let cache = self.cache.clone();
        let job = move || {
            let result = run(&mut work, &relay, &*connector, &*store, &*keys, cache, job);
            work.problem = result.err();
            if let Ok(mut slot) = returned.slot.lock() {
                *slot = Some(work);
            }
            (relay.name, returned)
        };
        Some((job, lost))
    }

    /// A job came back.
    pub fn finished(&mut self, relay: &str, returned: &Returned) -> Finished {
        let slot = returned.slot.lock().ok().and_then(|mut s| s.take());
        let token = returned.token;
        if let Some(owner) = self.forgotten.remove(&token) {
            let fingerprint = owner.fingerprint.clone();
            self.cleaning.insert(token, owner);
            return Finished::Removed { token, fingerprint };
        }
        // Only the job this relay waits for: no other job's slot ever lands in it.
        if self.running.get(relay).map(|r| r.0) != Some(token) {
            return Finished::Unknown;
        }
        self.running.remove(relay);
        match slot {
            Some(slot) => {
                self.slots.insert(relay.to_owned(), slot);
            }
            // The job died: the slot is usable again, as it was, without an older job's
            // problem (which would read as this job's).
            None => {
                if let Some(slot) = self.slots.get_mut(relay) {
                    slot.busy = false;
                    slot.problem = None;
                }
            }
        }
        Finished::Done
    }

    /// The deletion after a removed relay's job ([`Finished::Removed`]) is done.
    pub fn cleaned(&mut self, token: u64) {
        self.cleaning.remove(&token);
    }

    /// Forgets a removed relay; returns the work that deletes its keyring item and cache, and
    /// the token to give [`Manager::cleaned`] once that work (and the rest of the removal) is
    /// done. Until then a relay added again with that name or fingerprint starts no job, so
    /// the deletion never hits data it wrote.
    pub fn forget(&mut self, relay: &Relay) -> (impl FnOnce() + Send + 'static, u64) {
        self.slots.remove(&relay.name);
        let owner = || Owner {
            name: relay.name.clone(),
            fingerprint: relay.fingerprint.clone(),
        };
        if let Some((token, _)) = self.running.remove(&relay.name) {
            self.forgotten.insert(token, owner());
        }
        let token = self.next_token;
        self.next_token += 1;
        self.cleaning.insert(token, owner());
        (self.cleanup(relay.fingerprint.clone()), token)
    }

    /// Deletes the management data of a relay: its keyring item (pins, storage key) and cache.
    pub fn cleanup(&self, fingerprint: RelayFingerprint) -> impl FnOnce() + Send + 'static {
        let keys = Arc::clone(&self.keys);
        let cache = self.cache.clone();
        move || {
            let _ = keys.delete(&fingerprint);
            if let Some(dir) = cache {
                let _ = std::fs::remove_file(ledger::cache_path(&dir, &fingerprint));
                // The relay library's cache of encrypted objects too.
                let _ = std::fs::remove_file(super::cache::path(&dir, &fingerprint));
            }
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The job itself (blocking: network and keyring).
fn run(
    slot: &mut Slot,
    relay: &Relay,
    connector: &dyn Connector,
    store: &dyn AccessStore,
    keys: &dyn TeamKeys,
    cache: Option<PathBuf>,
    job: Job,
) -> Result<(), Problem> {
    let credentials = store
        .get(&relay.fingerprint, true)
        .map_err(|e| Problem::Keyring(e.message()))?
        .ok_or(Problem::Link(LinkError::NoAccessKey))?;
    let access_key = AccessKey::from_code(&credentials.access_key)
        .ok_or(Problem::Link(LinkError::NoAccessKey))?;
    // From the connection on: unlocking the keyring above may take the user a while.
    let started = std::time::Instant::now();
    let limit = match job {
        Job::Share(_) => SHARE_JOB_DEADLINE,
        _ => JOB_DEADLINE,
    };
    let bounded = Bounded::new(
        connector.open(relay, &access_key)?,
        started + limit,
        JOB_LOG_BYTES,
    );
    let hit = bounded.hit_flag();
    let mut link: Box<dyn super::transport::Transport> = Box::new(bounded);
    let ctx = Context {
        relay: &relay.fingerprint,
        access_key: &access_key,
        keys,
        cache: cache.as_deref(),
        now: now(),
        ask: true,
    };
    let result = match job {
        Job::Sync => ledger::sync(slot, &mut *link, &ctx),
        Job::Activate(code) => ledger::activate(slot, &mut *link, &ctx, &code),
        Job::Act(action) => ledger::act(slot, &mut *link, &ctx, action, None),
        Job::Toggle(toggle, on) => {
            ledger::act_on_state(slot, &mut *link, &ctx, &|state| toggle.action(state, on))
        }
        Job::Invite { name, uses, days } => {
            let valid = u64::from(days) * 86_400;
            let code = ledger::invite(slot, &mut *link, &ctx, &name, uses, valid)?;
            let line = super::view::invitation_line(relay, &code);
            slot.invitation = Some(zeroize::Zeroizing::new(line));
            Ok(())
        }
        Job::Share(work) => super::share::run(slot, &mut *link, &ctx, work),
    };
    limited(result, hit.get())
}

/// A job's result once its transport says whether a limit cut it: a limit ends the job (a
/// request failed at it), also when the job went on and ended `Ok` (a sharing job tells a
/// failed step as a notice), and it is said which limit. What verified before stays in the
/// slot and the cache either way.
pub(super) fn limited(result: Result<(), Problem>, hit: Option<Limit>) -> Result<(), Problem> {
    match hit {
        Some(limit) => Err(Problem::Limit(limit)),
        None => result,
    }
}

impl App {
    /// A request of the "Management" section.
    pub(crate) fn remote_team_request(&mut self, request: Request) -> Task<Message> {
        let (name, job) = match request {
            Request::Sync(name) => (name, Job::Sync),
            Request::Activate { relay, code } => (relay, Job::Activate(code)),
            Request::Act { relay, action } => (relay, Job::Act(action)),
            Request::Toggle { relay, toggle, on } => (relay, Job::Toggle(toggle, on)),
            Request::Invite {
                relay,
                name,
                uses,
                days,
            } => (relay, Job::Invite { name, uses, days }),
        };
        let rules = crate::remote::paths::policy::RemoteRules::current();
        let Some(relay) = rules
            .effective(&self.remote_paths.paths.relays)
            .into_iter()
            .find(|r| r.name == name)
        else {
            return Task::none();
        };
        if rules.check_relay(&relay).is_err() {
            return Task::none();
        }
        let store = Arc::clone(&self.remote_paths.store);
        let Some((work, lost)) = self.remote_paths.team.start(relay, store, job) else {
            return Task::none();
        };
        self.remote_team_refresh();
        Task::perform(crate::updater::blocking(work), move |r| {
            Message::RemotePaths(crate::remote::paths::app::Msg::Team(r.unwrap_or(lost)))
        })
    }

    /// A job came back.
    pub(crate) fn remote_team_finished(&mut self, done: Msg) -> Task<Message> {
        let finished = self.remote_paths.team.finished(&done.0, &done.1);
        self.remote_team_refresh();
        match finished {
            Finished::Done => {
                self.relay_library_finished(&done.0);
                Task::none()
            }
            // A removed relay's job: nothing of it goes to the pages.
            Finished::Removed { token, fingerprint } => {
                let cleanup = self.remote_paths.team.cleanup(fingerprint);
                Task::perform(crate::updater::blocking(cleanup), move |_| {
                    Message::RemotePaths(crate::remote::paths::app::Msg::TeamCleaned(token))
                })
            }
            Finished::Unknown => Task::none(),
        }
    }

    /// The data a removed relay (or its job) left is deleted: a relay added again may start
    /// jobs once nothing else of it is pending.
    pub(crate) fn remote_team_cleaned(&mut self, token: u64) {
        self.remote_paths.team.cleaned(token);
        self.remote_team_refresh();
        self.relay_library_refresh();
    }

    /// The page's snapshots.
    pub(crate) fn remote_team_refresh(&mut self) {
        let Some(dialog) = &self.settings_dialog else {
            return;
        };
        let names: Vec<String> = dialog
            .remote_paths
            .relays
            .iter()
            .map(|r| r.name.clone())
            .collect();
        // How this device sees the members (the end-to-end trust anchor).
        let trust: std::collections::BTreeMap<String, super::trust::TrustSet> = names
            .iter()
            .filter_map(|n| self.relay_trust(n).map(|t| (n.clone(), t)))
            .collect();
        let Some(dialog) = &mut self.settings_dialog else {
            return;
        };
        let page = &mut dialog.remote_paths.team;
        let relays = crate::remote::paths::policy::RemoteRules::current()
            .effective(&self.remote_paths.paths.relays);
        let team = &self.remote_paths.team;
        page.snapshots = names
            .into_iter()
            .map(|n| {
                let mut snap = team.snapshot(&n);
                // Also held while a removed relay with its fingerprint is not done yet.
                snap.busy |= relays.iter().any(|r| r.name == n && team.busy(r));
                snap.trust = trust.get(&n).cloned();
                (n, snap)
            })
            .collect();
        if page
            .open
            .as_ref()
            .is_some_and(|o| !page.snapshots.contains_key(o))
        {
            page.open = None;
        }
    }
}
