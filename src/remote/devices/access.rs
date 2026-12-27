// SPDX-License-Identifier: GPL-3.0-or-later
//! Who may connect, and with what: the target-side decision for incoming connections, the
//! running connections and their rights, blocking, expiry and the evidence of all of it.
//!
//! Only this device decides (end to end), never a relay. The connection layer (relay client,
//! direct path, session service) calls the [`AccessGate`] for every incoming handshake:
//!
//! 1. [`AccessGate::may_try`] before it decrypts anything from a source (the brake),
//! 2. [`AccessGate::lookup`] inside `patina_link::Responder::accept`: unknown, blocked or
//!    expired devices and devices the policy does not let in are `None`, so the handshake fails
//!    silently – no answer, no dialog; [`AccessGate::seen`] as its `remember`: stores the
//!    timestamp of message 1 before message 2 goes out (no replay of message 1),
//! 3. [`AccessGate::failed`] for every silent failure (feeds the brake),
//! 4. [`AccessGate::admit`] once the handshake finished and the initiator asked for rights:
//!    an own device gets its rights at once; a trusted device or a guest waits for the user of
//!    this device ([`Ticket`], shown by the confirmation card); everything else is refused.
//!
//! Running connections are [`Connection`]s. Whatever changes a device – its rights, its level,
//! its end, a block, removal, the policy – takes effect at once: [`Registry::rights`] answers
//! from the current state for every frame, and every registered [`ConnectionControl`] (the
//! connection layer, the sharing) is told to send `RightsChanged` or to end the connection.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use patina_link::{
    DeviceIdentity, Fingerprint, Grant, KnownPeer, PairSecret, PairingRecord, PublicIdentity,
    Rights, TrustLevel,
};

use super::book::{self, Book, Device};
use super::brake::Brake;
use super::evidence::{self, Event, Side, Who};
use super::keys::{self, Vault};
use super::policy::DeviceRules;
use crate::plugin::secret::SecretError;

/// How long a confirmation waits for the user before the connection is refused.
pub const CONFIRM_TIMEOUT: Duration = Duration::from_secs(60);
/// The most confirmations waiting at once; more are refused without a dialog.
pub const MAX_PENDING: usize = 4;

/// The id of a running (or waiting) connection, unique for this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(pub u64);

/// Why a connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The device was blocked.
    Blocked,
    /// The device was removed.
    Removed,
    /// Its grant ended (time up, or the rights left nothing).
    Expired,
    /// The policy no longer lets the device in.
    Policy,
    /// The user ended it (also the emergency stop).
    Stopped,
}

impl Ending {
    fn text(self) -> &'static str {
        match self {
            Ending::Blocked => "device blocked",
            Ending::Removed => "device removed",
            Ending::Expired => "access expired",
            Ending::Policy => "not allowed by the system policy",
            Ending::Stopped => "ended by the user",
        }
    }
}

/// What the connection layer and the sharing do when this device changes a running
/// connection. Called without any lock held, possibly from the UI thread: it must not block.
pub trait ConnectionControl: Send + Sync {
    /// End the connection now: send `Control::Revoked`, close the session, drop its shares.
    fn end(&self, id: ConnectionId, why: Ending);
    /// The rights of the running connection changed: send `Control::RightsChanged`.
    fn rights_changed(&self, id: ConnectionId, rights: Rights, expires_at: Option<u64>);
}

/// What the connection layer calls for incoming handshakes (see the module documentation).
pub trait AccessGate: Send + Sync {
    /// Whether to look at what `source` sent at all (false: drop it unread, answer nothing).
    fn may_try(&self, source: &[u8]) -> bool;
    /// The lookup for `Responder::accept`: `None` for every device that is not let in.
    fn lookup(&self, fingerprint: &Fingerprint) -> Option<KnownPeer>;
    /// The `remember` of `Responder::accept`: stores the handshake timestamp of a device if it
    /// is newer than the stored one (and says whether it was), before message 2 is sent.
    fn seen(&self, fingerprint: &Fingerprint, timestamp: u64) -> bool;
    /// An attempt from `source` failed silently.
    fn failed(&self, source: &[u8]);
    /// The handshake with a paired device finished and it asked for rights.
    fn admit(&self, source: &[u8], admitted: Admitted) -> Admission;
}

/// An authenticated initiator and what it asks for.
#[derive(Clone, Debug)]
pub struct Admitted {
    /// The initiator's identity as `Responder::peer` gives it (checked against the pin).
    pub peer: PublicIdentity,
    /// `Responder::timestamp` (already stored by [`AccessGate::seen`]).
    pub timestamp: u64,
    /// The rights of its `AccessRequest`.
    pub requested: Rights,
    /// How it came: "direct" or the relay's name (for the evidence log).
    pub route: String,
}

/// The answer to [`AccessGate::admit`].
#[derive(Debug)]
pub enum Admission {
    /// Send `AccessDecision` with the connection's rights and end.
    Granted(Connection),
    /// The user of this device decides; the connection waits.
    Ask(Ticket),
    /// Send `AccessDecision` with no rights (or nothing) and close.
    Refused,
}

/// A connection that was let in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub id: ConnectionId,
    pub fingerprint: Fingerprint,
    pub name: String,
    pub level: TrustLevel,
    /// The rights granted (narrower later through `ConnectionControl::rights_changed`).
    pub rights: Rights,
    pub expires_at: Option<u64>,
}

/// A connection waiting for the user's confirmation.
#[derive(Debug)]
pub struct Ticket {
    pub id: ConnectionId,
    answer: mpsc::Receiver<Option<Connection>>,
}

impl Ticket {
    /// Waits for the user's answer, at most `timeout`; `None`: refused or no answer.
    pub fn wait(&self, timeout: Duration) -> Option<Connection> {
        self.answer.recv_timeout(timeout).ok().flatten()
    }

    /// The answer if there is one yet: `Some(None)` refused, `None` still waiting.
    pub fn try_answer(&self) -> Option<Option<Connection>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

/// A question for the user of this device, as the confirmation card shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub id: ConnectionId,
    pub name: String,
    pub fingerprint: Fingerprint,
    pub level: TrustLevel,
    /// What the device asked for and may get.
    pub rights: Rights,
    pub expires_at: Option<u64>,
    pub route: String,
}

struct Pending {
    question: Question,
    asked: Instant,
    answer: mpsc::Sender<Option<Connection>>,
}

/// A device as the management page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub fingerprint: Fingerprint,
    /// The stored grant.
    pub grant: Grant,
    /// The level the policy lets count (`None`: not let in).
    pub allowed_level: Option<TrustLevel>,
    pub blocked: bool,
    pub expired: bool,
    pub last_contact: Option<u64>,
    pub connections: usize,
}

struct Live {
    connection: Connection,
    side: Side,
}

