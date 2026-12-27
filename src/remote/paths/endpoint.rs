// SPDX-License-Identifier: GPL-3.0-or-later
//! The responder side of the end-to-end protocol on Patina's paths: it reads the frames that
//! arrive by any path (relays, direct), runs the handshake as responder, keeps the sessions
//! and hands their data to a [`Service`]. Who may connect is never decided here: the
//! [`Gatekeeper`] (the device store of the devices part) answers for every handshake, and an
//! unknown or blocked device, a frame that does not decrypt, a replay or a malformed frame gets
//! **no answer at all**. A path that keeps sending such frames is braked.
//!
//! The endpoint is a plain state machine ([`Endpoint::handle`] returns [`Action`]s); the
//! thread that runs it with the real paths is [`run`]. Sessions follow their peer from path to
//! path (the last path a frame authenticated on is the way back), so a relay failover on either
//! side does not end them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use patina_link::frame::FrameHeader;
use patina_link::{
    DeviceIdentity, Fingerprint, FrameKind, Incoming, KnownPeer, PublicIdentity, Responder, Rights,
    Session, SessionInfo,
};
use zeroize::Zeroizing;

use super::direct::Direct;
use super::pool::Pool;
use super::{Inbound, Via};

/// A handshake that did not finish within this long is forgotten.
const PENDING_FOR: Duration = Duration::from_secs(15);
/// Most handshakes waiting for their third message.
const MAX_PENDING: usize = 64;
/// Most sessions at once.
const MAX_SESSIONS: usize = 64;
/// Failures from one path within [`BRAKE_WINDOW`] before its frames are dropped unread.
const BRAKE_AFTER: usize = 8;
const BRAKE_WINDOW: Duration = Duration::from_secs(60);

/// The device store, as the endpoint needs it (the devices part implements it).
pub trait Gatekeeper: Send + Sync {
    /// A paired, unblocked device by fingerprint; `None` for unknown or blocked devices (then
    /// nothing is answered).
    fn lookup(&self, device: &Fingerprint) -> Option<KnownPeer>;
    /// A handshake of `peer` was accepted: keep its timestamp (replay protection) and its
    /// identity when it rotated a key.
    fn accepted(&self, peer: &PublicIdentity, timestamp: u64);
    /// After the key confirmation: what the peer may do now. `attended`: somebody is at the
    /// window and can confirm a trusted device; the session service with the window closed
    /// passes `false`, so only own devices get in then. `None`: refused, the session ends.
    fn admit(&self, peer: &Fingerprint, attended: bool) -> Option<Rights>;
    /// The rights `peer` has now (checked again every second and on every frame, so blocking,
    /// a narrower grant or its end take effect at once). `None`: blocked or ended.
    fn rights(&self, peer: &Fingerprint) -> Option<Rights>;
}

/// What runs inside the sessions (the persistent shells, live sharing).
pub trait Service: Send {
    /// A session opened.
    fn opened(&mut self, session: u32, info: &SessionInfo, rights: Rights);
    /// Data of a session; returns the answers to send back.
    fn data(&mut self, session: u32, data: &[u8], rights: Rights) -> Vec<Vec<u8>>;
    /// Data the service wants to send on its own (shell output), by session.
    fn poll(&mut self) -> Vec<(u32, Vec<u8>)>;
    /// A session ended (closed by the peer, revoked, expired, emergency stop).
    fn closed(&mut self, session: u32);
}

/// What the caller has to do after [`Endpoint::handle`].
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Send this frame back on this path.
    Send {
        via: Via,
        frame: Vec<u8>,
    },
    /// The peer on this path authenticated (the direct path stops its unconfirmed timer).
    Confirm(Via),
    Opened {
        session: u32,
        info: SessionInfo,
        rights: Rights,
    },
    Data {
        session: u32,
        data: Zeroizing<Vec<u8>>,
        rights: Rights,
    },
    Closed {
        session: u32,
    },
}

struct Pending {
    responder: Responder,
    via: Via,
    since: Instant,
}

struct Peer {
    session: Session,
    via: Via,
    device: Fingerprint,
    rights: Rights,
}

/// The key a path is braked by: a relay peer address, or a direct connection.
fn brake_key(via: &Via) -> Via {
    via.clone()
}

