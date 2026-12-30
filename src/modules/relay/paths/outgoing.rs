// SPDX-License-Identifier: GPL-3.0-or-later
//! The initiator side: this device connects to one of its paired devices.
//!
//! The paths are tried in order: the device's direct path (if the user gave one and the direct
//! path is allowed), then its relays (the user's order for that device, or all relays), each at
//! the device's contact address there (`contact.rs`). The first path that answers the
//! handshake carries the session; later frames fall back to the other paths when a send fails,
//! and the session survives that (link frames name the session, not the path).
//!
//! A device with a security key (`devices/fido.rs`) is only dialled after its touch.
//!
//! After the handshake this device sends its `AccessRequest` and waits for the other device's
//! `AccessDecision` (its user may have to confirm first). The devices part's registry logs the
//! connection, pins a rotated identity and keeps the rights; `RightsChanged`, `Revoked` and the
//! close reach it at once.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use patina_link::frame::FrameHeader;
use patina_link::{Control, Fingerprint, FrameKind, Incoming, Initiator, Rights, Session};
use patina_relay::codes::hex;
use zeroize::Zeroizing;

use super::contact::contact_address;
use super::endpoint::{Paths as Running, Waiting};
use super::relays::Paths;
use super::{Inbound, Via};
use crate::i18n::tr;
use crate::remote::devices::access::{ConnectionId, Registry};
use crate::remote::devices::fido::KeyError;

/// How long one path may take to answer the handshake (messages of about 45 KB, slow links).
const HANDSHAKE_WAIT: Duration = if cfg!(test) {
    // The fake network of the tests answers within milliseconds.
    Duration::from_secs(5)
} else {
    Duration::from_secs(30)
};
/// How long the other device may take to decide (its user may have to confirm: 60 s there).
const DECISION_WAIT: Duration = Duration::from_secs(75);

/// Why a connection could not be made or ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialError {
    /// Not a paired device, blocked, or the keyring is locked.
    NotPaired,
    /// This device has no identity (yet).
    NoIdentity,
    /// No path to the device (no direct path, no relay connected).
    NoPath,
    /// No path answered in time.
    NoAnswer,
    /// The other device refused.
    Refused,
    /// The other device ended the connection or took the access back.
    Ended,
    /// Something did not fit the protocol.
    Protocol,
    /// The device's security key was not touched (or is missing, or another one).
    SecurityKey(KeyError),
}

impl DialError {
    pub fn message(&self) -> &'static str {
        match self {
            DialError::NotPaired => {
                tr("This device is not paired, blocked, or its keys are locked.")
            }
            DialError::NoIdentity => tr("This device has no remote access keys yet."),
            DialError::NoPath => {
                tr("No path to the other device: no direct path and no relay connected.")
            }
            DialError::NoAnswer => tr("The other device did not answer."),
            DialError::Refused => tr("The other device refused the connection."),
            DialError::Ended => tr("The other device ended the connection."),
            DialError::Protocol => tr("The other device answered something unexpected."),
            DialError::SecurityKey(error) => error.message(),
        }
    }
}

/// One way to the other device.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Direct(std::net::SocketAddr),
    Relay { relay: String, address: [u8; 16] },
}

/// Makes outgoing connections over the running paths.
#[derive(Clone)]
pub struct Dialer {
    pub(crate) registry: Registry,
    pub(crate) running: Arc<Running>,
    pub(crate) waiting: Waiting,
    pub(crate) config: Paths,
}

