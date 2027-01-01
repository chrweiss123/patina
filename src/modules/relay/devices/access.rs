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
//!    A device with a security key waits for its touch first (on a thread of its own), whatever
//!    its level; outgoing connections to it wait for the touch in [`Registry::confirm_outgoing`].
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
use super::fido::{self, KeyError, SecurityKey, TOUCH_TIMEOUT};
use super::keys::{self, Vault};
use super::policy::DeviceRules;
use crate::clock::now_secs;
use crate::i18n::{fill, tr};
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
    /// Someone can answer at this device (the window; not the session service).
    pub attended: bool,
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
    #[cfg(test)]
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
    /// Waiting for the touch of the device's security key (the user cannot let it in yet).
    pub touch: bool,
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
    /// A security key must be touched before every connection with it.
    pub security_key: bool,
}

struct Live {
    connection: Connection,
    side: Side,
}

impl Live {
    /// The evidence log's entry for its end.
    fn ended(&self, why: &'static str) -> Event {
        Event::Ended {
            who: Who {
                name: self.connection.name.clone(),
                fingerprint: self.connection.fingerprint,
            },
            side: self.side,
            why,
        }
    }
}

struct Inner {
    book: Book,
    path: Option<PathBuf>,
    /// devices.toml as this process last read or wrote it (see [`Inner::pick_up`]): its
    /// content, and its stamp once that is old enough to tell every later write apart.
    text: String,
    stamp: Option<Stamp>,
    /// The devices the file held then, and whether each was blocked: one missing from the file
    /// now was removed elsewhere, one blocked now was blocked elsewhere.
    synced: Vec<(Fingerprint, bool)>,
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
    /// The security keys (USB; tests: software keys).
    security_keys: Arc<dyn fido::Keys>,
    /// Held while a security key is asked: one touch at a time.
    touching: Arc<Mutex<()>>,
    /// The threads that ask the key for waiting incoming connections (see
    /// [`Registry::touch_incoming`]); finished ones are dropped when the next one starts.
    touches: Vec<std::thread::JoinHandle<()>>,
    /// Held while this device's identity is renewed: one renewal at a time, so none builds on
    /// keys another one just replaced.
    renewing: Arc<Mutex<()>>,
}

/// How old this device's static KEM key gets before it is renewed (once every paired device
/// holds it; see [`Registry::renew_kem_key`]).
pub const KEM_RENEW_AFTER: Duration = Duration::from_secs(7 * 24 * 3600);

/// Size, change time and inode of devices.toml: another process wrote it when they differ.
type Stamp = (u64, Option<SystemTime>, u64);

/// The stamp of `path`, if it can be trusted: change times are coarse (a few milliseconds),
/// so two writes close together may share one; a file changed in the last two seconds is read
/// again instead (as git does with its index).
fn settled_stamp(path: &std::path::Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    if modified.elapsed().ok()? < Duration::from_secs(2) {
        return None;
    }
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    Some((meta.len(), Some(modified), inode))
}