/// The responder state of this device.
pub struct Endpoint {
    identity: DeviceIdentity,
    gate: Arc<dyn Gatekeeper>,
    attended: bool,
    pending: HashMap<u32, Pending>,
    sessions: HashMap<u32, Peer>,
    failures: HashMap<Via, Vec<Instant>>,
}

impl Endpoint {
    pub fn new(identity: DeviceIdentity, gate: Arc<dyn Gatekeeper>, attended: bool) -> Self {
        Self {
            identity,
            gate,
            attended,
            pending: HashMap::new(),
            sessions: HashMap::new(),
            failures: HashMap::new(),
        }
    }

    fn braked(&mut self, via: &Via) -> bool {
        let list = self.failures.entry(brake_key(via)).or_default();
        list.retain(|t| t.elapsed() < BRAKE_WINDOW);
        list.len() >= BRAKE_AFTER
    }

    fn fail(&mut self, via: &Via) {
        self.failures
            .entry(brake_key(via))
            .or_default()
            .push(Instant::now());
    }

    /// The open sessions: index, peer, rights, path.
    pub fn sessions(&self) -> Vec<(u32, Fingerprint, Rights, Via)> {
        let mut list: Vec<_> = self
            .sessions
            .iter()
            .map(|(i, p)| (*i, p.device, p.rights, p.via.clone()))
            .collect();
        list.sort_by_key(|(i, ..)| *i);
        list
    }

    /// Reads one frame that arrived on `inbound.via`.
    pub fn handle(&mut self, inbound: Inbound, now: Instant) -> Vec<Action> {
        let Inbound { via, payload } = inbound;
        if self.braked(&via) {
            return Vec::new();
        }
        let header = match FrameHeader::peek(&payload) {
            Ok(h) => h,
            Err(_) => {
                self.fail(&via);
                return Vec::new();
            }
        };
        let actions = match header.kind {
            FrameKind::HandshakeInit if header.receiver == 0 => self.init(&via, &payload),
            FrameKind::HandshakeFinish => self.finish(&via, header.receiver, &payload, now),
            FrameKind::Transport => self.transport(&via, header.receiver, &payload, now),
            // Pairing runs on its own rendezvous addresses (the devices part); responses are
            // never for a responder.
            _ => None,
        };
        match actions {
            Some(actions) => actions,
            None => {
                self.fail(&via);
                Vec::new()
            }
        }
    }

    fn init(&mut self, via: &Via, frame: &[u8]) -> Option<Vec<Action>> {
        self.expire(Instant::now());
        if self.pending.len() >= MAX_PENDING || self.sessions.len() >= MAX_SESSIONS {
            return None;
        }
        let gate = Arc::clone(&self.gate);
        // Any error: no answer at all (patina-link's rule for message 1).
        let (responder, reply) =
            Responder::accept(&self.identity, frame, |fp| gate.lookup(fp)).ok()?;
        self.pending.insert(
            responder.local_index(),
            Pending {
                responder,
                via: via.clone(),
                since: Instant::now(),
            },
        );
        Some(vec![Action::Send {
            via: via.clone(),
            frame: reply,
        }])
    }

    fn finish(&mut self, via: &Via, index: u32, frame: &[u8], now: Instant) -> Option<Vec<Action>> {
        let pending = self.pending.remove(&index)?;
        if pending.via != *via {
            // Message 3 must come the way message 1 came; keep waiting for it there.
            self.pending.insert(index, pending);
            return None;
        }
        let peer_identity = pending.responder.peer().clone();
        let timestamp = pending.responder.timestamp();
        let session = pending.responder.finish(frame, now).ok()?;
        self.gate.accepted(&peer_identity, timestamp);
        let device = peer_identity.fingerprint();
        let mut actions = vec![Action::Confirm(via.clone())];
        let Some(rights) = self.gate.admit(&device, self.attended) else {
            // Authenticated but not admitted: the peer learns that the session is closed.
            let mut session = session;
            if let Ok(f) = session.close(now) {
                actions.push(Action::Send {
                    via: via.clone(),
                    frame: f,
                });
            }
            return Some(actions);
        };
        let info = session.info();
        self.sessions.insert(
            index,
            Peer {
                session,
                via: via.clone(),
                device,
                rights,
            },
        );
        actions.push(Action::Opened {
            session: index,
            info,
            rights,
        });
        Some(actions)
    }