/// Handshake timestamps (nanoseconds since the epoch) that always grow.
fn timestamp() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut last = LAST.load(Ordering::SeqCst);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange(last, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

impl Dialer {
    fn targets(&self, target: &Fingerprint, secret: &patina_link::PairSecret) -> Vec<Target> {
        let key = hex(&target.0);
        let route = self.config.route(&key);
        let mut out = Vec::new();
        if let (Some(addr), Some(_)) = (route.and_then(|r| r.direct), &self.running.direct) {
            out.push(Target::Direct(addr));
        }
        let relays: Vec<_> = match route {
            Some(r) if !r.relays.is_empty() => self.config.relays_for(&key),
            _ => self.config.relays.iter().collect(),
        };
        if let Some(pool) = &self.running.pool {
            for relay in relays {
                // Only relays that run (allowed by the policy and connected or reconnecting).
                if pool.status().iter().any(|(name, _)| *name == relay.name) {
                    out.push(Target::Relay {
                        relay: relay.name.clone(),
                        address: contact_address(secret, &relay.fingerprint, target),
                    });
                }
            }
        }
        out
    }

    /// Sends `frame` to `target`; the path it went on.
    fn send(&self, target: &Target, frame: Vec<u8>) -> Option<Via> {
        match target {
            Target::Direct(addr) => {
                let direct = self.running.direct.as_ref()?;
                let conn = direct.connect(*addr, Duration::from_secs(5)).ok()?;
                let via = Via::Direct {
                    conn,
                    ip: addr.ip(),
                };
                self.running.send_on(&via, frame).then_some(via)
            }
            Target::Relay { relay, address } => {
                let via = Via::Relay {
                    relay: relay.clone(),
                    peer: *address,
                };
                self.running.send_on(&via, frame).then_some(via)
            }
        }
    }

    /// Connects to `target` and asks for `rights`.
    pub fn connect(&self, target: &Fingerprint, rights: Rights) -> Result<Outgoing, DialError> {
        self.connect_as(target, rights, None)
    }

    /// [`Dialer::connect`] under a connection id reserved in the registry before
    /// (`Registry::reserve_id`).
    pub fn connect_as(
        &self,
        target: &Fingerprint,
        rights: Rights,
        reserved: Option<ConnectionId>,
    ) -> Result<Outgoing, DialError> {
        let peer = self.registry.peer(target).ok_or(DialError::NotPaired)?;
        let me = self.registry.identity().ok_or(DialError::NoIdentity)?;
        // Before anything goes out: the touch of the device's security key, if it has one.
        self.registry
            .confirm_outgoing(target)
            .map_err(DialError::SecurityKey)?;
        let targets = self.targets(target, &peer.secret);
        if targets.is_empty() {
            return Err(DialError::NoPath);
        }
        let (tx, rx) = mpsc::channel();
        let mut answered = None;
        let mut index = 0;
        for (i, t) in targets.iter().enumerate() {
            // A fresh handshake per path: message 1 is never sent twice.
            let (init, m1) = Initiator::start(&me, &peer.identity, &peer.secret, timestamp())
                .map_err(|_| DialError::Protocol)?;
            index = init.local_index();
            self.waiting
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(index, tx.clone());
            let Some(via) = self.send(t, m1) else {
                self.forget(index);
                continue;
            };
            if let Some(m2) = wait_for(&rx, HANDSHAKE_WAIT, |f| {
                FrameHeader::peek(f).is_ok_and(|h| h.kind == FrameKind::HandshakeResponse)
            }) {
                answered = Some((i, via, init, m2));
                break;
            }
            self.forget(index);
        }
        let Some((current, via, init, m2)) = answered else {
            return Err(DialError::NoAnswer);
        };
        let now = Instant::now();
        let fail = |e| {
            self.forget(index);
            e
        };
        let done = init
            .read_response(&m2, now)
            .map_err(|_| fail(DialError::Protocol))?;
        let mut session = done.session;
        if !self.running.send_on(&via, done.finish) {
            return Err(fail(DialError::NoAnswer));
        }
        let request = session
            .encrypt(&Control::AccessRequest { rights }.encode(), now)
            .map_err(|_| fail(DialError::Protocol))?;
        if !self.running.send_on(&via, request) {
            return Err(fail(DialError::NoAnswer));
        }
        let decision = loop {
            let Some(frame) = wait_for(&rx, DECISION_WAIT, |_| true) else {
                return Err(fail(DialError::NoAnswer));
            };
            match session.decrypt(&frame, Instant::now()) {
                Ok(Incoming::Data(d)) => match Control::decode(&d) {
                    Ok(Some(Control::AccessDecision { rights, expires_at })) => {
                        break (rights, expires_at)
                    }
                    _ => return Err(fail(DialError::Protocol)),
                },
                Ok(Incoming::Closed) => return Err(fail(DialError::Refused)),
                Ok(Incoming::Reply(f)) => {
                    self.running.send_on(&via, f);
                }
                // Rekeys and keepalives before the decision; frames that do not decrypt are
                // dropped (a relay cannot forge any).
                Ok(_) | Err(_) => {}
            }
        };
        let route = match &via {
            Via::Relay { relay, .. } => relay.clone(),
            Via::Direct { .. } => "direct".into(),
        };
        let Some(id) = self.registry.outgoing_as(
            reserved,
            &done.peer_identity,
            &route,
            decision.0,
            decision.1,
        ) else {
            if let Ok(f) = session.close(Instant::now()) {
                self.running.send_on(&via, f);
            }
            return Err(fail(DialError::Refused));
        };
        // It granted access, so it took the identity of message 1 (and pinned it).
        self.registry.knows_kem(target, me.public().kem.epoch);
        Ok(Outgoing {
            dialer: self.clone(),
            session,
            targets,
            current,
            via,
            rx,
            index,
            id,
            rights: decision.0,
            // A renewed KEM key under the same device key is routine (`Registry::renew_kem_key`).
            peer_key_changed: done.peer_identity.device != peer.identity.device,
            ended: false,
        })
    }

    fn forget(&self, index: u32) {
        self.waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&index);
    }
}