/// The devices of `book` and whether each is blocked (see `Inner::synced`).
fn in_step(book: &Book) -> Vec<(Fingerprint, bool)> {
    book.devices
        .iter()
        .map(|device| (device.fingerprint(), device.blocked))
        .collect()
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
        // What another process wrote meanwhile stays (a block, a removal).
        self.pick_up();
        match book::save(&path, &self.book) {
            Ok(notice) => {
                self.notices.extend(notice);
                self.text = book::serialize(&self.book);
                self.stamp = None;
                self.synced = in_step(&self.book);
            }
            Err(error) => self.notices.push(error),
        }
    }

    /// Takes in what another process of this user wrote into devices.toml since this one last
    /// read or wrote it (another window, the session service, an older copy of the file): a
    /// block stays a block, a device removed there goes, a device paired there comes, and the
    /// newer handshake, contact and key epoch count. Nothing a block or removal did is undone.
    /// The caller reconciles the running connections afterwards.
    fn pick_up(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let now = settled_stamp(&path);
        if now.is_some() && now == self.stamp {
            return;
        }
        // Unreadable now: this copy stays, and `book::save` never overwrites such a file.
        let text = match crate::hosts::files::read_bounded(&path, book::MAX_FILE_BYTES) {
            Ok(text) => text.unwrap_or_default(),
            Err(_) => return,
        };
        self.stamp = now;
        if text == self.text {
            return;
        }
        let disk = book::parse(&text).book;
        self.text = text;
        let synced = std::mem::take(&mut self.synced);
        // Whether the device was blocked when the file was last in step (`None`: not in it).
        let was = |fingerprint: &Fingerprint| {
            synced
                .iter()
                .find(|(known, _)| known.ct_eq(fingerprint))
                .map(|(_, blocked)| *blocked)
        };
        let was_synced = |fingerprint: &Fingerprint| was(fingerprint).is_some();
        // Removed elsewhere: it was in the file, and is no longer.
        let mut gone = Vec::new();
        self.book.devices.retain(|ours| {
            let fingerprint = ours.fingerprint();
            let keep = disk.find(&fingerprint).is_some() || !was_synced(&fingerprint);
            if !keep {
                gone.push(fingerprint);
            }
            keep
        });
        for fingerprint in gone {
            self.secrets.remove(&fingerprint.0);
        }
        for theirs in &disk.devices {
            let fingerprint = theirs.fingerprint();
            let room = self.book.devices.len() < book::MAX_DEVICES;
            match self.book.find_mut(&fingerprint) {
                // Paired again there: its record (and pair secret) is the other one's now.
                Some(ours) if theirs.paired > ours.paired => {
                    let blocked = ours.blocked || theirs.blocked;
                    *ours = Device {
                        blocked,
                        ..theirs.clone()
                    };
                    self.secrets.remove(&fingerprint.0);
                }
                Some(ours) => {
                    // Changed only there: theirs; changed here (an unblock here too): ours.
                    // Both changed means both the same; unknown then: blocked if either is.
                    ours.blocked = match was(&fingerprint) {
                        Some(before) if ours.blocked == before => theirs.blocked,
                        Some(_) => ours.blocked,
                        None => ours.blocked || theirs.blocked,
                    };
                    ours.last_handshake = ours.last_handshake.max(theirs.last_handshake);
                    ours.last_contact = ours.last_contact.max(theirs.last_contact);
                    ours.kem_known = ours.kem_known.max(theirs.kem_known);
                    if theirs.granted > ours.granted {
                        ours.grant = theirs.grant;
                        ours.granted = theirs.granted;
                    }
                    if ours.security_key.is_none() {
                        ours.security_key = theirs.security_key.clone();
                    }
                    if ours.identity.check_update(&theirs.identity) == Ok(true) {
                        ours.identity = theirs.identity.clone();
                    }
                }
                // Paired there: it counts here too (its pair secret comes with the next
                // reading of the keyring; until then it is not let in). One removed here and
                // not yet written stays removed.
                None if room && !was_synced(&fingerprint) => {
                    self.book.devices.push(theirs.clone());
                }
                None => {}
            }
        }
        self.synced = in_step(&disk);
    }

    fn next_id(&mut self) -> ConnectionId {
        self.next_id += 1;
        ConnectionId(self.next_id)
    }

    /// The policy requires a security key and `device` has none.
    fn keyless(&self, device: &Device) -> bool {
        self.rules.require_security_key && device.security_key.is_none()
    }

    /// The grant of `device` as it counts now (policy, block, end); `None`: not let in.
    fn effective(&self, device: &Device, now: u64) -> Option<Grant> {
        if device.blocked || self.keyless(device) {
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
            ended.push(live.ended(why.text()));
            actions.push(Action::End(live.connection.id, why));
        };
        for mut live in std::mem::take(&mut self.live) {
            let fingerprint = live.connection.fingerprint;
            if live.side == Side::Outgoing {
                // Its rights are the other device's to give; a block or removal here ends it.
                match self.book.find(&fingerprint) {
                    None => end(&live, Ending::Removed, &mut actions),
                    Some(device) if device.blocked => end(&live, Ending::Blocked, &mut actions),
                    Some(device) if self.keyless(device) => {
                        end(&live, Ending::Policy, &mut actions)
                    }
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
            } else if self.rules.clamp(&device.grant, device.granted).is_none()
                || self.keyless(device)
            {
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
        let synced = in_step(&book);
        Registry {
            inner: Arc::new(Mutex::new(Inner {
                book,
                path,
                // The first look at the file compares it with this copy.
                text: String::new(),
                stamp: None,
                synced,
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
                security_keys: fido::system(),
                touching: Arc::new(Mutex::new(())),
                touches: Vec::new(),
                renewing: Arc::new(Mutex::new(())),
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

    /// The keys are no longer in memory (as right after the start; also when remote access is
    /// switched off).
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
    #[cfg(test)]
    pub fn set_rules(&self, rules: DeviceRules) {
        let actions = {
            let mut inner = self.lock();
            inner.rules = rules;
            inner.reconcile(now_secs())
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
        let renewing = Arc::clone(&self.lock().renewing);
        let _one = renewing.lock().unwrap_or_else(|p| p.into_inner());
        let current = self.identity().ok_or_else(|| {
            crate::i18n::tr("The keys of this device are not available.").to_owned()
        })?;
        let failed = |_| crate::i18n::tr("The device key could not be renewed.").to_owned();
        let mut renewed =
            DeviceIdentity::from_parts(&current.secret_bytes(), current.public().clone())
                .map_err(failed)?;
        renewed.rotate_device_key(now_secs()).map_err(failed)?;
        self.install_identity(renewed)
    }

    /// `fingerprint` holds this device's identity up to KEM epoch `epoch`: it started a
    /// handshake with that key, or it took that identity in a connection it granted.
    pub fn knows_kem(&self, fingerprint: &Fingerprint, epoch: u32) {
        let mut inner = self.lock();
        let Some(device) = inner.book.find_mut(fingerprint) else {
            return;
        };
        if device.kem_known < epoch {
            device.kem_known = epoch;
            inner.save();
        }
    }

    /// The newest KEM epoch of this device that `fingerprint` is known to hold (tests).
    #[cfg(test)]
    pub fn kem_known(&self, fingerprint: &Fingerprint) -> u32 {
        self.lock()
            .book
            .find(fingerprint)
            .map_or(0, |device| device.kem_known)
    }

    /// Renews this device's static KEM key once it is [`KEM_RENEW_AFTER`] old, and deletes the
    /// one before it, but only when every paired device (blocked ones too) holds the current
    /// one: so the deleted key is one nobody needs, and every device reaches this one with the
    /// key it has. Without a renewal due, the previous key is deleted once nobody needs it.
    /// Handshakes recorded with a deleted key no longer show who started them (identity
    /// hiding). Writes the keyring: a background thread. Whether anything changed.
    pub fn renew_kem_key(&self, now: u64) -> Result<bool, String> {
        let renewing = Arc::clone(&self.lock().renewing);
        let _one = renewing.lock().unwrap_or_else(|p| p.into_inner());
        let (current, vault, due) = {
            let inner = self.lock();
            let Some(current) = inner.identity.clone() else {
                return Ok(false);
            };
            let kem = &current.public().kem;
            if inner.book.devices.iter().any(|d| d.kem_known < kem.epoch) {
                return Ok(false);
            }
            let due = now.saturating_sub(kem.created) >= KEM_RENEW_AFTER.as_secs();
            if !due && !current.has_previous_kem_key() {
                return Ok(false);
            }
            (current, inner.vault.clone(), due)
        };
        let failed = |_| "the key exchange key could not be renewed".to_owned();
        let mut renewed =
            DeviceIdentity::from_parts(&current.secret_bytes(), current.public().clone())
                .map_err(failed)?;
        if due {
            // The current key becomes the previous one; the one before it is gone.
            renewed.rotate_kem_key(now).map_err(failed)?;
        } else {
            renewed.forget_previous_kem_key();
        }
        // The keyring first: secrets of a renewal whose public part was not stored still give
        // the identity before it (`DeviceIdentity::from_parts`).
        vault
            .set_identity(&renewed.secret_bytes())
            .map_err(|error| keys::message(&error))?;
        let mut inner = self.lock();
        if due {
            let before = inner.book.identity.replace(renewed.public().clone());
            if let Some(path) = inner.path.clone() {
                match book::save(&path, &inner.book) {
                    Ok(notice) => inner.notices.extend(notice),
                    Err(error) => {
                        // Never a key peers could learn that the file does not have.
                        inner.book.identity = before;
                        drop(inner);
                        let _ = vault.set_identity(&current.secret_bytes());
                        return Err(error);
                    }
                }
            }
            inner.log.record(&Event::KemKeyRenewed);
        }
        inner.identity = Some(Arc::new(renewed));
        Ok(true)
    }

    // -------------------------------------------------------------------------------------
    // Paired devices
    // -------------------------------------------------------------------------------------

    /// The anchors of relay sharing's trust set (`remote::team::trust`): name, fingerprint and
    /// pinned device key of every paired device whose level counts as Own or Trusted now
    /// (after the policy) and that is not blocked and whose pairing has not expired (a
    /// time-limited Trusted pairing stops anchoring at its end). Guests never count.
    pub fn team_anchors(&self) -> Vec<(String, Fingerprint, patina_link::sign::VerifyingKey)> {
        self.team_anchors_at(now_secs())
    }

    /// [`Self::team_anchors`] at the unix time `now`.
    pub(crate) fn team_anchors_at(
        &self,
        now: u64,
    ) -> Vec<(String, Fingerprint, patina_link::sign::VerifyingKey)> {
        let inner = self.lock();
        inner
            .book
            .devices
            .iter()
            .filter(|device| !device.blocked && !inner.keyless(device))
            .filter(|device| {
                inner
                    .rules
                    .clamp(&device.grant, device.granted)
                    .is_some_and(|grant| {
                        matches!(grant.level, TrustLevel::Own | TrustLevel::Trusted)
                            && grant.expires_at.is_none_or(|end| now < end)
                    })
            })
            .map(|device| {
                (
                    device.name.clone(),
                    device.fingerprint(),
                    device.identity.device.signing_key.clone(),
                )
            })
            .collect()
    }

    /// The devices for the management page.
    pub fn list(&self) -> Vec<Listed> {
        let inner = self.lock();
        let now = now_secs();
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
                    allowed_level: inner
                        .rules
                        .level(device.grant.level)
                        .filter(|_| !inner.keyless(device)),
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
                    security_key: device.security_key.is_some(),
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
        let (vault, allowed, blocked) = {
            let inner = self.lock();
            let blocked = inner
                .book
                .find(&fingerprint)
                .is_some_and(|known| known.blocked);
            (
                inner.vault.clone(),
                inner.rules.allows(grant.level),
                blocked,
            )
        };
        if !allowed {
            return Err(
                crate::i18n::tr("The system policy does not allow this trust level.").to_owned(),
            );
        }
        // Pairing again never lifts a block: only the Block button does.
        if blocked {
            self.pairing_aborted("the device is blocked");
            return Err(crate::i18n::tr("This device is blocked – unblock it first.").to_owned());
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
            let now = now_secs();
            let known = inner.book.find(&fingerprint);
            let device = Device {
                name,
                grant: Grant {
                    level: grant.level,
                    rights: grant.rights.intersection(grant.level.max_rights()),
                    expires_at: grant.expires_at,
                },
                // Blocked meanwhile: the block stays.
                blocked: known.is_some_and(|known| known.blocked),
                paired: now,
                granted: now,
                last_contact: None,
                last_handshake: 0,
                kem_known: 0,
                identity: record.peer.clone(),
                // Paired again: its security key stays.
                security_key: known.and_then(|known| known.security_key.clone()),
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
            inner.reconcile(now_secs())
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
            device.granted = now_secs();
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
            inner.reconcile(now_secs())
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
        let now = now_secs();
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
            .and_then(|device| inner.effective(device, now_secs()))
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
            let event = inner.live.remove(index).ended(why);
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
                    inner.log.record(&live.ended(Ending::Stopped.text()));
                    Action::End(live.connection.id, Ending::Stopped)
                })
                .collect()
        };
        self.run(actions);
    }

    /// Ends what ran out of time and refuses questions nobody answered (the application's
    /// timer, about once a second).
    pub fn sweep(&self) {
        let actions = {
            let mut inner = self.lock();
            // A block or removal in another process ends the connections here too.
            inner.pick_up();
            inner.reconcile(now_secs())
        };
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
        if rights.is_some() && inner.pending[index].question.touch {
            // Only the touch of the security key lets it on to the user's decision.
            return;
        }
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
    // Security keys
    // -------------------------------------------------------------------------------------

    /// Other security keys (the tests' software keys).
    #[cfg(test)]
    pub(crate) fn set_security_keys(&self, keys: Arc<dyn fido::Keys>) {
        self.lock().security_keys = keys;
    }

    /// Runs `ask` with the security keys, after the touch being waited for (if any).
    fn with_keys<T>(
        &self,
        ask: impl FnOnce(&dyn fido::Keys) -> Result<T, KeyError>,
    ) -> Result<T, KeyError> {
        let (keys, touching) = {
            let inner = self.lock();
            (
                Arc::clone(&inner.security_keys),
                Arc::clone(&inner.touching),
            )
        };
        let _one = touching
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ask(&*keys)
    }

    /// Sets up a security key for a device (the user touches it; blocks up to
    /// [`TOUCH_TIMEOUT`]), or takes it off (`set` false).
    pub fn set_security_key(&self, fingerprint: &Fingerprint, set: bool) -> Result<(), String> {
        let key = if set {
            if self.lock().book.find(fingerprint).is_none() {
                return Ok(());
            }
            Some(
                self.with_keys(|keys| fido::enroll(keys, TOUCH_TIMEOUT, &|| true))
                    .map_err(|error| error.message().to_owned())?,
            )
        } else {
            None
        };
        self.change(fingerprint, |device| {
            device.security_key = key;
            Some(Event::SecurityKey {
                who: who(device),
                set,
            })
        });
        Ok(())
    }

    /// The touch for a waiting incoming connection, on a thread of its own.
    fn touch_incoming(&self, id: ConnectionId, key: SecurityKey) {
        let registry = self.clone();
        let spawned = std::thread::Builder::new()
            .name("security-key".into())
            .spawn(move || {
                let waiting = || {
                    registry
                        .lock()
                        .pending
                        .iter()
                        .any(|waiting| waiting.question.id == id)
                };
                let result =
                    registry.with_keys(|keys| fido::confirm(keys, &key, TOUCH_TIMEOUT, &waiting));
                registry.touched(id, result);
            });
        match spawned {
            Ok(handle) => {
                let mut inner = self.lock();
                inner.touches.retain(|touch| !touch.is_finished());
                inner.touches.push(handle);
            }
            Err(_) => self.touched(id, Err(KeyError::Failed)),
        }
    }

    /// Waits until every touch thread has ended; how many there were. A test must not end
    /// while one runs: a thread that takes its first random number from AWS-LC while the
    /// process exits (after AWS-LC's exit destructors) aborts it.
    #[cfg(test)]
    pub(crate) fn join_touches(&self) -> usize {
        let touches = std::mem::take(&mut self.lock().touches);
        let count = touches.len();
        for touch in touches {
            touch.join().expect("the touch thread does not panic");
        }
        count
    }

    /// The touch for a waiting incoming connection came, or did not: an own device is let in,
    /// the others go on to the user's decision; without the touch it is refused.
    fn touched(&self, id: ConnectionId, result: Result<(), KeyError>) {
        let mut inner = self.lock();
        let Some(index) = inner
            .pending
            .iter()
            .position(|waiting| waiting.question.id == id && waiting.question.touch)
        else {
            return;
        };
        match result {
            Ok(()) => {
                let waiting = &mut inner.pending[index];
                waiting.question.touch = false;
                if waiting.question.level.needs_confirmation() {
                    // The user gets the whole time to decide.
                    waiting.asked = Instant::now();
                    return;
                }
                let rights = waiting.question.rights;
                drop(inner);
                self.answer(id, Some(rights));
            }
            Err(error) => {
                let waiting = inner.pending.remove(index);
                inner.log.record(&Event::Refused {
                    who: Who {
                        name: waiting.question.name.clone(),
                        fingerprint: waiting.question.fingerprint,
                    },
                    side: Side::Incoming,
                    why: error.why(),
                });
                inner.notices.push(fill(
                    tr("A paired device was not let in: {reason}"),
                    &[("reason", error.message())],
                ));
                let _ = waiting.answer.send(None);
            }
        }
    }

    /// Before an outgoing connection to a device with a security key: its touch (blocks up to
    /// [`TOUCH_TIMEOUT`]). Devices without one pass, unless the policy requires one.
    pub fn confirm_outgoing(&self, fingerprint: &Fingerprint) -> Result<(), KeyError> {
        let (key, who, required) = {
            let inner = self.lock();
            let Some(device) = inner.book.find(fingerprint) else {
                return Ok(());
            };
            (
                device.security_key.clone(),
                who(device),
                inner.rules.require_security_key,
            )
        };
        let result = match key {
            Some(key) => self.with_keys(|keys| fido::confirm(keys, &key, TOUCH_TIMEOUT, &|| true)),
            None if required => Err(KeyError::Required),
            None => return Ok(()),
        };
        if let Err(error) = result {
            let mut inner = self.lock();
            inner.log.record(&Event::Refused {
                who,
                side: Side::Outgoing,
                why: error.why(),
            });
            inner.notices.push(fill(
                tr("No connection to a paired device: {reason}"),
                &[("reason", error.message())],
            ));
        }
        result
    }

    // -------------------------------------------------------------------------------------
    // Outgoing connections (this device is the initiator)
    // -------------------------------------------------------------------------------------

    /// What `Initiator::start` needs to reach a paired device: its pinned identity and the
    /// pair secret. `None` for unknown or blocked devices, or while the keyring is locked.
    pub fn peer(&self, fingerprint: &Fingerprint) -> Option<KnownPeer> {
        let mut inner = self.lock();
        inner.pick_up();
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
    /// a rotated identity of the target pinned, under an id from [`Registry::reserve_id`]
    /// (`None`: a new one). Returns its id (for [`Registry::closed`]).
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
        device.last_contact = Some(now_secs());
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
        let mut inner = self.lock();
        // Blocked or removed in another process since the last sweep: not let in either.
        inner.pick_up();
        let device = inner.book.find(fingerprint)?;
        inner.effective(device, now_secs())?;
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
        // The file too: the other process of this device (the session service before the
        // window took over, or the other way round) may have stored a newer handshake since
        // this one read it, and a relay could play that one's first message back here.
        let stored = inner
            .path
            .as_ref()
            .and_then(|path| book::load(path).ok())
            .and_then(|parsed| parsed.book.find(fingerprint).map(|d| d.last_handshake))
            .unwrap_or(0);
        match inner.book.find_mut(fingerprint) {
            Some(device) if timestamp > device.last_handshake.max(stored) => {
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
        let now = now_secs();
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
        let security_key = inner
            .book
            .find(&fingerprint)
            .and_then(|device| device.security_key.clone());
        if security_key.is_some() && !admitted.attended {
            inner.log.record(&Event::Refused {
                who,
                side: Side::Incoming,
                why: "security key: nobody here to touch it",
            });
            return Admission::Refused;
        }
        if security_key.is_none() && !grant.level.needs_confirmation() {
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
                touch: security_key.is_some(),
            },
            asked: Instant::now(),
            answer,
        });
        drop(inner);
        if let Some(key) = security_key {
            self.touch_incoming(id, key);
        }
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
        let expires_at = (level == TrustLevel::Guest).then(|| now_secs() + 3600);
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
            attended: true,
        }
    }

    /// A handshake the session service answered is not answered again by the window that took
    /// over with an older copy of devices.toml (a relay that plays its first message back).
    #[test]
    fn a_handshake_the_other_process_answered_is_not_answered_again() {
        let dir = crate::test_dir::TempDir::new();
        let open = || {
            Registry::open(
                Some(dir.join("devices.toml")),
                Arc::new(MemoryVault::default()),
                DeviceRules::unrestricted(),
                None,
                &mut Vec::new(),
            )
        };
        let service = open();
        let fp = pair(&service, 1, TrustLevel::Own);
        let window = open();
        let t = crate::clock::now_secs() * 1_000_000_000;
        assert!(service.seen(&fp, t));
        assert!(!window.seen(&fp, t), "answered twice");
        assert!(window.seen(&fp, t + 1));
        assert!(!service.seen(&fp, t + 1));
    }

    /// Pairing a blocked device again does not lift the block: the pairing is refused before
    /// the keyring is touched, and the device stays blocked with its old secret.
    #[test]
    fn pairing_a_blocked_device_again_is_refused_and_keeps_the_block() {
        let registry = registry();
        let fp = pair(&registry, 1, TrustLevel::Own);
        registry.set_blocked(&fp, true);
        let record = PairingRecord {
            peer: identities()[1].public().clone(),
            secret: PairSecret::from_bytes(&[9; 32]),
            sas: sas(),
        };
        let grant = Grant {
            level: TrustLevel::Own,
            rights: TrustLevel::Own.max_rights(),
            expires_at: None,
        };
        assert_eq!(
            registry.store_pairing(&record, "Again", grant),
            Err("This device is blocked – unblock it first.".to_owned())
        );
        let listed = registry.list();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].blocked);
        assert_eq!(listed[0].name, "Device 1");
        let secret = registry.lock().secrets.get(&fp.0).cloned().unwrap();
        assert_eq!(secret.as_bytes(), &[1; 32]);
        assert!(registry
            .written()
            .iter()
            .any(|line| line.contains("pairing aborted: the device is blocked")));
        // Unblocked first, pairing again works.
        registry.set_blocked(&fp, false);
        assert_eq!(registry.store_pairing(&record, "Again", grant), Ok(()));
        assert!(!registry.list()[0].blocked);
    }

    /// Two processes of this device on one devices.toml (the window that runs remote access,
    /// and another window or the session service with an older copy): a block or removal made
    /// in the other one reaches the running connections at the next sweep and is never undone
    /// there; an unblock where remote access runs is not undone by the other's older copy, and
    /// neither drops a device the other one paired.
    #[test]
    fn a_block_or_removal_in_another_process_reaches_the_running_remote_end() {
        let dir = crate::test_dir::TempDir::new();
        let open = || {
            Registry::open(
                Some(dir.join("devices.toml")),
                Arc::new(MemoryVault::default()),
                DeviceRules::unrestricted(),
                None,
                &mut Vec::new(),
            )
        };
        let running = open();
        let spy = Arc::new(Spy::default());
        running.add_control(spy.clone());
        let own = pair(&running, 1, TrustLevel::Own);
        let other = open();
        let identity = running.peer(&own).unwrap().identity;
        let id = running
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
            .unwrap();
        // Blocked in the other process: the running connection ends at the next sweep.
        other.set_blocked(&own, true);
        running.sweep();
        assert!(
            running.connections().is_empty(),
            "blocked elsewhere: it ends"
        );
        assert_eq!(
            spy.0.lock().unwrap().last().unwrap(),
            &format!("end {} Blocked", id.0)
        );
        assert!(running.list()[0].blocked);
        assert!(running.peer(&own).is_none(), "not reached either");
        // A write of the running process (a handshake, a name) keeps the block.
        running.set_name("Desk");
        assert!(
            crate::remote::devices::book::load(&dir.join("devices.toml"))
                .unwrap()
                .book
                .devices[0]
                .blocked
        );
        // Unblocked where remote access runs: the other's older copy does not block it again.
        running.set_blocked(&own, false);
        let laptop = pair(&running, 2, TrustLevel::Trusted);
        other.set_name("Desk 2");
        running.sweep();
        let listed = running.list();
        assert_eq!(
            listed.len(),
            2,
            "the other copy keeps the device paired meanwhile"
        );
        assert!(listed.iter().all(|device| !device.blocked), "{listed:?}");
        assert!(running.peer(&own).is_some());
        // Removed in the other process: gone here too, with its connections, for good.
        let id = running
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
            .unwrap();
        other.remove(&own).unwrap();
        running.sweep();
        assert!(
            running.connections().is_empty(),
            "removed elsewhere: it ends"
        );
        assert_eq!(
            spy.0.lock().unwrap().last().unwrap(),
            &format!("end {} Removed", id.0)
        );
        running.set_blocked(&laptop, true);
        let listed = running.list();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].fingerprint, laptop);
        assert_eq!(
            crate::remote::devices::book::load(&dir.join("devices.toml"))
                .unwrap()
                .book
                .devices
                .len(),
            1,
            "a write here never brings it back"
        );
    }

    #[test]
    fn the_kem_key_is_renewed_only_once_every_device_holds_the_current_one() {
        let vault = Arc::new(MemoryVault::default());
        let registry = Registry::open(
            None,
            vault.clone(),
            DeviceRules::unrestricted(),
            None,
            &mut Vec::new(),
        );
        let own = patina_link::DeviceIdentity::from_parts(
            &identities()[0].secret_bytes(),
            identities()[0].public().clone(),
        )
        .unwrap();
        registry.install_identity(own).unwrap();
        let (laptop, guest) = (
            pair(&registry, 1, TrustLevel::Own),
            pair(&registry, 2, TrustLevel::Guest),
        );
        registry.set_blocked(&guest, true);
        let kem = registry.identity().unwrap().public().kem.clone();
        let due = kem.created + KEM_RENEW_AFTER.as_secs();
        // Not every device holds the current key (a blocked one counts too).
        assert_eq!(registry.renew_kem_key(due), Ok(false));
        registry.knows_kem(&laptop, kem.epoch);
        assert_eq!(registry.renew_kem_key(due), Ok(false));
        registry.knows_kem(&guest, kem.epoch);
        // Every device holds it, but it is not old enough.
        assert_eq!(registry.renew_kem_key(due - 1), Ok(false));
        assert_eq!(registry.renew_kem_key(due), Ok(true));
        let renewed = registry.identity().unwrap();
        assert_eq!(renewed.public().kem.epoch, kem.epoch + 1);
        assert_ne!(renewed.public().kem.kem_key, kem.kem_key);
        // The old key still answers the devices that have not learned the new one.
        assert!(renewed.has_previous_kem_key());
        assert!(registry
            .written()
            .iter()
            .any(|line| line.contains("key exchange key renewed")));
        // The keyring holds the new secrets with the stored public identity.
        let stored = vault.identity(false).unwrap().unwrap();
        let back =
            patina_link::DeviceIdentity::from_parts(&stored, renewed.public().clone()).unwrap();
        assert_eq!(back.public(), renewed.public());
        assert!(back.has_previous_kem_key());
        // Nothing more until every device holds the new key; then the old one is deleted.
        assert_eq!(registry.renew_kem_key(due * 2), Ok(false));
        registry.knows_kem(&laptop, kem.epoch + 1);
        registry.knows_kem(&guest, kem.epoch + 1);
        // An older epoch never lowers what is known.
        registry.knows_kem(&laptop, kem.epoch);
        assert_eq!(registry.kem_known(&laptop), kem.epoch + 1);
        assert_eq!(registry.renew_kem_key(due + 1), Ok(true));
        let after = registry.identity().unwrap();
        assert_eq!(after.public(), renewed.public());
        assert!(!after.has_previous_kem_key());
        let stored = vault.identity(false).unwrap().unwrap();
        let back =
            patina_link::DeviceIdentity::from_parts(&stored, after.public().clone()).unwrap();
        assert!(!back.has_previous_kem_key());
        assert_eq!(registry.renew_kem_key(due + 2), Ok(false));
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
    fn only_own_and_trusted_devices_that_are_not_blocked_anchor_relay_trust() {
        let registry = registry();
        let own = pair(&registry, 1, TrustLevel::Own);
        let trusted = pair(&registry, 2, TrustLevel::Trusted);
        let fingerprints = |r: &Registry| -> Vec<Fingerprint> {
            r.team_anchors().into_iter().map(|(_, f, _)| f).collect()
        };
        let anchors = fingerprints(&registry);
        assert!(anchors.contains(&own) && anchors.contains(&trusted));
        // A Guest never counts.
        let guest = Grant {
            level: TrustLevel::Guest,
            rights: TrustLevel::Guest.max_rights(),
            expires_at: Some(now_secs() + 3600),
        };
        registry.set_grant(&trusted, guest).unwrap();
        assert!(!fingerprints(&registry).contains(&trusted));
        let back = Grant {
            level: TrustLevel::Trusted,
            rights: TrustLevel::Trusted.max_rights(),
            expires_at: None,
        };
        registry.set_grant(&trusted, back).unwrap();
        assert!(fingerprints(&registry).contains(&trusted));
        // The key is the pinned device key of the identity.
        let (_, _, key) = registry
            .team_anchors()
            .into_iter()
            .find(|(_, f, _)| *f == own)
            .unwrap();
        assert!(key == identities()[1].public().device.signing_key);
        // A time-limited Trusted pairing anchors until its end, and no longer.
        let end = now_secs() + 3600;
        let limited = Grant {
            level: TrustLevel::Trusted,
            rights: TrustLevel::Trusted.max_rights(),
            expires_at: Some(end),
        };
        registry.set_grant(&trusted, limited).unwrap();
        let at = |now: u64| -> Vec<Fingerprint> {
            registry
                .team_anchors_at(now)
                .into_iter()
                .map(|(_, f, _)| f)
                .collect()
        };
        assert!(at(end - 1).contains(&trusted));
        assert!(!at(end).contains(&trusted) && at(end).contains(&own));
        registry.set_grant(&trusted, back).unwrap();
        registry.set_blocked(&trusted, true);
        assert!(!fingerprints(&registry).contains(&trusted));
        registry.remove(&own).unwrap();
        assert!(fingerprints(&registry).is_empty());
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
        assert!(
            !registry.rights(connection.id).contains(Rights::TYPE),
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
        assert_eq!(registry.rights(connection.id), Rights::VIEW);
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
    fn a_security_key_is_touched_before_connections_either_way() {
        use crate::remote::devices::fido::tests::SoftKey;
        let registry = registry();
        let key = SoftKey::plugged(1);
        registry.set_security_keys(Arc::new(key.clone()));
        let own = pair(&registry, 1, TrustLevel::Own);
        let trusted = pair(&registry, 2, TrustLevel::Trusted);
        registry.set_security_key(&own, true).unwrap();
        assert!(registry
            .list()
            .iter()
            .any(|row| row.fingerprint == own && row.security_key));
        let wait = Duration::from_secs(20);

        // Incoming from an own device: in only after the touch; a click cannot skip it.
        let Admission::Ask(ticket) = registry.admit(b"a", admitted(1, 10, Rights::VIEW)) else {
            panic!("an own device with a key waits for the touch");
        };
        let question = registry.questions().pop().unwrap();
        assert!(question.touch);
        registry.answer(question.id, Some(Rights::VIEW));
        assert_eq!(ticket.try_answer(), None);
        key.touch(1);
        let connection = ticket.wait(wait).expect("in after the touch");
        assert_eq!(connection.rights, Rights::VIEW);

        // A trusted device: the touch first, then the user's decision.
        key.touch(1);
        registry.set_security_key(&trusted, true).unwrap();
        let Admission::Ask(ticket) = registry.admit(b"b", admitted(2, 10, Rights::VIEW)) else {
            panic!("asks");
        };
        key.touch(1);
        let started = Instant::now();
        while registry.questions().first().is_some_and(|q| q.touch) {
            assert!(started.elapsed() < wait, "the touch is seen");
            std::thread::sleep(Duration::from_millis(20));
        }
        let question = registry.questions().pop().unwrap();
        registry.answer(question.id, Some(Rights::VIEW));
        assert!(ticket.wait(wait).is_some());

        // Nobody at this device (the session service): refused, the key is not even asked.
        let asked = key.0.lock().unwrap().requests;
        let unattended = Admitted {
            attended: false,
            ..admitted(1, 11, Rights::VIEW)
        };
        assert!(matches!(
            registry.admit(b"a", unattended),
            Admission::Refused
        ));
        assert_eq!(key.0.lock().unwrap().requests, asked);

        // Denied while waiting for the touch: refused, and the key is no longer asked.
        let Admission::Ask(ticket) = registry.admit(b"a", admitted(1, 11, Rights::VIEW)) else {
            panic!("asks");
        };
        registry.answer(ticket.id, None);
        assert_eq!(ticket.wait(wait), None);

        // No key plugged in, or another key: refused, with a hint and in the log.
        key.0.lock().unwrap().present = false;
        let Admission::Ask(ticket) = registry.admit(b"a", admitted(1, 12, Rights::VIEW)) else {
            panic!("asks");
        };
        assert_eq!(ticket.wait(wait), None);
        let notices = registry.take_notices().join("\n");
        assert!(notices.contains("No security key found"), "{notices}");
        registry.set_security_keys(Arc::new(SoftKey::plugged(1)));
        let Admission::Ask(ticket) = registry.admit(b"a", admitted(1, 13, Rights::VIEW)) else {
            panic!("asks");
        };
        assert_eq!(ticket.wait(wait), None);
        assert!(registry
            .take_notices()
            .join("\n")
            .contains("not the one set up"));

        // Outgoing: the touch before anything goes out; devices without a key pass.
        registry.set_security_keys(Arc::new(key.clone()));
        key.0.lock().unwrap().present = true;
        key.touch(1);
        assert_eq!(registry.confirm_outgoing(&own), Ok(()));
        key.0.lock().unwrap().present = false;
        assert_eq!(registry.confirm_outgoing(&own), Err(KeyError::NoKey));
        let log = registry.written().join("\n");
        assert!(log.contains("outgoing “Device 1”"), "{log}");
        assert!(log.contains("security key: none plugged in"), "{log}");
        assert!(log.contains("security key set up for"), "{log}");

        // Taken off: no touch any more; the policy can require one again.
        registry.set_security_key(&own, false).unwrap();
        assert!(matches!(
            registry.admit(b"a", admitted(1, 14, Rights::VIEW)),
            Admission::Granted(_)
        ));
        assert_eq!(registry.confirm_outgoing(&own), Ok(()));
        registry.set_rules(DeviceRules {
            require_security_key: true,
            ..DeviceRules::unrestricted()
        });
        assert!(registry.lookup(&own).is_none());
        assert!(registry.lookup(&trusted).is_some());
        assert_eq!(registry.confirm_outgoing(&own), Err(KeyError::Required));
        let row = registry
            .list()
            .into_iter()
            .find(|row| row.fingerprint == own);
        assert_eq!(row.unwrap().allowed_level, None);
        // Every touch thread ends before the test does (see `join_touches`).
        registry.join_touches();
    }

    #[test]
    fn a_touch_nobody_waits_for_ends_and_is_waited_for() {
        use crate::remote::devices::fido::tests::SoftKey;
        let registry = registry();
        registry.set_security_keys(Arc::new(SoftKey::plugged(1)));
        let own = pair(&registry, 1, TrustLevel::Own);
        registry.set_security_key(&own, true).unwrap();
        let Admission::Ask(ticket) = registry.admit(b"a", admitted(1, 10, Rights::VIEW)) else {
            panic!("an own device with a key waits for the touch");
        };
        // Denied at once: the ticket is answered before the touch thread may even have run.
        registry.answer(ticket.id, None);
        assert_eq!(ticket.wait(Duration::from_secs(20)), None);
        // Its thread is still known and ends on its own; afterwards nothing is left.
        assert_eq!(registry.join_touches(), 1);
        assert_eq!(registry.join_touches(), 0);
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
        registry.lock().book.devices[0].granted = now_secs() - 7200;
        registry.set_rules(DeviceRules {
            max_guest_minutes: 60,
            ..DeviceRules::unrestricted()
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
                    expires_at: Some(now_secs() - 1),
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
            .outgoing_as(None, &peer, "direct", Rights::VIEW, Some(now_secs() + 60))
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
            .outgoing_as(None, &peer, "direct", Rights::NONE, None)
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
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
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
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
            .unwrap();
        registry.remove(&own).unwrap();
        assert!(registry.connections().is_empty(), "removed: it ends");
        assert_eq!(
            spy.0.lock().unwrap().last().unwrap(),
            &format!("end {} Removed", id.0)
        );
    }

    #[test]
    fn a_device_that_loses_its_required_security_key_loses_its_outgoing_connections() {
        use crate::remote::devices::fido::tests::SoftKey;
        let registry = registry();
        registry.set_security_keys(Arc::new(SoftKey::plugged(1)));
        let mut rules = DeviceRules::unrestricted();
        rules.require_security_key = true;
        registry.set_rules(rules);
        let own = pair(&registry, 1, TrustLevel::Own);
        registry.set_security_key(&own, true).unwrap();
        let identity = registry.peer(&own).unwrap().identity;
        assert!(registry
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
            .is_some());
        registry.set_security_key(&own, false).unwrap();
        assert!(registry.connections().is_empty(), "it still runs");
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
            .outgoing_as(None, &identity, "direct", Rights::VIEW, None)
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
