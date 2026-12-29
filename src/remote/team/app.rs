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
    Bounded, Connector, RelayConnector, JOB_DEADLINE, JOB_LOG_BYTES, SHARE_JOB_DEADLINE,
};
use super::view::Snapshot;
use crate::remote::paths::access::AccessStore;
use crate::remote::paths::client::LinkError;
use crate::remote::paths::relays::{Relay, RelayFingerprint};
use crate::{App, Message};

/// A slot travelling back from its job.
#[derive(Clone)]
pub struct Returned(pub(super) Arc<Mutex<Option<Slot>>>);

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
    Invite {
        name: String,
        uses: u32,
        days: u32,
    },
    /// A step of the team library source "Relay" (`share.rs`).
    Share(super::share::Work),
}

/// The management of every registered relay.
pub struct Manager {
    slots: BTreeMap<String, Slot>,
    /// Relays removed while a job of theirs ran: what the job writes is deleted again when it
    /// comes back.
    forgotten: BTreeMap<String, RelayFingerprint>,
    pub(crate) connector: Arc<dyn Connector>,
    pub(crate) keys: Arc<dyn TeamKeys>,
    /// The folder of the cache files (`None`: no cache, e.g. in tests).
    pub(crate) cache: Option<PathBuf>,
}

impl Default for Manager {
    fn default() -> Self {
        Self {
            slots: BTreeMap::new(),
            forgotten: BTreeMap::new(),
            connector: Arc::new(RelayConnector),
            keys: super::keys::session_keys(),
            cache: crate::logging::state_dir().map(|d| d.join("team")),
        }
    }
}

impl Manager {
    /// The snapshot of a relay for the page.
    pub fn snapshot(&self, relay: &str) -> Snapshot {
        self.slots.get(relay).map(Snapshot::of).unwrap_or_default()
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

    /// Starts `job` for `relay` unless one runs; `None` when busy.
    pub fn start(
        &mut self,
        relay: Relay,
        store: Arc<dyn AccessStore>,
        job: Job,
    ) -> Option<impl FnOnce() -> Msg + Send + 'static> {
        let slot = self.slots.entry(relay.name.clone()).or_default();
        if slot.busy {
            return None;
        }
        slot.invitation = None;
        let mut work = slot.clone();
        slot.busy = true;
        work.busy = false;
        let connector = Arc::clone(&self.connector);
        let keys = Arc::clone(&self.keys);
        let cache = self.cache.clone();
        Some(move || {
            let result = run(&mut work, &relay, &*connector, &*store, &*keys, cache, job);
            work.problem = result.err();
            (relay.name, Returned(Arc::new(Mutex::new(Some(work)))))
        })
    }

    /// A job came back. `Some(fingerprint)`: its relay was removed meanwhile, so its keyring
    /// item and cache are to be deleted (again) – see [`Manager::cleanup`].
    pub fn finished(&mut self, relay: &str, returned: &Returned) -> Option<RelayFingerprint> {
        let slot = returned.0.lock().ok().and_then(|mut s| s.take());
        if let Some(fingerprint) = self.forgotten.remove(relay) {
            return Some(fingerprint);
        }
        match slot {
            Some(slot) => {
                self.slots.insert(relay.to_owned(), slot);
            }
            // The job died: the slot is usable again, as it was.
            None => {
                if let Some(slot) = self.slots.get_mut(relay) {
                    slot.busy = false;
                }
            }
        }
        None
    }

    /// Forgets a removed relay; returns the work that deletes its keyring item and cache.
    pub fn forget(&mut self, relay: &Relay) -> impl FnOnce() + Send + 'static {
        if self.slots.remove(&relay.name).is_some_and(|s| s.busy) {
            self.forgotten
                .insert(relay.name.clone(), relay.fingerprint.clone());
        }
        self.cleanup(relay.fingerprint.clone())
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
        Job::Invite { name, uses, days } => {
            let valid = u64::from(days) * 86_400;
            let code = ledger::invite(slot, &mut *link, &ctx, &name, uses, valid)?;
            let line = super::view::invitation_line(relay, &code);
            slot.invitation = Some(zeroize::Zeroizing::new(line));
            Ok(())
        }
        Job::Share(work) => super::share::run(slot, &mut *link, &ctx, work),
    };
    // A limit ends the job with whatever error it caused: say which limit.
    match hit.get() {
        Some(limit) => result.map_err(|_| Problem::Limit(limit)),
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
            Request::Invite {
                relay,
                name,
                uses,
                days,
            } => (relay, Job::Invite { name, uses, days }),
        };
        let rules = crate::policy::current().remote.clone();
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
        let Some(work) = self.remote_paths.team.start(relay, store, job) else {
            return Task::none();
        };
        self.remote_team_refresh();
        Task::perform(crate::updater::blocking(work), move |r| {
            let done = r.unwrap_or_else(|_| (name, Returned(Arc::new(Mutex::new(None)))));
            Message::RemotePaths(crate::remote::paths::app::Msg::Team(done))
        })
    }

    /// A job came back.
    pub(crate) fn remote_team_finished(&mut self, done: Msg) -> Task<Message> {
        let removed = self.remote_paths.team.finished(&done.0, &done.1);
        self.remote_team_refresh();
        self.relay_library_finished(&done.0);
        match removed {
            Some(fingerprint) => {
                let cleanup = self.remote_paths.team.cleanup(fingerprint);
                Task::perform(crate::updater::blocking(cleanup), |_| {
                    Message::RemotePaths(crate::remote::paths::app::Msg::Tick)
                })
            }
            None => Task::none(),
        }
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
        page.snapshots = names
            .into_iter()
            .map(|n| {
                let mut snap = self.remote_paths.team.snapshot(&n);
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