/// The payload of the next frame from `rx` that `accept` takes, within `wait`.
fn wait_for(
    rx: &mpsc::Receiver<Inbound>,
    wait: Duration,
    accept: impl Fn(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    let end = Instant::now() + wait;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let inbound = rx.recv_timeout(left).ok()?;
        if accept(&inbound.payload) {
            return Some(inbound.payload);
        }
    }
}

/// A connection to a paired device.
pub struct Outgoing {
    dialer: Dialer,
    session: Session,
    targets: Vec<Target>,
    current: usize,
    via: Via,
    rx: mpsc::Receiver<Inbound>,
    index: u32,
    id: ConnectionId,
    rights: Rights,
    /// The other device presented another device key than the pinned one (a valid rotation).
    peer_key_changed: bool,
    ended: bool,
}

impl Outgoing {
    /// The rights the other device granted (narrower after `RightsChanged`).
    pub fn rights(&self) -> Rights {
        self.rights
    }

    pub fn info(&self) -> patina_link::SessionInfo {
        self.session.info()
    }

    pub fn next_rekey_at(&self) -> Instant {
        self.session.next_rekey_at()
    }

    pub fn peer_key_changed(&self) -> bool {
        self.peer_key_changed
    }

    /// The path the session goes on now.
    pub fn via(&self) -> &Via {
        &self.via
    }

    /// The relay name or "direct".
    #[cfg(test)]
    pub fn route(&self) -> String {
        match &self.via {
            Via::Relay { relay, .. } => relay.clone(),
            Via::Direct { .. } => "direct".into(),
        }
    }

    /// Sends a frame on the current path, else on the next one that takes it.
    fn put(&mut self, frame: Vec<u8>) -> Result<(), DialError> {
        if self.dialer.running.send_on(&self.via, frame.clone()) {
            return Ok(());
        }
        for step in 1..=self.targets.len() {
            let i = (self.current + step) % self.targets.len();
            if let Some(via) = self.dialer.send(&self.targets[i], frame.clone()) {
                self.current = i;
                self.via = via;
                return Ok(());
            }
        }
        Err(DialError::NoPath)
    }

    /// Sends `data` to the other device.
    pub fn send(&mut self, data: &[u8]) -> Result<(), DialError> {
        self.check()?;
        let now = Instant::now();
        if self.session.needs_rekey(now) {
            if let Ok(f) = self.session.start_rekey(now) {
                self.put(f)?;
            }
        }
        let frame = self
            .session
            .encrypt(data, now)
            .map_err(|_| DialError::Ended)?;
        self.put(frame)
    }