struct Inner {
    book: Book,
    path: Option<PathBuf>,
    vault: Arc<dyn Vault>,
    identity: Option<Arc<DeviceIdentity>>,
    secrets: HashMap<[u8; 32], PairSecret>,
    /// The keyring could not be read (locked, missing): what to tell the user.
    locked: Option<String>,
    brake: Brake,
    rules: DeviceRules,
    live: Vec<Live>,
    /// Outgoing connections being made (see [`Registry::reserve_id`]).
    reserved: Vec<(ConnectionId, Fingerprint)>,
    pending: Vec<Pending>,
    controls: Vec<Arc<dyn ConnectionControl>>,
    log: evidence::Log,
    next_id: u64,
    /// Problems for the user (saving failed …), taken by the application.
    notices: Vec<String>,
}

/// This device's identity and the pair secrets, as read from the keyring.
type Keys = (Option<DeviceIdentity>, HashMap<[u8; 32], PairSecret>);

/// What to tell the controls once the lock is released.
enum Action {
    End(ConnectionId, Ending),
    Rights(ConnectionId, Rights, Option<u64>),
}

/// The paired devices, this device's identity and every running connection. Cheap to clone
/// (one shared state); the connection layer, the sharing and the application hold clones.
#[derive(Clone)]
pub struct Registry {
    inner: Arc<Mutex<Inner>>,
}

fn now_unix() -> u64 {
    crate::clock::now_secs()
}

fn who(device: &Device) -> Who {
    Who {
        name: device.name.clone(),
        fingerprint: device.fingerprint(),
    }
}

impl Inner {
    fn save(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match book::save(&path, &self.book) {
            Ok(Some(notice)) => self.notices.push(notice),
            Ok(None) => {}
            Err(error) => self.notices.push(error),
        }
    }

    fn next_id(&mut self) -> ConnectionId {
        self.next_id += 1;
        ConnectionId(self.next_id)
    }

    /// The grant of `device` as it counts now (policy, block, end); `None`: not let in.
    fn effective(&self, device: &Device, now: u64) -> Option<Grant> {
        if device.blocked {
            return None;
        }
        let grant = self.rules.clamp(&device.grant, device.granted)?;
        let rights = grant.effective(now);
        (!rights.is_empty()).then_some(Grant { rights, ..grant })
    }

    /// Brings every running connection in line with its device; what the controls must do.
    fn reconcile(&mut self, now: u64) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut ended = Vec::new();
        let mut keep = Vec::new();
        let mut end = |live: &Live, why: Ending, actions: &mut Vec<Action>| {
            ended.push(Event::Ended {
                who: Who {
                    name: live.connection.name.clone(),
                    fingerprint: live.connection.fingerprint,
                },
                side: live.side,
                why: why.text(),
            });
            actions.push(Action::End(live.connection.id, why));
        };
        for mut live in std::mem::take(&mut self.live) {
            let fingerprint = live.connection.fingerprint;
            if live.side == Side::Outgoing {
                // Its rights are the other device's to give; a block or removal here ends it.
                match self.book.find(&fingerprint) {
                    None => end(&live, Ending::Removed, &mut actions),
                    Some(device) if device.blocked => end(&live, Ending::Blocked, &mut actions),
                    Some(_) => keep.push(live),
                }
                continue;
            }
            let Some(device) = self.book.find(&fingerprint) else {
                end(&live, Ending::Removed, &mut actions);
                continue;
            };
            let why = if device.blocked {
                Some(Ending::Blocked)
            } else if self.rules.clamp(&device.grant, device.granted).is_none() {
                Some(Ending::Policy)
            } else {
                None
            };
            let grant = self.effective(device, now);
            let rights = grant.map_or(Rights::NONE, |grant| {
                grant.rights.intersection(live.connection.rights)
            });
            let level_up = grant.is_some_and(|grant| {
                grant.level.needs_confirmation() && !live.connection.level.needs_confirmation()
            });
            if let Some(why) = why {
                end(&live, why, &mut actions);
                continue;
            }
            if rights.is_empty() || level_up {
                // Nothing left, or the device now needs a confirmation it never had.
                end(&live, Ending::Expired, &mut actions);
                continue;
            }
            let expires_at = grant.and_then(|grant| grant.expires_at);
            if rights != live.connection.rights || expires_at != live.connection.expires_at {
                live.connection.rights = rights;
                live.connection.expires_at = expires_at;
                live.connection.level = grant.map_or(live.connection.level, |grant| grant.level);
                actions.push(Action::Rights(live.connection.id, rights, expires_at));
            }
            keep.push(live);
        }
        self.live = keep;
        for ended in &ended {
            self.log.record(ended);
        }
        // Questions about devices that are no longer let in are answered with no.
        let mut pending = Vec::new();
        for waiting in std::mem::take(&mut self.pending) {
            let still = self
                .book
                .find(&waiting.question.fingerprint)
                .and_then(|device| self.effective(device, now))
                .is_some();
            if still && waiting.asked.elapsed() < CONFIRM_TIMEOUT {
                pending.push(waiting);
            } else {
                let _ = waiting.answer.send(None);
            }
        }
        self.pending = pending;
        actions
    }
}