    fn transport(
        &mut self,
        via: &Via,
        index: u32,
        frame: &[u8],
        now: Instant,
    ) -> Option<Vec<Action>> {
        let peer = self.sessions.get_mut(&index)?;
        let incoming = peer.session.decrypt(frame, now).ok()?;
        // Authenticated: this is the way back from now on.
        if peer.via != *via {
            peer.via = via.clone();
        }
        let mut actions = Vec::new();
        match incoming {
            Incoming::Data(data) => {
                let Some(rights) = self.gate.rights(&peer.device) else {
                    return Some(self.end(index, now));
                };
                peer.rights = rights;
                actions.push(Action::Data {
                    session: index,
                    data,
                    rights,
                });
            }
            Incoming::Reply(f) => actions.push(Action::Send {
                via: via.clone(),
                frame: f,
            }),
            Incoming::RekeyDone | Incoming::Nothing => {}
            Incoming::Closed => {
                self.sessions.remove(&index);
                actions.push(Action::Closed { session: index });
            }
        }
        Some(actions)
    }

    /// Ends a session: tells the peer and forgets the keys.
    fn end(&mut self, index: u32, now: Instant) -> Vec<Action> {
        let Some(mut peer) = self.sessions.remove(&index) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if let Ok(f) = peer.session.close(now) {
            actions.push(Action::Send {
                via: peer.via,
                frame: f,
            });
        }
        actions.push(Action::Closed { session: index });
        actions
    }

    /// Seals `data` for `session`: the frame and its path.
    pub fn seal(&mut self, session: u32, data: &[u8], now: Instant) -> Option<Action> {
        let peer = self.sessions.get_mut(&session)?;
        let frame = peer.session.encrypt(data, now).ok()?;
        Some(Action::Send {
            via: peer.via.clone(),
            frame,
        })
    }

    fn expire(&mut self, now: Instant) {
        self.pending
            .retain(|_, p| now.saturating_duration_since(p.since) < PENDING_FOR);
    }

    /// Once a second: forgets stale handshakes, starts key updates that are due, and ends
    /// sessions whose device was blocked or whose grant ended.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        self.expire(now);
        let mut actions = Vec::new();
        let indexes: Vec<u32> = self.sessions.keys().copied().collect();
        for index in indexes {
            let Some(peer) = self.sessions.get_mut(&index) else {
                continue;
            };
            match self.gate.rights(&peer.device) {
                None => {
                    actions.extend(self.end(index, now));
                    continue;
                }
                Some(r) => peer.rights = r,
            }
            if peer.session.is_closed() {
                self.sessions.remove(&index);
                actions.push(Action::Closed { session: index });
                continue;
            }
            if peer.session.needs_rekey(now) {
                if let Ok(f) = peer.session.start_rekey(now) {
                    actions.push(Action::Send {
                        via: peer.via.clone(),
                        frame: f,
                    });
                }
            }
        }
        actions
    }

    /// Emergency stop: ends every session and forgets every pending handshake.
    pub fn close_all(&mut self, now: Instant) -> Vec<Action> {
        self.pending.clear();
        let indexes: Vec<u32> = self.sessions.keys().copied().collect();
        indexes.into_iter().flat_map(|i| self.end(i, now)).collect()
    }
}

/// The paths the runner sends on.
pub struct Paths {
    pub pool: Option<Pool>,
    pub direct: Option<Direct>,
}

impl Paths {
    fn send(&self, via: &Via, frame: Vec<u8>) {
        let sent = match via {
            Via::Relay { relay, peer } => self
                .pool
                .as_ref()
                .is_some_and(|p| p.send_via(relay, peer, frame).is_ok()),
            Via::Direct { conn } => self
                .direct
                .as_ref()
                .is_some_and(|d| d.send(*conn, &frame).is_ok()),
        };
        if !sent {
            log::debug!("remote: a frame could not be sent on its path");
        }
    }

    fn confirm(&self, via: &Via) {
        if let (Via::Direct { conn }, Some(d)) = (via, &self.direct) {
            d.confirm(*conn);
        }
    }
}

