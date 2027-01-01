// SPDX-License-Identifier: GPL-3.0-or-later
//! The responder side of the end-to-end protocol on Patina's paths: it reads the frames that
//! arrive by any path (relays, direct), runs the handshake as responder, keeps the sessions
//! and hands their data to a [`Service`]. Who may connect is never decided here: the devices
//! part's [`Registry`] (its [`AccessGate`]) answers for every handshake, in this order:
//!
//! 1. `may_try(source)` before a handshake frame from a source is read (the brake); transport
//!    frames are never braked and never count against their source: those of an established
//!    session always get through, the others are dropped without any work,
//! 2. `lookup` inside `Responder::accept`: an unknown, blocked or expired device fails the
//!    handshake, and then, as for a frame that does not decrypt, a replay or a malformed frame,
//!    `failed(source)` is called and **nothing is answered**,
//! 3. after the key confirmation the initiator's first message must be its `AccessRequest`;
//!    `admit` grants, asks the user of this device (a [`Ticket`], polled here), or refuses;
//!    the answer goes back as `AccessDecision`,
//! 4. every frame that acts asks `Registry::rights` anew, and the registry's
//!    [`ConnectionControl`] calls (blocking, narrower rights, expiry, the emergency stop) reach
//!    the session at once through [`Controls`].
//!
//! Frames for this device's own outgoing handshakes and sessions (`outgoing.rs`) arrive on the
//! same paths; they are recognised by their receiver index and handed over undecrypted.
//!
//! The source of a frame (for the brake) is the peer's relay address, or its IP address on the
//! direct path. The endpoint is a plain state machine ([`Endpoint::handle`] returns
//! [`Action`]s); the thread that runs it with the real paths is [`run`]. Sessions follow their
//! peer from path to path (the last path a frame authenticated on is the way back), so a relay
//! failover on either side does not end them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use patina_link::frame::FrameHeader;
use patina_link::{
    Control, FrameKind, Incoming, PublicIdentity, Responder, Rights, Session, SessionInfo,
};
use zeroize::Zeroizing;

use super::direct::Direct;
use super::pool::Pool;
use super::{Inbound, Via};
use crate::remote::devices::access::{
    AccessGate, Admission, Admitted, ConnectionControl, ConnectionId, Ending, Registry, Ticket,
};

/// A handshake that did not finish within this long is forgotten (its messages are about
/// 45 KB each; slow links included).
const PENDING_FOR: Duration = Duration::from_secs(60);
/// An authenticated peer must send its `AccessRequest` within this long.
const REQUEST_FOR: Duration = Duration::from_secs(30);
/// Most handshakes and sessions waiting at once.
const MAX_PENDING: usize = 64;
/// Most sessions at once.
const MAX_SESSIONS: usize = 64;

/// What runs inside the sessions (the persistent shells, live sharing).
pub trait Service: Send {
    /// A session opened: the registry's connection `conn`, first on path `via`.
    fn opened(
        &mut self,
        session: u32,
        info: &SessionInfo,
        rights: Rights,
        conn: ConnectionId,
        via: &Via,
    );
    /// Data of a session; returns the answers to send back.
    fn data(&mut self, session: u32, data: &[u8], rights: Rights) -> Vec<Vec<u8>>;
    /// Data the service wants to send on its own (shell output), by session.
    fn poll(&mut self) -> Vec<(u32, Vec<u8>)>;
    /// A session ended (closed by the peer, revoked, expired, emergency stop).
    fn closed(&mut self, session: u32);
    /// The rights of a session's connection were narrowed (it stays open).
    fn rights_changed(&mut self, _session: u32, _rights: Rights) {}
    /// An authenticated frame of an open session came on another path (failover): the way
    /// back and the path shown from now on.
    fn moved(&mut self, _session: u32, _via: &Via) {}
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
    /// The last session on this direct connection of a peer ended: close the connection (else
    /// a refused, revoked or blocked device could keep it, and the direct path's slots, open).
    Drop(Via),
    Opened {
        session: u32,
        info: SessionInfo,
        rights: Rights,
        conn: ConnectionId,
        via: Via,
    },
    Data {
        session: u32,
        data: Zeroizing<Vec<u8>>,
        rights: Rights,
    },
    Closed {
        session: u32,
    },
    /// The rights of an open session were narrowed: tell the service.
    Rights {
        session: u32,
        rights: Rights,
    },
    /// An authenticated frame of an open session came on another path: tell the service.
    Moved {
        session: u32,
        via: Via,
    },
}

/// What the registry asked for, delivered to the endpoint's thread.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    End(ConnectionId),
    Rights(ConnectionId, Rights, Option<u64>),
}

/// The endpoint's [`ConnectionControl`]: queues what the registry says (it must not block)
/// for the endpoint's thread.
pub struct Controls {
    tx: Mutex<mpsc::Sender<Command>>,
}

impl ConnectionControl for Controls {
    fn end(&self, id: ConnectionId, _why: Ending) {
        let _ = self.tx.lock().unwrap().send(Command::End(id));
    }