    /// The next data from the other device, waiting at most `wait` (`Ok(None)`: nothing came).
    pub fn recv(&mut self, wait: Duration) -> Result<Option<Zeroizing<Vec<u8>>>, DialError> {
        let end = Instant::now() + wait;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            // In slices, so blocking and the emergency stop on this device count at once.
            let inbound = match self.rx.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(i) => i,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(self.end("paths stopped")),
            };
            match self.session.decrypt(&inbound.payload, Instant::now()) {
                Ok(Incoming::Data(d)) => match Control::decode(&d) {
                    Ok(Some(Control::RightsChanged { rights, expires_at })) => {
                        self.rights = rights;
                        self.dialer
                            .registry
                            .outgoing_changed(self.id, rights, expires_at);
                    }
                    Ok(Some(Control::Revoked)) => return Err(self.end("access taken back")),
                    Ok(Some(_)) => {}
                    _ => return Ok(Some(d)),
                },
                Ok(Incoming::Reply(f)) => self.put(f)?,
                Ok(Incoming::Closed) => return Err(self.end("closed by the other device")),
                Ok(Incoming::RekeyDone | Incoming::Nothing) => {}
                // A frame that does not decrypt (a replay, a stray frame) changes nothing.
                Err(_) => {}
            }
        }
    }

    /// Ends the connection when this device's registry took it back (blocked, emergency stop,
    /// expired).
    fn check(&mut self) -> Result<(), DialError> {
        if self.ended {
            return Err(DialError::Ended);
        }
        let id = self.id;
        if !self
            .dialer
            .registry
            .connections()
            .iter()
            .any(|c| c.id == id)
        {
            self.shut();
            return Err(DialError::Ended);
        }
        Ok(())
    }

    fn end(&mut self, why: &'static str) -> DialError {
        if !self.ended {
            self.ended = true;
            self.dialer.forget(self.index);
            self.dialer.registry.closed(self.id, why);
        }
        DialError::Ended
    }

    /// Closes the connection (also when it drops).
    pub fn close(mut self) {
        self.shut();
    }

    fn shut(&mut self) {
        if self.ended {
            return;
        }
        if let Ok(f) = self.session.close(Instant::now()) {
            let _ = self.put(f);
        }
        if let (Via::Direct { conn, .. }, Some(direct)) = (&self.via, &self.dialer.running.direct) {
            direct.close(*conn);
        }
        self.end("closed");
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        self.shut();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use patina_link::{
        Grant, PairingInitiator, PairingInvite, PairingResponder, SessionInfo, TrustLevel,
    };

    use super::*;
    use crate::remote::devices::access::tests::registry;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::paths::endpoint::tests::copy;
    use crate::remote::paths::endpoint::Service;
    use crate::remote::paths::policy::RemoteRules;
    use crate::remote::paths::pool::tests::{relays_with_keys, wait_for, FakeConnector, FakeNet};
    use crate::remote::paths::pool::RelayState;
    use crate::remote::paths::relays::DeviceRoute;
    use crate::remote::paths::remote_end::RemoteEnd;

    /// The PC (identity 0) and the laptop (identity 1), paired with each other for real; the
    /// laptop is an own device of the PC at `level`.
    pub(crate) fn paired(level: TrustLevel) -> (Registry, Registry) {
        let (pc, laptop) = (registry(), registry());
        pair(&pc, &laptop, level);
        (pc, laptop)
    }

    /// [`paired`] on the registries `pc` and `laptop`.
    pub(crate) fn pair(pc: &Registry, laptop: &Registry, level: TrustLevel) {
        let ids = identities();
        let invite = PairingInvite::new_short().unwrap();
        let responder = PairingResponder::new(invite.clone());
        let (initiator, p1) = PairingInitiator::start(invite).unwrap();
        let (wait, p2) = responder.accept(&ids[0], &p1).unwrap();
        let done = initiator.read_response(&ids[1], &p2).unwrap();
        let at_pc = wait.finish(&ids[0], &done.finish).unwrap();
        pc.install_identity(copy(0)).unwrap();
        laptop.install_identity(copy(1)).unwrap();
        let grant = |level: TrustLevel| Grant {
            level,
            rights: level.max_rights(),
            expires_at: None,
        };
        pc.store_pairing(&at_pc, "Laptop", grant(level)).unwrap();
        laptop
            .store_pairing(&done.record, "PC", grant(TrustLevel::Own))
            .unwrap();
    }

    /// Echoes data with a prefix; counts opened sessions.
    #[derive(Clone, Default)]
    struct Echo(Arc<Mutex<Vec<u32>>>);

    impl Service for Echo {
        fn opened(
            &mut self,
            session: u32,
            _info: &SessionInfo,
            _rights: Rights,
            _conn: ConnectionId,
            _via: &Via,
        ) {
            self.0.lock().unwrap().push(session);
        }
        fn data(&mut self, _session: u32, data: &[u8], _rights: Rights) -> Vec<Vec<u8>> {
            vec![[b"echo:".as_slice(), data].concat()]
        }
        fn poll(&mut self) -> Vec<(u32, Vec<u8>)> {
            Vec::new()
        }
        fn closed(&mut self, _session: u32) {}
    }

    fn start(
        net: &Arc<FakeNet>,
        names: &[&str],
        registry: Registry,
        reachable: bool,
        routes: Vec<DeviceRoute>,
    ) -> RemoteEnd {
        let (relays, store) = relays_with_keys(names);
        let paths = Paths {
            relays,
            devices: routes,
            reachable,
            ..Paths::default()
        };
        RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            registry,
            Box::new(Echo::default()),
            true,
            Arc::new(FakeConnector(Arc::clone(net))),
            store,
        )
        .unwrap()
    }

    /// Whether `end` is connected to all its relays and holds its contact addresses there. A
    /// device dialed before that is reported absent and not tried at that relay again for 10 s
    /// (pool.rs, `ABSENT_FOR`): wait for this on both sides before the first dial.
    pub(crate) fn up(end: &RemoteEnd) -> bool {
        end.dialer().running.pool.as_ref().is_some_and(|p| {
            p.status()
                .iter()
                .all(|(_, s)| matches!(s, RelayState::Connected { .. }))
        })
    }

    fn echo(link: &mut Outgoing, text: &[u8]) -> Vec<u8> {
        link.send(text).unwrap();
        link.recv(Duration::from_secs(10))
            .unwrap()
            .expect("an answer")
            .to_vec()
    }

    #[test]
    fn the_laptop_reaches_the_pc_over_a_relay_and_fails_over_when_it_dies() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        net.add("b", true);
        let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
        let pc_fp = identities()[0].fingerprint();
        let pc = start(&net, &["a", "b"], pc_registry.clone(), true, Vec::new());
        // The laptop is not reachable itself; it only dials, through a first, then b.
        let route = DeviceRoute {
            device: hex(&pc_fp.0),
            relays: vec!["a".into(), "b".into()],
            direct: None,
        };
        let laptop = start(
            &net,
            &["a", "b"],
            laptop_registry.clone(),
            false,
            vec![route],
        );
        let dialer = laptop.dialer();
        wait_for("both relays", || up(&pc) && up(&laptop));
        let mut link = None;
        wait_for("a connection", || {
            link = dialer.connect(&pc_fp, Rights::ALL).ok();
            link.is_some()
        });
        let mut link = link.unwrap();
        assert_eq!(link.rights(), Rights::ALL);
        assert_eq!(link.route(), "a");
        assert_eq!(echo(&mut link, b"one"), b"echo:one");
        assert_eq!(laptop_registry.connections().len(), 1);
        assert_eq!(pc_registry.connections().len(), 1);
        // Each side now knows that the other holds its current KEM key.
        let epoch = |i: usize| identities()[i].public().kem.epoch;
        assert_eq!(laptop_registry.kem_known(&pc_fp), epoch(1));
        assert_eq!(
            pc_registry.kem_known(&identities()[1].fingerprint()),
            epoch(0)
        );

        net.kill("a");
        // The next frame goes through b; the session goes on.
        let mut answer = None;
        wait_for("failover", || {
            if link.send(b"two").is_err() {
                return false;
            }
            answer = link.recv(Duration::from_millis(500)).unwrap();
            answer.is_some()
        });
        assert_eq!(answer.unwrap().as_slice(), b"echo:two");
        assert_eq!(link.route(), "b");

        // Blocking the laptop on the PC ends the session at once.
        pc_registry.set_blocked(&identities()[1].fingerprint(), true);
        let ended = loop {
            match link.recv(Duration::from_secs(10)) {
                Ok(Some(_)) => continue,
                Ok(None) => break None,
                Err(e) => break Some(e),
            }
        };
        assert_eq!(ended, Some(DialError::Ended));
        assert!(laptop_registry.connections().is_empty());
    }

    #[test]
    fn a_renewed_kem_key_is_learned_without_a_warning() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
        let pc_fp = identities()[0].fingerprint();
        let mut renewed = copy(0);
        renewed.rotate_kem_key(crate::clock::now_secs()).unwrap();
        let public = renewed.public().clone();
        pc_registry.install_identity(renewed).unwrap();
        let pc = start(&net, &["a"], pc_registry, true, Vec::new());
        let laptop = start(&net, &["a"], laptop_registry.clone(), false, Vec::new());
        let dialer = laptop.dialer();
        wait_for("the relay", || up(&pc) && up(&laptop));
        let mut link = None;
        wait_for("a connection", || {
            link = dialer.connect(&pc_fp, Rights::ALL).ok();
            link.is_some()
        });
        // Same device key: nothing to warn about; the new KEM key is pinned.
        assert!(!link.unwrap().peer_key_changed());
        assert_eq!(laptop_registry.peer(&pc_fp).unwrap().identity, public);
    }

    #[test]
    fn an_unpaired_or_unreachable_device_gets_no_session() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        let (pc_registry, laptop_registry) = paired(TrustLevel::Own);
        let pc_fp = identities()[0].fingerprint();
        // The PC is not reachable: it holds no contact address and answers nothing.
        let _pc = start(&net, &["a"], pc_registry, false, Vec::new());
        let laptop = start(&net, &["a"], laptop_registry.clone(), false, Vec::new());
        let dialer = laptop.dialer();
        wait_for("the laptop's relay", || {
            laptop
                .dialer()
                .running
                .pool
                .as_ref()
                .is_some_and(|p| p.address("a").is_some())
        });
        let started = Instant::now();
        assert_eq!(
            dialer.connect(&pc_fp, Rights::ALL).err(),
            Some(DialError::NoAnswer)
        );
        assert!(started.elapsed() >= HANDSHAKE_WAIT - Duration::from_secs(1));
        // A device that is not paired is not even tried.
        assert_eq!(
            dialer
                .connect(&identities()[2].fingerprint(), Rights::ALL)
                .err(),
            Some(DialError::NotPaired)
        );
        assert!(laptop_registry.connections().is_empty());
    }

    #[test]
    fn a_trusted_device_gets_what_the_user_of_the_other_device_grants() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        let (pc_registry, laptop_registry) = paired(TrustLevel::Trusted);
        let pc_fp = identities()[0].fingerprint();
        let pc = start(&net, &["a"], pc_registry.clone(), true, Vec::new());
        let laptop = start(&net, &["a"], laptop_registry, false, Vec::new());
        let dialer = laptop.dialer();
        wait_for("the relay", || up(&pc) && up(&laptop));
        let answering = std::thread::spawn(move || {
            wait_for("the question", || !pc_registry.questions().is_empty());
            let q = pc_registry.questions().pop().unwrap();
            pc_registry.answer(q.id, Some(Rights::VIEW));
        });
        let mut link = None;
        wait_for("a connection", || {
            link = dialer
                .connect(&pc_fp, Rights::VIEW.union(Rights::TYPE))
                .ok();
            link.is_some()
        });
        answering.join().unwrap();
        assert_eq!(link.unwrap().rights(), Rights::VIEW);
    }
}