/// Seconds since the Unix epoch (grants are in these).
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Runs `endpoint` with `paths` and `service` until `stop` is set: frames from `inbound`, the
/// service's output, ticks. Ends every session when it stops.
pub fn run(
    mut endpoint: Endpoint,
    paths: Paths,
    inbound: mpsc::Receiver<Inbound>,
    service: &mut dyn Service,
    stop: &AtomicBool,
) {
    let mut last_tick = Instant::now();
    let apply = |actions: Vec<Action>, endpoint: &mut Endpoint, service: &mut dyn Service| {
        let mut queue = actions;
        while !queue.is_empty() {
            let mut next = Vec::new();
            for action in queue {
                match action {
                    Action::Send { via, frame } => paths.send(&via, frame),
                    Action::Confirm(via) => paths.confirm(&via),
                    Action::Opened {
                        session,
                        info,
                        rights,
                    } => service.opened(session, &info, rights),
                    Action::Data {
                        session,
                        data,
                        rights,
                    } => {
                        for answer in service.data(session, &data, rights) {
                            next.extend(endpoint.seal(session, &answer, Instant::now()));
                        }
                    }
                    Action::Closed { session } => service.closed(session),
                }
            }
            queue = next;
        }
    };
    while !stop.load(Ordering::SeqCst) {
        match inbound.recv_timeout(Duration::from_millis(10)) {
            Ok(frame) => {
                let actions = endpoint.handle(frame, Instant::now());
                apply(actions, &mut endpoint, service);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let out: Vec<Action> = service
            .poll()
            .into_iter()
            .filter_map(|(s, data)| endpoint.seal(s, &data, Instant::now()))
            .collect();
        apply(out, &mut endpoint, service);
        if last_tick.elapsed() >= Duration::from_secs(1) {
            last_tick = Instant::now();
            let actions = endpoint.tick(last_tick);
            apply(actions, &mut endpoint, service);
        }
    }
    let actions = endpoint.close_all(Instant::now());
    apply(actions, &mut endpoint, service);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use patina_link::{Initiator, PairSecret};

    use super::*;

    /// A device store in memory.
    pub(crate) struct FakeGate {
        pub(crate) peers: Mutex<HashMap<Fingerprint, (KnownPeer, Option<Rights>, bool)>>,
    }

    impl FakeGate {
        pub(crate) fn new() -> Self {
            Self {
                peers: Mutex::new(HashMap::new()),
            }
        }

        /// `own`: admitted without anybody at the window.
        pub(crate) fn pair(
            &self,
            peer: &PublicIdentity,
            secret: &PairSecret,
            rights: Rights,
            own: bool,
        ) {
            self.peers.lock().unwrap().insert(
                peer.fingerprint(),
                (
                    KnownPeer {
                        identity: peer.clone(),
                        secret: PairSecret::from_bytes(secret.as_bytes()),
                        last_timestamp: 0,
                    },
                    Some(rights),
                    own,
                ),
            );
        }

        pub(crate) fn block(&self, peer: &Fingerprint) {
            self.peers.lock().unwrap().get_mut(peer).unwrap().1 = None;
        }
    }

    impl Gatekeeper for FakeGate {
        fn lookup(&self, device: &Fingerprint) -> Option<KnownPeer> {
            let peers = self.peers.lock().unwrap();
            let (known, rights, _) = peers.get(device)?;
            rights.map(|_| known.clone())
        }

        fn accepted(&self, peer: &PublicIdentity, timestamp: u64) {
            if let Some(p) = self.peers.lock().unwrap().get_mut(&peer.fingerprint()) {
                p.0.last_timestamp = timestamp;
            }
        }

        fn admit(&self, peer: &Fingerprint, attended: bool) -> Option<Rights> {
            let peers = self.peers.lock().unwrap();
            let (_, rights, own) = peers.get(peer)?;
            if *own || attended {
                *rights
            } else {
                None
            }
        }

        fn rights(&self, peer: &Fingerprint) -> Option<Rights> {
            self.peers.lock().unwrap().get(peer)?.1
        }
    }

    pub(crate) fn identity() -> DeviceIdentity {
        DeviceIdentity::generate(unix_now()).unwrap()
    }

    fn via() -> Via {
        Via::Relay {
            relay: "r".into(),
            peer: [5; 16],
        }
    }

    fn sends(actions: &[Action]) -> Vec<Vec<u8>> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Send { frame, .. } => Some(frame.clone()),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn rights_all() -> Rights {
        Rights::ALL
    }

    /// A target, a paired laptop and a stranger.
    pub(crate) struct World {
        pub(crate) target: DeviceIdentity,
        pub(crate) laptop: DeviceIdentity,
        pub(crate) stranger: DeviceIdentity,
        pub(crate) secret: PairSecret,
        pub(crate) gate: Arc<FakeGate>,
    }

    pub(crate) fn world(own: bool) -> World {
        let (target, laptop, stranger) = (identity(), identity(), identity());
        let secret = PairSecret::from_bytes(&[7; 32]);
        let gate = Arc::new(FakeGate::new());
        gate.pair(laptop.public(), &secret, rights_all(), own);
        World {
            target,
            laptop,
            stranger,
            secret,
            gate,
        }
    }

    /// Runs a handshake of `from` against `endpoint`; the initiator's session if it opened.
    fn connect(
        endpoint: &mut Endpoint,
        from: &DeviceIdentity,
        to: &PublicIdentity,
        secret: &PairSecret,
        via: &Via,
        timestamp: u64,
    ) -> (Option<Session>, Vec<Action>) {
        let now = Instant::now();
        let (init, m1) = Initiator::start(from, to, secret, timestamp).unwrap();
        let actions = endpoint.handle(
            Inbound {
                via: via.clone(),
                payload: m1,
            },
            now,
        );
        let Some(m2) = sends(&actions).pop() else {
            return (None, actions);
        };
        let done = init.read_response(&m2, now).unwrap();
        let actions = endpoint.handle(
            Inbound {
                via: via.clone(),
                payload: done.finish,
            },
            now,
        );
        (Some(done.session), actions)
    }

    #[test]
    fn a_paired_device_connects_and_its_data_reaches_the_service() {
        let w = world(true);
        let mut ep = Endpoint::new(w.target, w.gate.clone(), false);
        let to = ep.identity.public().clone();
        let (session, actions) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 1);
        let mut session = session.unwrap();
        assert!(matches!(actions[0], Action::Confirm(_)));
        let Action::Opened {
            session: index,
            ref info,
            rights,
        } = actions[1]
        else {
            panic!("{actions:?}")
        };
        assert_eq!(info.peer, w.laptop.fingerprint());
        assert_eq!(rights, rights_all());
        let now = Instant::now();
        // Data arrives, now by another relay: the way back follows it.
        let other = Via::Relay {
            relay: "s".into(),
            peer: [6; 16],
        };
        let f = session.encrypt(b"ls\n", now).unwrap();
        let actions = ep.handle(
            Inbound {
                via: other.clone(),
                payload: f.clone(),
            },
            now,
        );
        assert!(
            matches!(&actions[0], Action::Data { data, .. } if data.as_slice() == b"ls\n"),
            "{actions:?}"
        );
        assert_eq!(ep.sessions()[0].3, other);
        // The same frame again: a replay, no answer, no data.
        assert!(ep
            .handle(
                Inbound {
                    via: other.clone(),
                    payload: f
                },
                now
            )
            .is_empty());
        // An answer goes back on the new path and decrypts at the laptop.
        let Some(Action::Send { via: back, frame }) = ep.seal(index, b"out", now) else {
            panic!()
        };
        assert_eq!(back, other);
        assert!(matches!(
            session.decrypt(&frame, now).unwrap(),
            Incoming::Data(d) if d.as_slice() == b"out"
        ));
    }

    #[test]
    fn unknown_devices_and_garbage_get_no_answer_and_are_braked() {
        let w = world(true);
        let mut ep = Endpoint::new(w.target, w.gate.clone(), false);
        let to = ep.identity.public().clone();
        let stranger_via = Via::Relay {
            relay: "r".into(),
            peer: [9; 16],
        };
        let (session, actions) = connect(&mut ep, &w.stranger, &to, &w.secret, &stranger_via, 1);
        assert!(session.is_none());
        assert!(actions.is_empty(), "{actions:?}");
        for junk in [vec![], vec![1u8, 1, 0, 0, 0, 0], vec![0xff; 40]] {
            assert!(ep
                .handle(
                    Inbound {
                        via: stranger_via.clone(),
                        payload: junk
                    },
                    Instant::now()
                )
                .is_empty());
        }
        // After enough failures even a paired device on that path is not read any more.
        for _ in 0..BRAKE_AFTER {
            ep.handle(
                Inbound {
                    via: stranger_via.clone(),
                    payload: vec![0; 3],
                },
                Instant::now(),
            );
        }
        let (session, _) = connect(&mut ep, &w.laptop, &to, &w.secret, &stranger_via, 2);
        assert!(session.is_none());
        // On its own path it still connects.
        let (session, _) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 3);
        assert!(session.is_some());
        // A replayed handshake timestamp (not above the last accepted one) gets no answer.
        let (session, actions) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 3);
        assert!(session.is_none() && actions.is_empty());
    }

    #[test]
    fn a_trusted_device_needs_somebody_at_the_window() {
        let w = world(false);
        let mut closed_window = Endpoint::new(w.target, w.gate.clone(), false);
        let to = closed_window.identity.public().clone();
        let (session, actions) = connect(&mut closed_window, &w.laptop, &to, &w.secret, &via(), 1);
        // Authenticated, so it learns that the session is closed, and nothing opened.
        let mut session = session.unwrap();
        let Some(Action::Send { frame, .. }) =
            actions.iter().find(|a| matches!(a, Action::Send { .. }))
        else {
            panic!("{actions:?}")
        };
        assert_eq!(
            session.decrypt(frame, Instant::now()).unwrap(),
            Incoming::Closed
        );
        assert!(!actions.iter().any(|a| matches!(a, Action::Opened { .. })));
        assert!(closed_window.sessions().is_empty());
        // With somebody at the window (who confirms it, the devices part) it gets in.
        let w = world(false);
        let mut attended = Endpoint::new(w.target, w.gate.clone(), true);
        let to = attended.identity.public().clone();
        let (s, _) = connect(&mut attended, &w.laptop, &to, &w.secret, &via(), 1);
        assert!(s.is_some());
        assert_eq!(attended.sessions().len(), 1);
    }

    #[test]
    fn blocking_ends_running_sessions_at_once() {
        let w = world(true);
        let mut ep = Endpoint::new(w.target, w.gate.clone(), false);
        let to = ep.identity.public().clone();
        let (session, _) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 1);
        let mut session = session.unwrap();
        w.gate.block(&w.laptop.fingerprint());
        // The next frame of the blocked device ends the session instead of reaching the service.
        let now = Instant::now();
        let f = session.encrypt(b"x", now).unwrap();
        let actions = ep.handle(
            Inbound {
                via: via(),
                payload: f,
            },
            now,
        );
        assert!(actions.iter().any(|a| matches!(a, Action::Closed { .. })));
        assert!(!actions.iter().any(|a| matches!(a, Action::Data { .. })));
        let frame = sends(&actions).pop().unwrap();
        assert_eq!(session.decrypt(&frame, now).unwrap(), Incoming::Closed);
        assert!(ep.sessions().is_empty());
        // And a new handshake gets no answer.
        let (s, actions) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 2);
        assert!(s.is_none() && actions.is_empty());
    }

    #[test]
    fn the_emergency_stop_ends_everything() {
        let w = world(true);
        let mut ep = Endpoint::new(w.target, w.gate.clone(), false);
        let to = ep.identity.public().clone();
        let (session, _) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 1);
        assert!(session.is_some());
        let actions = ep.close_all(Instant::now());
        assert_eq!(sends(&actions).len(), 1);
        assert!(ep.sessions().is_empty());
        // tick() ends a session whose rights went away, too.
        let (session, _) = connect(&mut ep, &w.laptop, &to, &w.secret, &via(), 2);
        assert!(session.is_some());
        w.gate.block(&w.laptop.fingerprint());
        let actions = ep.tick(Instant::now());
        assert!(actions.iter().any(|a| matches!(a, Action::Closed { .. })));
    }
}