impl Registry {
    /// The devices of `path` (`None`: nothing is read or written, as in tests) with their
    /// secrets in `vault`, under `rules`, logging into `log_folder`. Problems reading the file
    /// go into `notices`. The secrets are not read yet: see [`Registry::unlock`].
    pub fn open(
        path: Option<PathBuf>,
        vault: Arc<dyn Vault>,
        rules: DeviceRules,
        log_folder: Option<PathBuf>,
        notices: &mut Vec<String>,
    ) -> Registry {
        let mut book = Book::default();
        if let Some(path) = &path {
            match book::load(path) {
                Ok(parsed) => {
                    if parsed.dropped > 0 {
                        notices.push(crate::i18n::count_text(
                            parsed.dropped,
                            "devices.toml: 1 device or line could not be read and is ignored.",
                            "devices.toml: {count} devices or lines could not be read and are ignored.",
                        ));
                    }
                    book = parsed.book;
                }
                Err(error) => notices.push(error),
            }
        }
        Registry {
            inner: Arc::new(Mutex::new(Inner {
                book,
                path,
                vault,
                identity: None,
                secrets: HashMap::new(),
                locked: None,
                brake: Brake::default(),
                rules,
                live: Vec::new(),
                reserved: Vec::new(),
                pending: Vec::new(),
                controls: Vec::new(),
                log: evidence::Log::new(log_folder),
                next_id: 0,
                notices: Vec::new(),
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic elsewhere must not take the remote access down with it.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn run(&self, actions: Vec<Action>) {
        if actions.is_empty() {
            return;
        }
        let controls = self.lock().controls.clone();
        for action in actions {
            for control in &controls {
                match action {
                    Action::End(id, why) => control.end(id, why),
                    Action::Rights(id, rights, end) => control.rights_changed(id, rights, end),
                }
            }
        }
    }

    /// Registers what is told about changed and ended connections.
    pub fn add_control(&self, control: Arc<dyn ConnectionControl>) {
        self.lock().controls.push(control);
    }

    /// Takes a control of [`Registry::add_control`] out again (its connection layer stopped).
    pub fn remove_control(&self, control: &Arc<dyn ConnectionControl>) {
        self.lock()
            .controls
            .retain(|c| !std::ptr::addr_eq(Arc::as_ptr(c), Arc::as_ptr(control)));
    }

    /// Tests: the keys are no longer in memory (as right after the start).
    #[cfg(test)]
    pub fn forget_keys(&self) {
        self.lock().identity = None;
    }

    /// How many controls are registered (tests: none is left behind).
    #[cfg(test)]
    pub fn controls(&self) -> usize {
        self.lock().controls.len()
    }

    /// Reads this device's identity and the pair secrets from the keyring (a background
    /// thread: D-Bus). `ask`: the keyring may ask to be unlocked (after a click).
    pub fn unlock(&self, ask: bool) -> Result<(), String> {
        let (vault, public, devices) = {
            let inner = self.lock();
            let devices: Vec<(Fingerprint, String)> = inner
                .book
                .devices
                .iter()
                .map(|device| (device.fingerprint(), device.name.clone()))
                .collect();
            (inner.vault.clone(), inner.book.identity.clone(), devices)
        };
        let result = (|| -> Result<Keys, SecretError> {
            let identity = match (&public, vault.identity(ask)?) {
                (Some(public), Some(secret)) => {
                    DeviceIdentity::from_parts(&secret, public.clone()).ok()
                }
                _ => None,
            };
            let mut secrets = HashMap::new();
            for (fingerprint, _) in &devices {
                if let Some(secret) = vault.pair_secret(fingerprint, ask)? {
                    secrets.insert(fingerprint.0, secret);
                }
            }
            Ok((identity, secrets))
        })();
        let mut inner = self.lock();
        match result {
            Ok((identity, secrets)) => {
                inner.identity = identity.map(Arc::new);
                inner.secrets = secrets;
                inner.locked = None;
                Ok(())
            }
            Err(error) => {
                let text = keys::message(&error);
                inner.locked = Some(text.clone());
                Err(text)
            }
        }
    }

    /// Why the keys are not available (`None`: they are, or there are none yet).
    pub fn locked(&self) -> Option<String> {
        self.lock().locked.clone()
    }

    /// The new policy rules (the policy is read once at start; tests change it).
    pub fn set_rules(&self, rules: DeviceRules) {
        let actions = {
            let mut inner = self.lock();
            inner.rules = rules;
            inner.reconcile(now_unix())
        };
        self.run(actions);
    }

    pub fn rules(&self) -> DeviceRules {
        self.lock().rules.clone()
    }

    /// The recording folder changed.
    pub fn set_log_folder(&self, folder: Option<PathBuf>) {
        self.lock().log.set_folder(folder);
    }

    /// Writes an event into the evidence log (also for the connection layer and the sharing:
    /// outgoing connections, decisions received, shares).
    pub fn record(&self, event: &Event) {
        self.lock().log.record(event);
    }

    /// The events written in this run (tests).
    #[cfg(test)]
    pub fn written(&self) -> Vec<String> {
        self.lock().log.written.clone()
    }

    /// Problems for the user since the last call.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().notices)
    }

    // -------------------------------------------------------------------------------------
    // This device
    // -------------------------------------------------------------------------------------

    /// This device's identity, once created and read from the keyring.
    pub fn identity(&self) -> Option<Arc<DeviceIdentity>> {
        self.lock().identity.clone()
    }

    /// This device's fingerprint (also while the keyring is locked).
    pub fn fingerprint(&self) -> Option<Fingerprint> {
        self.lock()
            .book
            .identity
            .as_ref()
            .map(PublicIdentity::fingerprint)
    }

    /// This device's name for peers (empty: none set).
    pub fn name(&self) -> String {
        self.lock().book.name.clone()
    }

    pub fn set_name(&self, name: &str) {
        let mut inner = self.lock();
        let name = if name.trim().is_empty() {
            String::new()
        } else {
            book::fit_name(name)
        };
        if inner.book.name != name {
            inner.book.name = name;
            inner.save();
        }
    }

    /// Stores a new identity (made by `DeviceIdentity::generate` on a background thread):
    /// secrets into the keyring, the public part into the file.
    pub fn install_identity(&self, identity: DeviceIdentity) -> Result<(), String> {
        let vault = self.lock().vault.clone();
        vault
            .set_identity(&identity.secret_bytes())
            .map_err(|error| keys::message(&error))?;
        let mut inner = self.lock();
        let first = inner.book.identity.is_none();
        inner.book.identity = Some(identity.public().clone());
        inner.identity = Some(Arc::new(identity));
        inner.save();
        inner.log.record(if first {
            &Event::IdentityCreated
        } else {
            &Event::DeviceKeyRotated
        });
        Ok(())
    }

    /// Renews the device key; the root key signs the new one (slow: a background thread).
    /// Peers learn the new chain with the next handshake; the fingerprint stays.
    pub fn rotate_device_key(&self) -> Result<(), String> {
        let current = self.identity().ok_or_else(|| {
            crate::i18n::tr("The keys of this device are not available.").to_owned()
        })?;
        let failed = |_| crate::i18n::tr("The device key could not be renewed.").to_owned();
        let mut renewed =
            DeviceIdentity::from_parts(&current.secret_bytes(), current.public().clone())
                .map_err(failed)?;
        renewed.rotate_device_key(now_unix()).map_err(failed)?;
        self.install_identity(renewed)
    }

    // -------------------------------------------------------------------------------------
    // Paired devices
    // -------------------------------------------------------------------------------------

    /// The devices for the management page.
    pub fn list(&self) -> Vec<Listed> {
        let inner = self.lock();
        let now = now_unix();
        inner
            .book
            .devices
            .iter()
            .map(|device| {
                let fingerprint = device.fingerprint();
                Listed {
                    name: device.name.clone(),
                    fingerprint,
                    grant: device.grant,
                    allowed_level: inner.rules.level(device.grant.level),
                    blocked: device.blocked,
                    // As the policy lets the grant count (a guest's longest time).
                    expired: inner
                        .rules
                        .clamp(&device.grant, device.granted)
                        .unwrap_or(device.grant)
                        .effective(now)
                        .is_empty(),
                    last_contact: device.last_contact,
                    connections: inner
                        .live
                        .iter()
                        .filter(|live| live.connection.fingerprint.ct_eq(&fingerprint))
                        .count(),
                }
            })
            .collect()
    }

    /// Stores a pairing the users confirmed (the SAS matched): the pair secret into the
    /// keyring, the device into the file.
    pub fn store_pairing(
        &self,
        record: &PairingRecord,
        name: &str,
        grant: Grant,
    ) -> Result<(), String> {
        let name = book::fit_name(name);
        let fingerprint = record.peer.fingerprint();
        let (vault, allowed) = {
            let inner = self.lock();
            (inner.vault.clone(), inner.rules.allows(grant.level))
        };
        if !allowed {
            return Err(
                crate::i18n::tr("The system policy does not allow this trust level.").to_owned(),
            );
        }
        vault
            .set_pair_secret(&fingerprint, &name, &record.secret)
            .map_err(|error| keys::message(&error))?;
        let actions = {
            let mut inner = self.lock();
            if inner.book.find(&fingerprint).is_none()
                && inner.book.devices.len() >= book::MAX_DEVICES
            {
                return Err(crate::i18n::tr("Too many paired devices.").to_owned());
            }
            let now = now_unix();
            let device = Device {
                name,
                grant: Grant {
                    level: grant.level,
                    rights: grant.rights.intersection(grant.level.max_rights()),
                    expires_at: grant.expires_at,
                },
                blocked: false,
                paired: now,
                granted: now,
                last_contact: None,
                last_handshake: 0,
                identity: record.peer.clone(),
            };
            inner.log.record(&Event::Paired {
                who: who(&device),
                level: device.grant.level,
            });
            // Paired again (a new pair secret): the old record goes, with its connections.
            inner
                .book
                .devices
                .retain(|known| !known.fingerprint().ct_eq(&fingerprint));
            let actions = inner.reconcile(now);
            inner.book.devices.push(device);
            inner.secrets.insert(fingerprint.0, record.secret.clone());
            inner.save();
            actions
        };
        self.run(actions);
        Ok(())
    }

    /// Notes a pairing that was not stored (the digits differed, or the user cancelled).
    pub fn pairing_aborted(&self, why: &'static str) {
        self.record(&Event::PairingAborted { why });
    }

    fn change(&self, fingerprint: &Fingerprint, edit: impl FnOnce(&mut Device) -> Option<Event>) {
        let actions = {
            let mut inner = self.lock();
            let Some(device) = inner.book.find_mut(fingerprint) else {
                return;
            };
            let event = edit(device);
            if let Some(event) = event {
                inner.log.record(&event);
            }
            inner.save();
            inner.reconcile(now_unix())
        };
        self.run(actions);
    }

    /// Sets level, rights and end of a device; running connections follow at once (rights are
    /// only ever narrowed for them; a level that now needs a confirmation ends them).
    pub fn set_grant(&self, fingerprint: &Fingerprint, grant: Grant) -> Result<(), String> {
        if !self.rules().allows(grant.level) {
            return Err(
                crate::i18n::tr("The system policy does not allow this trust level.").to_owned(),
            );
        }
        self.change(fingerprint, |device| {
            let grant = Grant {
                rights: grant.rights.intersection(grant.level.max_rights()),
                ..grant
            };
            if device.grant == grant {
                return None;
            }
            device.grant = grant;
            device.granted = now_unix();
            Some(Event::RightsChanged {
                who: who(device),
                side: Side::Incoming,
                level: grant.level,
                rights: grant.rights,
                expires_at: grant.expires_at,
            })
        });
        Ok(())
    }

    /// Blocks or unblocks a device. Blocking takes effect at once, also on its running
    /// connections and waiting questions.
    pub fn set_blocked(&self, fingerprint: &Fingerprint, blocked: bool) {
        self.change(fingerprint, |device| {
            if device.blocked == blocked {
                return None;
            }
            device.blocked = blocked;
            let who = who(device);
            Some(if blocked {
                Event::Blocked { who }
            } else {
                Event::Unblocked { who }
            })
        });
    }

    /// Removes a device and its pair secret; its connections end.
    pub fn remove(&self, fingerprint: &Fingerprint) -> Result<(), String> {
        let actions = {
            let mut inner = self.lock();
            let Some(device) = inner.book.find(fingerprint) else {
                return Ok(());
            };
            let event = Event::Removed { who: who(device) };
            inner.log.record(&event);
            inner
                .book
                .devices
                .retain(|known| !known.fingerprint().ct_eq(fingerprint));
            inner.secrets.remove(&fingerprint.0);
            inner.save();
            inner.reconcile(now_unix())
        };
        self.run(actions);
        let vault = self.lock().vault.clone();
        vault
            .delete_pair_secret(fingerprint)
            .map_err(|error| keys::message(&error))
    }

    // -------------------------------------------------------------------------------------
    // Running connections
    // -------------------------------------------------------------------------------------

    /// The rights of a running connection now: empty once it ended, its device was blocked or
    /// removed, or its time is up. Ask for every frame that acts.
    pub fn rights(&self, id: ConnectionId) -> Rights {
        let inner = self.lock();
        let now = now_unix();
        inner
            .live
            .iter()
            .find(|live| live.connection.id == id)
            .map_or(Rights::NONE, |live| {
                if live.side == Side::Outgoing {
                    return Rights::NONE;
                }
                inner
                    .book
                    .find(&live.connection.fingerprint)
                    .and_then(|device| inner.effective(device, now))
                    .map_or(Rights::NONE, |grant| {
                        grant.rights.intersection(live.connection.rights)
                    })
            })
    }

    /// Whether the connection may use `right` in a session; `shared`: the session is shared
    /// with it (live sharing). Trusted devices and guests reach only shared sessions; an own
    /// device reaches other existing sessions only with the right to do so.
    pub fn allows(&self, id: ConnectionId, right: Rights, shared: bool) -> bool {
        let rights = self.rights(id);
        if !rights.contains(right) || right.is_empty() {
            return false;
        }
        let level = self
            .lock()
            .live
            .iter()
            .find(|live| live.connection.id == id)
            .map(|live| live.connection.level);
        match level {
            Some(TrustLevel::Own) => {
                shared
                    || !(right.contains(Rights::VIEW) || right.contains(Rights::TYPE))
                    || rights.contains(Rights::EXISTING_SESSIONS)
            }
            Some(_) => shared,
            None => false,
        }
    }

    /// Whether the device on connection `id` may use `right` in a pane this device shares with
    /// it (live sharing): this device's current grant for it decides – blocked, removed,
    /// expired or not let in by the policy is no – whichever side opened the connection; an
    /// incoming connection is also held to the rights it was let in with. Ask for every frame.
    pub fn sharing_allows(&self, id: ConnectionId, peer: &Fingerprint, right: Rights) -> bool {
        if right.is_empty() {
            return false;
        }
        let inner = self.lock();
        let live = inner
            .live
            .iter()
            .find(|live| live.connection.id == id && live.connection.fingerprint.ct_eq(peer));
        // An outgoing connection being made counts as outgoing: what is sent waits for it.
        let reserved = inner
            .reserved
            .iter()
            .any(|(r, p)| *r == id && p.ct_eq(peer));
        if live.is_none() && !reserved {
            return false;
        }
        let granted = inner
            .book
            .find(peer)
            .and_then(|device| inner.effective(device, now_unix()))
            .is_some_and(|grant| grant.rights.contains(right));
        granted
            && live.is_none_or(|live| {
                live.side == Side::Outgoing || live.connection.rights.contains(right)
            })
    }

    /// The running connections (status display, emergency stop).
    pub fn connections(&self) -> Vec<Connection> {
        self.lock()
            .live
            .iter()
            .map(|live| live.connection.clone())
            .collect()
    }

    /// The connection layer saw a connection close (the peer ended it, the network went).
    pub fn closed(&self, id: ConnectionId, why: &'static str) {
        let mut inner = self.lock();
        if let Some(index) = inner.live.iter().position(|live| live.connection.id == id) {
            let live = inner.live.remove(index);
            let event = Event::Ended {
                who: Who {
                    name: live.connection.name.clone(),
                    fingerprint: live.connection.fingerprint,
                },
                side: live.side,
                why,
            };
            inner.log.record(&event);
        }
    }

    /// Ends one connection, or all with `None` (the emergency stop).
    pub fn end(&self, id: Option<ConnectionId>) {
        let actions: Vec<Action> = {
            let mut inner = self.lock();
            let (gone, keep): (Vec<Live>, Vec<Live>) = std::mem::take(&mut inner.live)
                .into_iter()
                .partition(|live| id.is_none_or(|id| live.connection.id == id));
            inner.live = keep;
            inner
                .reserved
                .retain(|(r, _)| id.is_some_and(|id| id != *r));
            if id.is_none() {
                for waiting in std::mem::take(&mut inner.pending) {
                    let _ = waiting.answer.send(None);
                }
            }
            gone.iter()
                .map(|live| {
                    inner.log.record(&Event::Ended {
                        who: Who {
                            name: live.connection.name.clone(),
                            fingerprint: live.connection.fingerprint,
                        },
                        side: live.side,
                        why: Ending::Stopped.text(),
                    });
                    Action::End(live.connection.id, Ending::Stopped)
                })
                .collect()
        };
        self.run(actions);
    }

    /// Ends what ran out of time and refuses questions nobody answered (the application's
    /// timer, about once a second).
    pub fn sweep(&self) {
        let actions = self.lock().reconcile(now_unix());
        self.run(actions);
    }

    /// Whether the timer is needed: connections run or questions wait.
    pub fn busy(&self) -> bool {
        let inner = self.lock();
        !inner.live.is_empty() || !inner.pending.is_empty()
    }

    // -------------------------------------------------------------------------------------
    // Confirmation by the user
    // -------------------------------------------------------------------------------------

    /// The questions waiting for the user, oldest first.
    pub fn questions(&self) -> Vec<Question> {
        self.lock()
            .pending
            .iter()
            .map(|waiting| waiting.question.clone())
            .collect()
    }

    /// The user's answer: `Some(rights)` lets the device in with these rights (at most what it
    /// asked for), `None` refuses.
    pub fn answer(&self, id: ConnectionId, rights: Option<Rights>) {
        let mut inner = self.lock();
        let Some(index) = inner
            .pending
            .iter()
            .position(|waiting| waiting.question.id == id)
        else {
            return;
        };
        let waiting = inner.pending.remove(index);
        let question = waiting.question;
        let who = Who {
            name: question.name.clone(),
            fingerprint: question.fingerprint,
        };
        let rights = rights.map_or(Rights::NONE, |rights| rights.intersection(question.rights));
        if rights.is_empty() {
            inner.log.record(&Event::Refused {
                who,
                side: Side::Incoming,
                why: "declined by the user",
            });
            let _ = waiting.answer.send(None);
            return;
        }
        let connection = Connection {
            id,
            fingerprint: question.fingerprint,
            name: question.name,
            level: question.level,
            rights,
            expires_at: question.expires_at,
        };
        inner.log.record(&Event::Granted {
            who,
            side: Side::Incoming,
            rights,
            expires_at: connection.expires_at,
            confirmed: true,
        });
        inner.live.push(Live {
            connection: connection.clone(),
            side: Side::Incoming,
        });
        if waiting.answer.send(Some(connection)).is_err() {
            // The connection gave up waiting meanwhile.
            inner.live.retain(|live| live.connection.id != id);
        }
    }

    // -------------------------------------------------------------------------------------
    // Outgoing connections (this device is the initiator)
    // -------------------------------------------------------------------------------------

    /// What `Initiator::start` needs to reach a paired device: its pinned identity and the
    /// pair secret. `None` for unknown or blocked devices, or while the keyring is locked.
    pub fn peer(&self, fingerprint: &Fingerprint) -> Option<KnownPeer> {
        let inner = self.lock();
        let device = inner
            .book
            .find(fingerprint)
            .filter(|device| !device.blocked)?;
        Some(KnownPeer {
            identity: device.identity.clone(),
            secret: inner.secrets.get(&fingerprint.0)?.clone(),
            last_timestamp: 0,
        })
    }

    /// An id for an outgoing connection to `peer` that is still being made (the sharing
    /// addresses it before it is up); hand it to [`Registry::outgoing_as`], or give it back
    /// with [`Registry::release`]. Ending it ([`Registry::end`], the emergency stop) makes
    /// the connection fail when it comes up.
    pub fn reserve_id(&self, peer: &Fingerprint) -> ConnectionId {
        let mut inner = self.lock();
        let id = inner.next_id();
        inner.reserved.push((id, *peer));
        id
    }

    /// The outgoing connection under a reserved id will not be made.
    pub fn release(&self, id: ConnectionId) {
        self.lock().reserved.retain(|(r, _)| *r != id);
    }

    /// An outgoing connection was established and the other device decided: logged, and
    /// a rotated identity of the target pinned. Returns its id (for [`Registry::closed`]).
    pub fn outgoing(
        &self,
        target: &PublicIdentity,
        route: &str,
        granted: Rights,
        expires_at: Option<u64>,
    ) -> Option<ConnectionId> {
        self.outgoing_as(None, target, route, granted, expires_at)
    }

    /// [`Registry::outgoing`] under an id from [`Registry::reserve_id`] (`None`: a new one).
    pub fn outgoing_as(
        &self,
        reserved: Option<ConnectionId>,
        target: &PublicIdentity,
        route: &str,
        granted: Rights,
        expires_at: Option<u64>,
    ) -> Option<ConnectionId> {
        let mut inner = self.lock();
        let fingerprint = target.fingerprint();
        if let Some(id) = reserved {
            // Ended or given back while it was being made: it is not let up.
            let at = inner
                .reserved
                .iter()
                .position(|(r, peer)| *r == id && peer.ct_eq(&fingerprint))?;
            inner.reserved.remove(at);
        }
        let device = inner
            .book
            .find_mut(&fingerprint)
            .filter(|device| !device.blocked)?;
        if device.identity.check_update(target).ok()? {
            device.identity = target.clone();
        }
        device.last_contact = Some(now_unix());
        let who = who(device);
        let name = device.name.clone();
        let level = device.grant.level;
        inner.save();
        inner.log.record(&Event::Connected {
            who: who.clone(),
            side: Side::Outgoing,
            route: route.to_owned(),
        });
        inner.log.record(&if granted.is_empty() {
            Event::Refused {
                who,
                side: Side::Outgoing,
                why: "refused by the other device",
            }
        } else {
            Event::Granted {
                who,
                side: Side::Outgoing,
                rights: granted,
                expires_at,
                confirmed: false,
            }
        });
        if granted.is_empty() {
            return None;
        }
        let id = reserved.unwrap_or_else(|| inner.next_id());
        inner.live.push(Live {
            connection: Connection {
                id,
                fingerprint,
                name,
                level,
                rights: granted,
                expires_at,
            },
            side: Side::Outgoing,
        });
        Some(id)
    }

    /// The other device changed the rights of an outgoing connection (`RightsChanged`).
    pub fn outgoing_changed(&self, id: ConnectionId, rights: Rights, expires_at: Option<u64>) {
        let mut inner = self.lock();
        let Some(live) = inner.live.iter_mut().find(|live| live.connection.id == id) else {
            return;
        };
        live.connection.rights = rights;
        live.connection.expires_at = expires_at;
        let event = Event::RightsChanged {
            who: Who {
                name: live.connection.name.clone(),
                fingerprint: live.connection.fingerprint,
            },
            side: Side::Outgoing,
            level: live.connection.level,
            rights,
            expires_at,
        };
        inner.log.record(&event);
    }
}

impl AccessGate for Registry {
    fn may_try(&self, source: &[u8]) -> bool {
        self.lock().brake.allowed(source, Instant::now())
    }

    fn lookup(&self, fingerprint: &Fingerprint) -> Option<KnownPeer> {
        let inner = self.lock();
        let device = inner.book.find(fingerprint)?;
        inner.effective(device, now_unix())?;
        Some(KnownPeer {
            identity: device.identity.clone(),
            secret: inner.secrets.get(&fingerprint.0)?.clone(),
            last_timestamp: device.last_handshake,
        })
    }

    fn seen(&self, fingerprint: &Fingerprint, timestamp: u64) -> bool {
        // A timestamp far ahead of this clock (a peer's clock set to the future once) would
        // lock that device out until then: more than an hour ahead is refused, not stored.
        let limit = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64)
            .saturating_add(3_600_000_000_000);
        if timestamp > limit {
            return false;
        }
        let mut inner = self.lock();
        match inner.book.find_mut(fingerprint) {
            Some(device) if timestamp > device.last_handshake => {
                device.last_handshake = timestamp;
            }
            _ => return false,
        }
        inner.save();
        true
    }

    fn failed(&self, source: &[u8]) {
        self.lock().brake.failed(source, Instant::now());
    }

    fn admit(&self, source: &[u8], admitted: Admitted) -> Admission {
        let now = now_unix();
        let mut inner = self.lock();
        let fingerprint = admitted.peer.fingerprint();
        let Some(device) = inner.book.find(&fingerprint) else {
            inner.brake.failed(source, Instant::now());
            return Admission::Refused;
        };
        // Rollback, and a newer handshake of the same device accepted meanwhile, once more under
        // the lock (`seen` stored this handshake's timestamp already).
        let rotated = match device.identity.check_update(&admitted.peer) {
            Ok(rotated) if admitted.timestamp >= device.last_handshake => rotated,
            _ => {
                inner.brake.failed(source, Instant::now());
                return Admission::Refused;
            }
        };
        let grant = inner.effective(device, now);
        inner.brake.succeeded(source);
        let id = inner.next_id();
        if let Some(device) = inner.book.find_mut(&fingerprint) {
            device.last_handshake = admitted.timestamp;
            device.last_contact = Some(now);
            if rotated {
                device.identity = admitted.peer.clone();
            }
        }
        inner.save();
        let Some(device) = inner.book.find(&fingerprint) else {
            return Admission::Refused;
        };
        let who = who(device);
        let name = device.name.clone();
        inner.log.record(&Event::Connected {
            who: who.clone(),
            side: Side::Incoming,
            route: admitted.route.clone(),
        });
        let Some(grant) = grant else {
            inner.log.record(&Event::Refused {
                who,
                side: Side::Incoming,
                why: "not allowed",
            });
            return Admission::Refused;
        };
        let rights = grant.rights.intersection(admitted.requested);
        if rights.is_empty() {
            inner.log.record(&Event::Refused {
                who,
                side: Side::Incoming,
                why: "asked for nothing it may have",
            });
            return Admission::Refused;
        }
        if !grant.level.needs_confirmation() {
            let connection = Connection {
                id,
                fingerprint,
                name,
                level: grant.level,
                rights,
                expires_at: grant.expires_at,
            };
            inner.log.record(&Event::Granted {
                who,
                side: Side::Incoming,
                rights,
                expires_at: grant.expires_at,
                confirmed: false,
            });
            inner.live.push(Live {
                connection: connection.clone(),
                side: Side::Incoming,
            });
            return Admission::Granted(connection);
        }
        if inner.pending.len() >= MAX_PENDING
            || inner
                .pending
                .iter()
                .any(|waiting| waiting.question.fingerprint.ct_eq(&fingerprint))
        {
            inner.log.record(&Event::Refused {
                who,
                side: Side::Incoming,
                why: "too many questions waiting",
            });
            return Admission::Refused;
        }
        let (answer, receiver) = mpsc::channel();
        inner.pending.push(Pending {
            question: Question {
                id,
                name,
                fingerprint,
                level: grant.level,
                rights,
                expires_at: grant.expires_at,
                route: admitted.route,
            },
            asked: Instant::now(),
            answer,
        });
        Admission::Ask(Ticket {
            id,
            answer: receiver,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::devices::keys::MemoryVault;

    /// Records what the controls were told.
    #[derive(Default)]
    pub(crate) struct Spy(pub Mutex<Vec<String>>);

    impl ConnectionControl for Spy {
        fn end(&self, id: ConnectionId, why: Ending) {
            self.0.lock().unwrap().push(format!("end {} {why:?}", id.0));
        }
        fn rights_changed(&self, id: ConnectionId, rights: Rights, _: Option<u64>) {
            self.0
                .lock()
                .unwrap()
                .push(format!("rights {} {}", id.0, rights.bits()));
        }
    }

    pub(crate) fn registry() -> Registry {
        Registry::open(
            None,
            Arc::new(MemoryVault::default()),
            DeviceRules::unrestricted(),
            None,
            &mut Vec::new(),
        )
    }

    pub(crate) fn pair(registry: &Registry, index: usize, level: TrustLevel) -> Fingerprint {
        let peer = identities()[index].public().clone();
        let record = PairingRecord {
            peer: peer.clone(),
            secret: PairSecret::from_bytes(&[index as u8; 32]),
            sas: sas(),
        };
        let expires_at = (level == TrustLevel::Guest).then(|| now_unix() + 3600);
        registry
            .store_pairing(
                &record,
                &format!("Device {index}"),
                Grant {
                    level,
                    rights: level.max_rights(),
                    expires_at,
                },
            )
            .unwrap();
        peer.fingerprint()
    }

    fn sas() -> patina_link::Sas {
        // A real pairing gives one; the tests only need any value.
        let invite = patina_link::PairingInvite::new_short().unwrap();
        let ids = identities();
        let responder = patina_link::PairingResponder::new(invite.clone());
        let (initiator, p1) = patina_link::PairingInitiator::start(invite).unwrap();
        let (_, p2) = responder.accept(&ids[0], &p1).unwrap();
        initiator.read_response(&ids[1], &p2).unwrap().record.sas
    }

    fn admitted(index: usize, timestamp: u64, requested: Rights) -> Admitted {
        Admitted {
            peer: identities()[index].public().clone(),
            timestamp,
            requested,
            route: "relay test".into(),
        }
    }

    #[test]
    fn unknown_devices_are_not_found_and_feed_the_brake() {
        let registry = registry();
        let stranger = identities()[2].fingerprint();
        assert!(registry.lookup(&stranger).is_none());
        // An admit for a stranger (cannot happen after a failed lookup) is refused, no question.
        assert!(matches!(
            registry.admit(b"src", admitted(2, 1, Rights::VIEW)),
            Admission::Refused
        ));
        assert!(registry.questions().is_empty());
        for _ in 0..crate::remote::devices::brake::FREE_TRIES {
            registry.failed(b"src");
        }
        assert!(!registry.may_try(b"src"));
        assert!(registry.may_try(b"other"));
        assert!(registry
            .written()
            .iter()
            .all(|line| !line.contains("Device 2")));
    }

    #[test]
    fn levels_decide_confirmation_and_rights() {
        let registry = registry();
        let own = pair(&registry, 1, TrustLevel::Own);
        let trusted = pair(&registry, 2, TrustLevel::Trusted);
        assert!(registry.lookup(&own).is_some() && registry.lookup(&trusted).is_some());
        // Own: in at once, with what it asked for within its rights.
        let Admission::Granted(connection) =
            registry.admit(b"a", admitted(1, 10, Rights::VIEW.union(Rights::FILES)))
        else {
            panic!("an own device needs no confirmation");
        };
        assert_eq!(connection.rights, Rights::VIEW.union(Rights::FILES));
        assert!(registry.allows(connection.id, Rights::FILES, false));
        assert!(
            !registry.allows(connection.id, Rights::TYPE, true),
            "not asked for"
        );
        // A replayed message 1 is refused when it is accepted, before any answer; a newer one
        // is stored, and a handshake older than it is no longer let in.
        assert!(!registry.seen(&own, 10));
        assert!(registry.seen(&own, 11));
        // A timestamp more than an hour ahead of this clock is never stored (no lockout).
        assert!(!registry.seen(&own, u64::MAX));
        assert!(registry.seen(&own, 12));
        assert!(matches!(
            registry.admit(b"a", admitted(1, 10, Rights::VIEW)),
            Admission::Refused
        ));
        // Trusted: asks; the answer decides, at most view and type, only in shared sessions.
        let Admission::Ask(ticket) = registry.admit(b"b", admitted(2, 5, Rights::ALL)) else {
            panic!("a trusted device is confirmed");
        };
        assert_eq!(ticket.try_answer(), None);
        let question = registry.questions().pop().unwrap();
        assert_eq!(question.rights, Rights::VIEW.union(Rights::TYPE));
        registry.answer(question.id, Some(Rights::VIEW));
        let connection = ticket.wait(Duration::from_secs(1)).unwrap();
        assert_eq!(connection.rights, Rights::VIEW);
        assert!(registry.allows(connection.id, Rights::VIEW, true));
        assert!(!registry.allows(connection.id, Rights::VIEW, false));
        assert!(!registry.allows(connection.id, Rights::TYPE, true));
        // Declined: refused.
        let Admission::Ask(ticket) = registry.admit(b"b", admitted(2, 6, Rights::VIEW)) else {
            panic!("asks again");
        };
        registry.answer(ticket.id, None);
        assert_eq!(ticket.wait(Duration::from_secs(1)), None);
        let log = registry.written().join("\n");
        assert!(log.contains("declined by the user"), "{log}");
        assert!(log.contains("(confirmed by the user)"));
    }

    #[test]
    fn rights_narrow_and_blocking_ends_running_connections_at_once() {
        let registry = registry();
        let spy = Arc::new(Spy::default());
        registry.add_control(spy.clone());
        let own = pair(&registry, 1, TrustLevel::Own);
        let Admission::Granted(connection) = registry.admit(b"a", admitted(1, 1, Rights::ALL))
        else {
            panic!("own");
        };
        assert_eq!(registry.rights(connection.id), Rights::ALL);
        registry
            .set_grant(
                &own,
                Grant {
                    level: TrustLevel::Own,
                    rights: Rights::VIEW,
                    expires_at: None,
                },
            )
            .unwrap();
        assert_eq!(registry.rights(connection.id), Rights::VIEW);
        assert_eq!(spy.0.lock().unwrap().last().unwrap(), "rights 1 1");
        // Widening the device does not widen a running connection.
        registry
            .set_grant(
                &own,
                Grant {
                    level: TrustLevel::Own,
                    rights: Rights::ALL,
                    expires_at: None,
                },
            )
            .unwrap();
        assert_eq!(registry.rights(connection.id), Rights::VIEW);
        // Blocked: no rights from this moment on, the connection is ended, no lookup.
        registry.set_blocked(&own, true);
        assert_eq!(registry.rights(connection.id), Rights::NONE);
        assert_eq!(spy.0.lock().unwrap().last().unwrap(), "end 1 Blocked");
        assert!(registry.lookup(&own).is_none());
        assert!(registry.connections().is_empty());
        registry.set_blocked(&own, false);
        assert!(registry.lookup(&own).is_some());
        // Lowering an own device to trusted ends its unconfirmed connection.
        let Admission::Granted(connection) = registry.admit(b"a", admitted(1, 2, Rights::VIEW))
        else {
            panic!("own");
        };
        registry
            .set_grant(
                &own,
                Grant {
                    level: TrustLevel::Trusted,
                    rights: Rights::VIEW,
                    expires_at: None,
                },
            )
            .unwrap();
        assert_eq!(registry.rights(connection.id), Rights::NONE);
        // Removed: gone, with its secret.
        registry.remove(&own).unwrap();
        assert!(registry.lookup(&own).is_none() && registry.peer(&own).is_none());
        let log = registry.written().join("\n");
        assert!(log.contains("blocked") && log.contains("unblocked") && log.contains("removed"));
        assert!(log.contains("rights of “Device 1”"), "{log}");
    }

    #[test]
    fn a_guest_past_the_policys_longest_time_is_listed_as_expired() {
        let registry = registry();
        let guest = pair(&registry, 2, TrustLevel::Guest);
        // Granted two hours ago for three hours; the policy allows guests one hour at most.
        registry.lock().book.devices[0].granted = now_unix() - 7200;
        registry.set_rules(DeviceRules {
            max_level: Some(TrustLevel::Own),
            max_guest_minutes: 60,
        });
        assert!(registry.lookup(&guest).is_none());
        let listed = &registry.list()[0];
        assert!(listed.expired, "the sharing would still offer it panes");
    }

    #[test]
    fn expiry_and_policy_take_effect_on_lookups_and_connections() {
        let registry = registry();
        let spy = Arc::new(Spy::default());
        registry.add_control(spy.clone());
        let guest = pair(&registry, 2, TrustLevel::Guest);
        let Admission::Ask(ticket) = registry.admit(b"g", admitted(2, 1, Rights::ALL)) else {
            panic!("a guest is always confirmed");
        };
        let question = registry.questions().pop().unwrap();
        // At most view and type; typing still needs the sharer's release in a share session.
        let most = Rights::VIEW.union(Rights::TYPE);
        assert_eq!(question.rights, most, "a guest watches and at most types");
        registry.answer(question.id, Some(Rights::ALL));
        let connection = ticket.wait(Duration::from_secs(1)).unwrap();
        assert_eq!(connection.rights, most);
        // The guest's time is up: the next sweep ends it, the lookup fails.
        registry
            .set_grant(
                &guest,
                Grant {
                    level: TrustLevel::Guest,
                    rights: Rights::VIEW,
                    expires_at: Some(now_unix() - 1),
                },
            )
            .unwrap();
        assert_eq!(registry.rights(connection.id), Rights::NONE);
        registry.sweep();
        assert!(registry.lookup(&guest).is_none());
        assert!(spy.0.lock().unwrap().iter().any(|l| l.starts_with("end")));
        // A guest without an end gets nothing.
        assert!(registry
            .set_grant(
                &guest,
                Grant {
                    level: TrustLevel::Guest,
                    rights: Rights::VIEW,
                    expires_at: None,
                },
            )
            .is_ok());
        assert!(registry.lookup(&guest).is_none());
        // The policy lets no device in: an own device is not found any more and its
        // connection ends.
        let own = pair(&registry, 1, TrustLevel::Own);
        let Admission::Granted(connection) = registry.admit(b"a", admitted(1, 1, Rights::VIEW))
        else {
            panic!("own");
        };
        registry.set_rules(DeviceRules::strictest());
        assert!(registry.lookup(&own).is_none());
        assert_eq!(registry.rights(connection.id), Rights::NONE);
        assert!(registry
            .set_grant(
                &own,
                Grant {
                    level: TrustLevel::Own,
                    rights: Rights::ALL,
                    expires_at: None,
                },
            )
            .is_err());
    }

    #[test]
    fn the_initiator_side_logs_what_it_was_granted_and_pins_rotations() {
        let registry = registry();
        let target = pair(&registry, 1, TrustLevel::Own);
        let known = registry.peer(&target).unwrap();
        assert_eq!(known.secret.as_bytes(), &[1; 32]);
        let peer = identities()[1].public().clone();
        let id = registry
            .outgoing(&peer, "direct", Rights::VIEW, Some(now_unix() + 60))
            .unwrap();
        registry.outgoing_changed(id, Rights::NONE, None);
        registry.closed(id, "closed by the other device");
        assert!(registry.connections().is_empty());
        assert_eq!(
            registry.rights(id),
            Rights::NONE,
            "outgoing: nothing to grant here"
        );
        assert!(registry
            .outgoing(&peer, "direct", Rights::NONE, None)
            .is_none());
        let log = registry.written().join("\n");
        for part in [
            "outgoing connection to “Device 1”",
            "outgoing “Device 1”",
            "granted view until",
            "outgoing rights of “Device 1” (",
            "changed: own, none",
            "outgoing connection with “Device 1” (",
            "ended: closed by the other device",
            "refused: refused by the other device",
        ] {
            assert!(log.contains(part), "{part}: {log}");
        }
        // A blocked device is not reached either.
        registry.set_blocked(&target, true);
        assert!(registry.peer(&target).is_none());
    }

    #[test]
    fn blocking_or_removing_a_device_ends_its_outgoing_connections_too() {
        let registry = registry();
        let spy = Arc::new(Spy::default());
        registry.add_control(spy.clone());
        let own = pair(&registry, 1, TrustLevel::Own);
        let identity = registry.peer(&own).unwrap().identity;
        let id = registry
            .outgoing(&identity, "direct", Rights::VIEW, None)
            .unwrap();
        registry.set_blocked(&own, true);
        assert!(registry.connections().is_empty(), "blocked: it ends");
        assert_eq!(
            spy.0.lock().unwrap().last().unwrap(),
            &format!("end {} Blocked", id.0)
        );
        // Being made while it is blocked: it is not let up.
        let reserved = registry.reserve_id(&own);
        assert!(registry
            .outgoing_as(Some(reserved), &identity, "direct", Rights::VIEW, None)
            .is_none());
        registry.set_blocked(&own, false);
        let id = registry
            .outgoing(&identity, "direct", Rights::VIEW, None)
            .unwrap();
        registry.remove(&own).unwrap();
        assert!(registry.connections().is_empty(), "removed: it ends");
        assert_eq!(
            spy.0.lock().unwrap().last().unwrap(),
            &format!("end {} Removed", id.0)
        );
    }

    #[test]
    fn sharing_asks_this_devices_grant_on_both_sides() {
        let registry = registry();
        let own = pair(&registry, 1, TrustLevel::Own);
        let Admission::Granted(incoming) = registry.admit(b"a", admitted(1, 5, Rights::VIEW))
        else {
            panic!("an own device needs no confirmation");
        };
        assert!(registry.sharing_allows(incoming.id, &own, Rights::VIEW));
        // Held to what it was let in with, and only for its own fingerprint.
        assert!(!registry.sharing_allows(incoming.id, &own, Rights::TYPE));
        assert!(!registry.sharing_allows(incoming.id, &Fingerprint([9; 32]), Rights::VIEW));
        // An outgoing connection: this device's grant for the other one decides.
        let identity = registry.peer(&own).unwrap().identity;
        let outgoing = registry
            .outgoing(&identity, "direct", Rights::VIEW, None)
            .unwrap();
        assert!(registry.sharing_allows(outgoing, &own, Rights::TYPE));
        registry.set_blocked(&own, true);
        assert!(!registry.sharing_allows(outgoing, &own, Rights::VIEW));
    }

    #[test]
    fn the_emergency_stop_ends_everything_and_answers_questions() {
        let registry = registry();
        let spy = Arc::new(Spy::default());
        registry.add_control(spy.clone());
        pair(&registry, 1, TrustLevel::Own);
        pair(&registry, 2, TrustLevel::Trusted);
        let Admission::Granted(_) = registry.admit(b"a", admitted(1, 1, Rights::VIEW)) else {
            panic!("own");
        };
        let Admission::Ask(ticket) = registry.admit(b"b", admitted(2, 1, Rights::VIEW)) else {
            panic!("trusted");
        };
        assert!(registry.busy());
        registry.end(None);
        assert!(!registry.busy());
        assert_eq!(ticket.try_answer(), Some(None));
        assert_eq!(spy.0.lock().unwrap().as_slice(), ["end 1 Stopped"]);
    }
}