    fn rights_changed(&self, id: ConnectionId, rights: Rights, expires_at: Option<u64>) {
        let _ = self
            .tx
            .lock()
            .unwrap()
            .send(Command::Rights(id, rights, expires_at));
    }
}

struct Pending {
    responder: Responder,
    via: Via,
    since: Instant,
    /// The epoch of this device's KEM key the initiator used, if it was the current one.
    kem: Option<u32>,
}

/// Where an authenticated session stands.
enum Stage {
    /// Waiting for the peer's `AccessRequest`.
    Request {
        peer: PublicIdentity,
        timestamp: u64,
    },
    /// Waiting for the user of this device.
    Asking(Ticket),
    /// Let in.
    Open(ConnectionId),
}

struct Peer {
    session: Session,
    via: Via,
    since: Instant,
    stage: Stage,
}

/// The source bytes of a path for the brake.
fn source(via: &Via) -> Vec<u8> {
    match via {
        Via::Relay { peer, .. } => peer.to_vec(),
        Via::Direct { ip, .. } => match ip {
            std::net::IpAddr::V4(a) => a.octets().to_vec(),
            std::net::IpAddr::V6(a) => a.octets().to_vec(),
        },
    }
}

/// The route of a path for the evidence log.
fn route(via: &Via) -> String {
    match via {
        Via::Relay { relay, .. } => relay.clone(),
        Via::Direct { .. } => "direct".into(),
    }
}

/// The receiver indexes of this device's outgoing handshakes and sessions, with where their
/// frames go.
pub type Waiting = Arc<Mutex<HashMap<u32, mpsc::Sender<Inbound>>>>;

/// The responder state of this device.
pub struct Endpoint {
    registry: Registry,
    pending: HashMap<u32, Pending>,
    sessions: HashMap<u32, Peer>,
    commands: mpsc::Receiver<Command>,
    /// Someone can answer the registry's questions (the window). The session service cannot:
    /// a device that would have to be confirmed is refused at once, and the endpoint runs the
    /// registry's timer itself.
    attended: bool,
    /// Whether handshakes are answered at all (the user's "reachable" switch); without it only
    /// outgoing connections work.
    answering: bool,
    outgoing: Waiting,
    /// What this endpoint registered in the registry; taken out again when it drops.
    control: Arc<dyn ConnectionControl>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.registry.remove_control(&self.control);
    }
}

impl Endpoint {
    /// The endpoint for `registry` (registers its [`Controls`] there); `None` while the
    /// registry has no device identity (not set up, or the keyring is locked).
    pub fn new(registry: Registry, attended: bool) -> Option<Self> {
        registry.identity()?;
        let (tx, commands) = mpsc::channel();
        let control: Arc<dyn ConnectionControl> = Arc::new(Controls { tx: Mutex::new(tx) });
        registry.add_control(Arc::clone(&control));
        Some(Self {
            registry,
            pending: HashMap::new(),
            sessions: HashMap::new(),
            commands,
            attended,
            answering: true,
            outgoing: Waiting::default(),
            control,
        })
    }

    /// Answers handshakes (`true`, the default) or only carries outgoing connections.
    pub fn set_answering(&mut self, answering: bool) {
        self.answering = answering;
    }

    /// Where the frames of outgoing connections are announced (for `outgoing::Dialer`).
    pub fn outgoing(&self) -> Waiting {
        Arc::clone(&self.outgoing)
    }

    /// The open sessions: index, connection, path.
    #[cfg(test)]
    pub fn sessions(&self) -> Vec<(u32, ConnectionId, Via)> {
        let mut list: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(i, p)| match p.stage {
                Stage::Open(id) => Some((*i, id, p.via.clone())),
                _ => None,
            })
            .collect();
        list.sort_by_key(|(i, ..)| *i);
        list
    }

    /// Reads one frame that arrived on `inbound.via`.
    pub fn handle(&mut self, inbound: Inbound, now: Instant) -> Vec<Action> {
        if let Ok(h) = FrameHeader::peek(&inbound.payload) {
            if matches!(h.kind, FrameKind::HandshakeResponse | FrameKind::Transport) {
                let mut outgoing = self.outgoing.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(tx) = outgoing.get(&h.receiver) {
                    if let Err(mpsc::SendError(back)) = tx.send(inbound) {
                        // That connection is gone.
                        outgoing.remove(&h.receiver);
                        drop(outgoing);
                        return self.handle(back, now);
                    }
                    return Vec::new();
                }
            }
        }
        let Inbound { via, payload } = inbound;
        let source = source(&via);
        let header = FrameHeader::peek(&payload).ok();
        if let Some(h) = header.filter(|h| h.kind == FrameKind::Transport) {
            // Transport frames are never braked: an authenticated session's frames always get
            // through (also while a flood trips the global brake, also on a new path), and a
            // stale, replayed or forged one (only an AEAD check) or one of a session that has
            // just ended (no work at all) costs its source nothing, so it cannot lock the
            // device out of its next handshake. Nothing is ever answered to them.
            if self.sessions.contains_key(&h.receiver) {
                return self
                    .transport(&via, h.receiver, &payload, now)
                    .unwrap_or_default();
            }
            return Vec::new();
        }
        if !self.registry.may_try(&source) {
            return Vec::new();
        }
        let actions = match FrameHeader::peek(&payload) {
            Ok(h) => match h.kind {
                FrameKind::HandshakeInit if h.receiver == 0 && self.answering => {
                    self.init(&via, &payload)
                }
                FrameKind::HandshakeFinish => self.finish(&via, h.receiver, &payload, now),
                FrameKind::Transport => self.transport(&via, h.receiver, &payload, now),
                // Pairing runs on its own rendezvous addresses (`rendezvous.rs`); responses
                // are never for a responder.
                _ => None,
            },
            Err(_) => None,
        };
        actions.unwrap_or_else(|| {
            self.registry.failed(&source);
            Vec::new()
        })
    }

    fn init(&mut self, via: &Via, frame: &[u8]) -> Option<Vec<Action>> {
        self.expire(Instant::now());
        if self.pending.len() >= MAX_PENDING || self.sessions.len() >= MAX_SESSIONS {
            return None;
        }
        let registry = self.registry.clone();
        // The identity as it is now (renewed keys answer at once).
        let identity = registry.identity()?;
        // Any error: no answer at all (patina-link's rule for message 1).
        let (responder, reply) = Responder::accept(
            &identity,
            frame,
            |fp| registry.lookup(fp),
            |fp, ts| registry.seen(fp, ts),
        )
        .ok()?;
        let kem = responder
            .used_current_kem()
            .then_some(identity.public().kem.epoch);
        self.pending.insert(
            responder.local_index(),
            Pending {
                responder,
                via: via.clone(),
                since: Instant::now(),
                kem,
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
        let peer = pending.responder.peer().clone();
        let timestamp = pending.responder.timestamp();
        let session = pending.responder.finish(frame, now).ok()?;
        // Authenticated: the peer holds this device's KEM key of that epoch.
        if let Some(epoch) = pending.kem {
            self.registry.knows_kem(&peer.fingerprint(), epoch);
        }
        self.sessions.insert(
            index,
            Peer {
                session,
                via: via.clone(),
                since: now,
                stage: Stage::Request { peer, timestamp },
            },
        );
        Some(vec![Action::Confirm(via.clone())])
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
        let mut actions = Vec::new();
        // Authenticated: this is the way back from now on (never moved by a frame that does
        // not decrypt, so nobody but the peer can change the path shown).
        if peer.via != *via {
            peer.via = via.clone();
            if matches!(peer.stage, Stage::Open(_)) {
                actions.push(Action::Moved {
                    session: index,
                    via: via.clone(),
                });
            }
        }
        match incoming {
            Incoming::Data(data) => match &peer.stage {
                Stage::Request {
                    peer: who,
                    timestamp,
                } => {
                    let requested = match Control::decode(&data) {
                        Ok(Some(Control::AccessRequest { rights })) => rights,
                        // Anything else first: the session ends.
                        _ => return Some(self.end(index, now, false)),
                    };
                    let admitted = Admitted {
                        peer: who.clone(),
                        timestamp: *timestamp,
                        requested,
                        route: route(via),
                        attended: self.attended,
                    };
                    match self.registry.admit(&source(via), admitted) {
                        Admission::Granted(c) => return Some(self.grant(index, c, now)),
                        Admission::Ask(ticket) if self.attended => {
                            peer.stage = Stage::Asking(ticket)
                        }
                        Admission::Ask(ticket) => {
                            self.registry.answer(ticket.id, None);
                            return Some(self.refuse(index, now));
                        }
                        Admission::Refused => return Some(self.refuse(index, now)),
                    }
                }
                // Nothing but waiting until the user decided.
                Stage::Asking(_) => {}
                Stage::Open(id) => {
                    let id = *id;
                    let rights = self.registry.rights(id);
                    if rights.is_empty() {
                        return Some(self.revoke(index, now));
                    }
                    // Access messages of the peer (its Hello) need no answer here.
                    if !matches!(Control::decode(&data), Ok(Some(_))) {
                        actions.push(Action::Data {
                            session: index,
                            data,
                            rights,
                        });
                    }
                }
            },
            Incoming::Reply(f) => actions.push(Action::Send {
                via: via.clone(),
                frame: f,
            }),
            Incoming::RekeyDone | Incoming::Nothing => {}
            Incoming::Closed => {
                if let Some(p) = self.sessions.remove(&index) {
                    if let Stage::Open(id) = p.stage {
                        self.registry.closed(id, "closed by the other device");
                        actions.push(Action::Closed { session: index });
                    }
                    actions.extend(self.drop_unused(p.via));
                }
            }
        }
        Some(actions)
    }

    fn send_control(&mut self, index: u32, control: &Control, now: Instant) -> Option<Action> {
        let peer = self.sessions.get_mut(&index)?;
        let frame = peer.session.encrypt(&control.encode(), now).ok()?;
        Some(Action::Send {
            via: peer.via.clone(),
            frame,
        })
    }

    fn grant(
        &mut self,
        index: u32,
        c: crate::remote::devices::access::Connection,
        now: Instant,
    ) -> Vec<Action> {
        let mut actions: Vec<Action> = self
            .send_control(
                index,
                &Control::AccessDecision {
                    rights: c.rights,
                    expires_at: c.expires_at,
                },
                now,
            )
            .into_iter()
            .collect();
        if let Some(peer) = self.sessions.get_mut(&index) {
            peer.stage = Stage::Open(c.id);
            actions.push(Action::Opened {
                session: index,
                info: peer.session.info(),
                rights: c.rights,
                conn: c.id,
                via: peer.via.clone(),
            });
        }
        actions
    }

    /// Refused: `AccessDecision` without rights, then the session closes.
    fn refuse(&mut self, index: u32, now: Instant) -> Vec<Action> {
        let mut actions: Vec<Action> = self
            .send_control(
                index,
                &Control::AccessDecision {
                    rights: Rights::NONE,
                    expires_at: None,
                },
                now,
            )
            .into_iter()
            .collect();
        actions.extend(self.end(index, now, false));
        actions
    }

    /// Access taken away: `Revoked`, then the session closes.
    fn revoke(&mut self, index: u32, now: Instant) -> Vec<Action> {
        let mut actions: Vec<Action> = self
            .send_control(index, &Control::Revoked, now)
            .into_iter()
            .collect();
        actions.extend(self.end(index, now, true));
        actions
    }

    /// Ends a session: tells the peer and forgets the keys. `tell_registry`: the registry
    /// does not know yet (the endpoint ended it, not the registry).
    fn end(&mut self, index: u32, now: Instant, tell_registry: bool) -> Vec<Action> {
        let Some(mut peer) = self.sessions.remove(&index) else {
            return Vec::new();
        };
        let mut actions = Vec::new();
        if let Ok(f) = peer.session.close(now) {
            actions.push(Action::Send {
                via: peer.via.clone(),
                frame: f,
            });
        }
        actions.extend(self.drop_unused(peer.via));
        if let Stage::Open(id) = peer.stage {
            if tell_registry {
                self.registry.closed(id, "access ended");
            }
            actions.push(Action::Closed { session: index });
        }
        actions
    }

    /// [`Action::Drop`] for a direct connection that no session or pending handshake uses any
    /// more.
    fn drop_unused(&self, via: Via) -> Option<Action> {
        let used = self.sessions.values().any(|p| p.via == via)
            || self.pending.values().any(|p| p.via == via);
        (matches!(via, Via::Direct { .. }) && !used).then_some(Action::Drop(via))
    }

    /// Seals `data` for an open `session`: the frame and its path.
    pub fn seal(&mut self, session: u32, data: &[u8], now: Instant) -> Option<Action> {
        let peer = self.sessions.get_mut(&session)?;
        if !matches!(peer.stage, Stage::Open(_)) {
            return None;
        }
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

    fn by_connection(&self, id: ConnectionId) -> Option<u32> {
        self.sessions
            .iter()
            .find(|(_, p)| matches!(p.stage, Stage::Open(c) if c == id))
            .map(|(i, _)| *i)
    }

    /// What the registry asked for since the last call (blocking, rights, the emergency stop).
    pub fn commands(&mut self, now: Instant) -> Vec<Action> {
        let mut actions = Vec::new();
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::End(id) => {
                    if let Some(index) = self.by_connection(id) {
                        // The registry ended it and logged it already.
                        let mut a: Vec<Action> = self
                            .send_control(index, &Control::Revoked, now)
                            .into_iter()
                            .collect();
                        a.extend(self.end(index, now, false));
                        actions.extend(a);
                    }
                }
                Command::Rights(id, rights, expires_at) => {
                    if let Some(index) = self.by_connection(id) {
                        actions.extend(self.send_control(
                            index,
                            &Control::RightsChanged { rights, expires_at },
                            now,
                        ));
                        actions.push(Action::Rights {
                            session: index,
                            rights,
                        });
                    }
                }
            }
        }
        actions
    }

    /// Once a second: forgets stale handshakes, answers decided questions, starts key updates
    /// that are due, and ends sessions whose rights went away or that never asked.
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        self.expire(now);
        if !self.attended {
            self.registry.sweep();
        }
        let mut actions = self.commands(now);
        let indexes: Vec<u32> = self.sessions.keys().copied().collect();
        for index in indexes {
            let Some(peer) = self.sessions.get_mut(&index) else {
                continue;
            };
            match &peer.stage {
                Stage::Request { .. } => {
                    if now.saturating_duration_since(peer.since) >= REQUEST_FOR {
                        actions.extend(self.end(index, now, false));
                    }
                    continue;
                }
                Stage::Asking(ticket) => {
                    match ticket.try_answer() {
                        Some(Some(c)) => actions.extend(self.grant(index, c, now)),
                        Some(None) => actions.extend(self.refuse(index, now)),
                        None => {}
                    }
                    continue;
                }
                Stage::Open(id) => {
                    if self.registry.rights(*id).is_empty() {
                        actions.extend(self.revoke(index, now));
                        continue;
                    }
                }
            }
            let Some(peer) = self.sessions.get_mut(&index) else {
                continue;
            };
            if peer.session.is_closed() {
                actions.extend(self.end(index, now, true));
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

    /// Ends every session and forgets every pending handshake (the endpoint stops).
    pub fn close_all(&mut self, now: Instant) -> Vec<Action> {
        self.pending.clear();
        let indexes: Vec<u32> = self.sessions.keys().copied().collect();
        indexes
            .into_iter()
            .flat_map(|i| {
                let mut a: Vec<Action> = self
                    .send_control(i, &Control::Revoked, now)
                    .into_iter()
                    .collect();
                a.extend(self.end(i, now, true));
                a
            })
            .collect()
    }
}

/// The paths the runner sends on (shared with outgoing connections).
pub struct Paths {
    pub pool: Option<Pool>,
    pub direct: Option<Direct>,
}

impl Paths {
    /// Sends `frame` on `via`; whether it went out.
    pub fn send_on(&self, via: &Via, frame: Vec<u8>) -> bool {
        match via {
            Via::Relay { relay, peer } => self
                .pool
                .as_ref()
                .is_some_and(|p| p.send_via(relay, peer, frame).is_ok()),
            Via::Direct { conn, .. } => self
                .direct
                .as_ref()
                .is_some_and(|d| d.send(*conn, &frame).is_ok()),
        }
    }

    fn send(&self, via: &Via, frame: Vec<u8>) {
        if !self.send_on(via, frame) {
            log::debug!("remote: a frame could not be sent on its path");
        }
    }

    /// Ends every path (outgoing connections that still hold them fail from now on).
    pub fn halt(&self) {
        if let Some(p) = &self.pool {
            p.halt();
        }
        if let Some(d) = &self.direct {
            d.halt();
        }
    }

    fn confirm(&self, via: &Via) {
        if let (Via::Direct { conn, .. }, Some(d)) = (via, &self.direct) {
            d.confirm(*conn);
        }
    }

    fn close_incoming(&self, via: &Via) {
        if let (Via::Direct { conn, .. }, Some(d)) = (via, &self.direct) {
            d.close_incoming(*conn);
        }
    }
}

/// Runs `endpoint` with `paths` and `service` until `stop` is set: frames from `inbound`, the
/// service's output, ticks. Ends every session when it stops.
pub fn run(
    mut endpoint: Endpoint,
    paths: Arc<Paths>,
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
                    Action::Drop(via) => paths.close_incoming(&via),
                    Action::Opened {
                        session,
                        info,
                        rights,
                        conn,
                        via,
                    } => service.opened(session, &info, rights, conn, &via),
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
                    Action::Rights { session, rights } => service.rights_changed(session, rights),
                    Action::Moved { session, via } => service.moved(session, &via),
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
        // Blocking and narrower rights take effect at once, not only at the next tick.
        let commands = endpoint.commands(Instant::now());
        apply(commands, &mut endpoint, service);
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
    paths.halt();
}

#[cfg(test)]
pub(crate) mod tests {
    use patina_link::{DeviceIdentity, Grant, Initiator, PairSecret, TrustLevel};

    use super::*;
    use crate::remote::devices::access::tests::{pair, registry};
    use crate::remote::devices::book::tests::identities;

    /// A copy of a test identity (they are made once: a root signature takes long).
    pub(crate) fn copy(i: usize) -> DeviceIdentity {
        let id = &identities()[i];
        DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone()).unwrap()
    }

    /// The target (identity 0) with the laptop (identity 1) paired at `level`; identity 2 is
    /// a stranger. The laptop's pair secret is `[1; 32]` (the devices' test helper).
    pub(crate) fn target(level: TrustLevel) -> Registry {
        let r = registry();
        r.install_identity(copy(0)).unwrap();
        pair(&r, 1, level);
        r
    }

    pub(crate) fn laptop() -> &'static DeviceIdentity {
        &identities()[1]
    }

    /// A handshake timestamp that grows with every call.
    pub(crate) fn timestamp() -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        crate::clock::now_secs() * 1_000_000_000 + NEXT.fetch_add(1, Ordering::SeqCst)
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

    fn inbound(via: &Via, payload: Vec<u8>) -> Inbound {
        Inbound {
            via: via.clone(),
            payload,
        }
    }

    /// A handshake of `from` on `via`; the initiator's session if the target answered.
    fn handshake(ep: &mut Endpoint, from: &DeviceIdentity, via: &Via) -> Option<Session> {
        let now = Instant::now();
        let to = identities()[0].public().clone();
        let secret = PairSecret::from_bytes(&[1; 32]);
        let (init, m1) = Initiator::start(from, &to, &secret, timestamp()).unwrap();
        let m2 = sends(&ep.handle(inbound(via, m1), now)).pop()?;
        let done = init.read_response(&m2, now).unwrap();
        let actions = ep.handle(inbound(via, done.finish), now);
        assert_eq!(actions, [Action::Confirm(via.clone())]);
        Some(done.session)
    }

    fn send(ep: &mut Endpoint, session: &mut Session, via: &Via, data: &[u8]) -> Vec<Action> {
        let now = Instant::now();
        let frame = session.encrypt(data, now).unwrap();
        ep.handle(inbound(via, frame), now)
    }

    /// What `session` reads from the frames in `actions`.
    fn received(session: &mut Session, actions: &[Action]) -> Vec<Incoming> {
        sends(actions)
            .iter()
            .map(|f| session.decrypt(f, Instant::now()).unwrap())
            .collect()
    }

    fn control(c: Control) -> Incoming {
        Incoming::Data(Zeroizing::new(c.encode()))
    }

    fn opened(actions: &[Action]) -> Option<u32> {
        actions.iter().find_map(|a| match a {
            Action::Opened { session, .. } => Some(*session),
            _ => None,
        })
    }

    /// Connects the laptop as an own device; its session and the session's index.
    fn connected(ep: &mut Endpoint, via: &Via) -> (Session, u32) {
        let mut session = handshake(ep, laptop(), via).unwrap();
        let ask = Control::AccessRequest {
            rights: Rights::ALL,
        }
        .encode();
        let actions = send(ep, &mut session, via, &ask);
        let index = opened(&actions).expect("opened");
        assert_eq!(
            received(&mut session, &actions),
            [control(Control::AccessDecision {
                rights: Rights::ALL,
                expires_at: None
            })]
        );
        (session, index)
    }

    #[test]
    fn a_handshake_with_the_current_kem_key_is_noted_for_its_renewal() {
        let r = target(TrustLevel::Own);
        let mut ep = Endpoint::new(r.clone(), true).unwrap();
        let fp = laptop().fingerprint();
        let old = identities()[0].public().clone();
        let mut renewed = copy(0);
        renewed.rotate_kem_key(crate::clock::now_secs()).unwrap();
        let new = renewed.public().clone();
        r.install_identity(renewed).unwrap();
        let secret = PairSecret::from_bytes(&[1; 32]);
        // With the previous key it is answered, but the laptop does not hold the current one.
        for (to, known) in [(&old, 0), (&new, new.kem.epoch)] {
            let (init, m1) = Initiator::start(laptop(), to, &secret, timestamp()).unwrap();
            let now = Instant::now();
            let m2 = sends(&ep.handle(inbound(&via(), m1), now))
                .pop()
                .expect("answered");
            let done = init.read_response(&m2, now).unwrap();
            assert_eq!(r.kem_known(&fp), 0, "noted only once authenticated");
            ep.handle(inbound(&via(), done.finish), now);
            assert_eq!(r.kem_known(&fp), known);
        }
    }

    #[test]
    fn handshakes_are_answered_with_the_identity_the_registry_holds_now() {
        let r = target(TrustLevel::Own);
        let mut ep = Endpoint::new(r.clone(), true).unwrap();
        // The identity is renewed while the endpoint runs.
        let mut renewed = copy(0);
        renewed.rotate_kem_key(crate::clock::now_secs()).unwrap();
        let public = renewed.public().clone();
        r.install_identity(renewed).unwrap();
        // The laptop knows the new identity already (from a connection the target made).
        let secret = PairSecret::from_bytes(&[1; 32]);
        let (init, m1) = Initiator::start(laptop(), &public, &secret, timestamp()).unwrap();
        let now = Instant::now();
        let m2 = sends(&ep.handle(inbound(&via(), m1), now))
            .pop()
            .expect("answered with the new key");
        let done = init.read_response(&m2, now).unwrap();
        assert_eq!(done.peer_identity, public);
    }

    #[test]
    fn an_own_device_connects_and_its_session_follows_it_to_another_path() {
        let mut ep = Endpoint::new(target(TrustLevel::Own), true).unwrap();
        let (mut session, index) = connected(&mut ep, &via());
        let other = Via::Relay {
            relay: "s".into(),
            peer: [6; 16],
        };
        let now = Instant::now();
        let frame = session.encrypt(b"ls\n", now).unwrap();
        let actions = ep.handle(inbound(&other, frame.clone()), now);
        assert!(
            matches!(&actions[..], [Action::Moved { session, via: moved }, Action::Data { data, rights, .. }] if *session == index && *moved == other && data.as_slice() == b"ls\n" && *rights == Rights::ALL),
            "{actions:?}"
        );
        assert_eq!(ep.sessions()[0].2, other);
        // The same frame again: a replay, nothing happens.
        assert!(ep.handle(inbound(&other, frame.clone()), now).is_empty());
        // Frames that do not authenticate on a third path (a replay, a forgery with the
        // session's index) neither move the session nor change the path shown.
        let third = Via::Relay {
            relay: "t".into(),
            peer: [7; 16],
        };
        let mut forged = session.encrypt(b"rm\n", now).unwrap();
        *forged.last_mut().unwrap() ^= 1;
        assert!(ep.handle(inbound(&third, frame), now).is_empty());
        assert!(ep.handle(inbound(&third, forged), now).is_empty());
        assert_eq!(ep.sessions()[0].2, other);
        // The way back is the new path.
        let Some(Action::Send { via: back, frame }) = ep.seal(index, b"out", now) else {
            panic!("no frame")
        };
        assert_eq!(back, other);
        assert!(matches!(
            session.decrypt(&frame, now).unwrap(),
            Incoming::Data(d) if d.as_slice() == b"out"
        ));
    }

    #[test]
    fn unknown_devices_and_garbage_get_no_answer() {
        let mut ep = Endpoint::new(target(TrustLevel::Own), true).unwrap();
        let elsewhere = Via::Relay {
            relay: "r".into(),
            peer: [9; 16],
        };
        assert!(handshake(&mut ep, &identities()[2], &elsewhere).is_none());
        for junk in [vec![], vec![1u8, 1, 0, 0, 0, 0], vec![0xff; 40]] {
            assert!(ep
                .handle(inbound(&elsewhere, junk), Instant::now())
                .is_empty());
        }
        // A session whose first message is not its access request is closed; nothing opens.
        let mut session = handshake(&mut ep, laptop(), &via()).unwrap();
        let actions = send(&mut ep, &mut session, &via(), b"no request");
        assert_eq!(received(&mut session, &actions), [Incoming::Closed]);
        assert!(ep.sessions().is_empty());
    }

    #[test]
    fn the_brake_stops_reading_a_source_that_keeps_failing() {
        let mut ep = Endpoint::new(target(TrustLevel::Own), true).unwrap();
        let noisy = Via::Direct {
            conn: 1,
            ip: "192.0.2.7".parse().unwrap(),
        };
        for _ in 0..64 {
            ep.handle(inbound(&noisy, vec![0; 3]), Instant::now());
        }
        // Not even a paired device is read from there for a while; from elsewhere it is.
        assert!(handshake(&mut ep, laptop(), &noisy).is_none());
        assert!(handshake(&mut ep, laptop(), &via()).is_some());
    }

    #[test]
    fn the_brake_never_drops_the_frames_of_an_established_session() {
        let mut ep = Endpoint::new(target(TrustLevel::Own), true).unwrap();
        let (mut session, _) = connected(&mut ep, &via());
        let now = Instant::now();
        // Stale frames (a replay, as after a relay failover) cost the source nothing.
        let stale = session.encrypt(b"a", now).unwrap();
        ep.handle(inbound(&via(), stale.clone()), now);
        for _ in 0..16 {
            assert!(ep.handle(inbound(&via(), stale.clone()), now).is_empty());
        }
        assert!(matches!(
            &send(&mut ep, &mut session, &via(), b"b")[..],
            [Action::Data { .. }]
        ));
        // A flood of junk trips the global brake: the session's frames still arrive, also
        // on a path it never used before.
        for i in 0u32..200 {
            let junk = Via::Relay {
                relay: "r".into(),
                peer: [
                    i as u8,
                    (i >> 8) as u8,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                    7,
                ],
            };
            ep.handle(inbound(&junk, vec![0; 3]), now);
        }
        let fresh = Via::Relay {
            relay: "s".into(),
            peer: [6; 16],
        };
        assert!(matches!(
            &send(&mut ep, &mut session, &fresh, b"c")[..],
            [Action::Moved { .. }, Action::Data { .. }]
        ));
        // Frames still in flight after the session ended do not brake the device's next
        // handshake.
        let late: Vec<_> = (0..16)
            .map(|_| session.encrypt(b"d", now).unwrap())
            .collect();
        assert!(!ep.close_all(now).is_empty());
        for frame in late {
            assert!(ep.handle(inbound(&via(), frame), now).is_empty());
        }
        assert!(handshake(&mut ep, laptop(), &via()).is_some());
    }

    /// A peer's direct connection goes with its last session: a device that is refused or
    /// blocked cannot keep it (and the direct path's slots) open by sending on it.
    #[test]
    fn the_last_session_of_a_direct_connection_closes_the_connection() {
        let registry = target(TrustLevel::Own);
        let mut ep = Endpoint::new(registry.clone(), true).unwrap();
        let direct = Via::Direct {
            conn: 7,
            ip: "192.0.2.8".parse().unwrap(),
        };
        let drops = |actions: &[Action]| {
            actions
                .iter()
                .filter(|a| matches!(a, Action::Drop(v) if *v == direct))
                .count()
        };
        // Two sessions on one connection: the end of the first keeps it; a peer that closes
        // its last session there loses it too.
        let (mut first, _) = connected(&mut ep, &direct);
        let (_second, index) = connected(&mut ep, &direct);
        let frame = first.close(Instant::now()).unwrap();
        assert_eq!(
            drops(&ep.handle(inbound(&direct, frame), Instant::now())),
            0
        );
        let (mut third, _) = connected(&mut ep, &direct);
        let other = Via::Direct {
            conn: 8,
            ip: "192.0.2.8".parse().unwrap(),
        };
        let (mut alone, _) = connected(&mut ep, &other);
        let frame = alone.close(Instant::now()).unwrap();
        let actions = ep.handle(inbound(&other, frame), Instant::now());
        assert!(actions.contains(&Action::Drop(other)), "{actions:?}");
        let frame = third.close(Instant::now()).unwrap();
        assert_eq!(
            drops(&ep.handle(inbound(&direct, frame), Instant::now())),
            0
        );
        // Blocking ends the second, and the connection goes after the close frame.
        registry.set_blocked(&laptop().fingerprint(), true);
        let actions = ep.commands(Instant::now());
        assert_eq!(drops(&actions), 1);
        let close = actions
            .iter()
            .rposition(|a| matches!(a, Action::Send { .. }));
        let drop = actions.iter().position(|a| matches!(a, Action::Drop(_)));
        assert!(close < drop, "{actions:?}");
        assert!(ep.sessions().iter().all(|(i, ..)| *i != index));
        // A session refused at its request drops its connection too; a relay path has none.
        registry.set_blocked(&laptop().fingerprint(), false);
        let mut session = handshake(&mut ep, laptop(), &direct).unwrap();
        let actions = send(&mut ep, &mut session, &direct, b"no request");
        assert_eq!(drops(&actions), 1);
        let mut session = handshake(&mut ep, laptop(), &via()).unwrap();
        let actions = send(&mut ep, &mut session, &via(), b"no request");
        assert!(!actions.iter().any(|a| matches!(a, Action::Drop(_))));
    }

    #[test]
    fn a_stopped_endpoint_takes_its_controls_out_of_the_registry() {
        let registry = target(TrustLevel::Own);
        let before = registry.controls();
        for _ in 0..3 {
            let ep = Endpoint::new(registry.clone(), true).unwrap();
            assert_eq!(registry.controls(), before + 1);
            drop(ep);
        }
        assert_eq!(registry.controls(), before);
    }

    #[test]
    fn a_trusted_device_waits_for_the_user_of_this_device() {
        let registry = target(TrustLevel::Trusted);
        let mut ep = Endpoint::new(registry.clone(), true).unwrap();
        let ask = Control::AccessRequest {
            rights: Rights::VIEW,
        }
        .encode();
        let mut session = handshake(&mut ep, laptop(), &via()).unwrap();
        assert!(send(&mut ep, &mut session, &via(), &ask).is_empty());
        let question = registry.questions().pop().expect("a question for the user");
        assert!(ep.tick(Instant::now()).is_empty());
        registry.answer(question.id, Some(Rights::VIEW));
        let actions = ep.tick(Instant::now());
        assert!(opened(&actions).is_some());
        assert_eq!(
            received(&mut session, &actions),
            [control(Control::AccessDecision {
                rights: Rights::VIEW,
                expires_at: None
            })]
        );
        // Refused by the user: a decision without rights, then the close.
        let mut second = handshake(&mut ep, laptop(), &via()).unwrap();
        assert!(send(&mut ep, &mut second, &via(), &ask).is_empty());
        let question = registry.questions().pop().unwrap();
        registry.answer(question.id, None);
        let actions = ep.tick(Instant::now());
        assert_eq!(
            received(&mut second, &actions),
            [
                control(Control::AccessDecision {
                    rights: Rights::NONE,
                    expires_at: None
                }),
                Incoming::Closed
            ]
        );
    }

    #[test]
    fn without_a_window_a_device_that_needs_confirming_is_refused_at_once() {
        let registry = target(TrustLevel::Trusted);
        let mut ep = Endpoint::new(registry.clone(), false).unwrap();
        let mut session = handshake(&mut ep, laptop(), &via()).unwrap();
        let ask = Control::AccessRequest {
            rights: Rights::VIEW,
        }
        .encode();
        let actions = send(&mut ep, &mut session, &via(), &ask);
        assert_eq!(
            received(&mut session, &actions),
            [
                control(Control::AccessDecision {
                    rights: Rights::NONE,
                    expires_at: None
                }),
                Incoming::Closed
            ]
        );
        assert!(registry.questions().is_empty());
    }

    #[test]
    fn blocking_narrower_rights_and_the_emergency_stop_take_effect_at_once() {
        let registry = target(TrustLevel::Own);
        let mut ep = Endpoint::new(registry.clone(), true).unwrap();
        let fp = laptop().fingerprint();
        let (mut session, _) = connected(&mut ep, &via());
        registry.set_blocked(&fp, true);
        let actions = ep.commands(Instant::now());
        assert_eq!(
            received(&mut session, &actions),
            [control(Control::Revoked), Incoming::Closed]
        );
        assert!(actions.iter().any(|a| matches!(a, Action::Closed { .. })));
        assert!(ep.sessions().is_empty());
        // A blocked device's handshake gets no answer.
        assert!(handshake(&mut ep, laptop(), &via()).is_none());

        registry.set_blocked(&fp, false);
        let (mut session, _) = connected(&mut ep, &via());
        let id = ep.sessions()[0].1;
        registry
            .set_grant(
                &fp,
                Grant {
                    level: TrustLevel::Own,
                    rights: Rights::VIEW,
                    expires_at: None,
                },
            )
            .unwrap();
        let actions = ep.commands(Instant::now());
        // The service hears it too (a kept shell stops showing its output without VIEW).
        assert!(actions.contains(&Action::Rights {
            session: ep.sessions()[0].0,
            rights: Rights::VIEW
        }));
        let got = received(&mut session, &actions);
        assert_eq!(
            got,
            [control(Control::RightsChanged {
                rights: Rights::VIEW,
                expires_at: None
            })]
        );
        registry.end(None);
        let actions = ep.commands(Instant::now());
        assert!(actions.iter().any(|a| matches!(a, Action::Closed { .. })));
        assert!(registry.rights(id).is_empty());
        assert!(ep.sessions().is_empty());
    }
}
