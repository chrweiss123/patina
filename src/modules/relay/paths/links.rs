// SPDX-License-Identifier: GPL-3.0-or-later
//! The connections of live sharing on Patina's paths: [`PathsLinks`] is the sharing's
//! `hub::Links`, [`Mux`] the window's remote end service.
//!
//! A connection is the registry's connection (its `ConnectionId` is the sharing's `ConnId`),
//! either incoming (the window's remote end let a paired device in) or outgoing (the sharing
//! opened it: [`PathsLinks::open`] reserves the id in the registry, dials in the background,
//! and queues what is sent until the connection is up).
//!
//! Inside a session the first byte of a payload tells whose it is:
//!
//! | tags | for |
//! |---|---|
//! | 0x01–0x1F | access control (`patina_link::Control`, the endpoint and the dialer) |
//! | 0x20–0x2F | live sharing (`remote/share/proto.rs`, delivered to `Hub::receive`) |
//! | 0x30–0x3F | the kept shells (`shells.rs`) |
//!
//! Received sharing payloads and closes wait in the [`Table`] until the application takes
//! them ([`Table::take_events`]) on its timer and hands them to the hub.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use patina_link::{Fingerprint, Rights, SessionInfo};

use super::endpoint::{Paths as Running, Service};
use super::outgoing::{Dialer, Outgoing};
use super::pool::RelayState;
use super::shells::ShellService;
use super::Via;
use crate::remote::devices::access::{ConnectionId, Registry};
use crate::remote::share::hub::{ConnId, ConnectionFacts, Links, Outer, PathKind};

/// Most payloads queued for a connection that is not up yet.
const MAX_QUEUED: usize = 256;

/// Whether a session payload is live sharing's.
pub fn is_sharing(payload: &[u8]) -> bool {
    payload.first().is_some_and(|t| (0x20..=0x2f).contains(t))
}

/// What the application hands to the sharing's hub.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkEvent {
    Received(ConnId, Vec<u8>),
    Closed(ConnId),
}

enum Side {
    /// Being dialed; what is sent waits here.
    Dialing(Vec<Vec<u8>>),
    /// Incoming, session `index` of the window's remote end.
    Incoming(u32),
    /// Outgoing: the pump thread takes the payloads from here.
    Outgoing(mpsc::Sender<Vec<u8>>),
}

struct Entry {
    peer: Fingerprint,
    side: Side,
    info: Option<SessionInfo>,
    via: Option<Via>,
    next_rekey_at: Option<Instant>,
    peer_key_changed: bool,
    /// The relay's outer layer when it was last seen connected.
    outer: Option<Outer>,
}

#[derive(Default)]
struct Inner {
    conns: HashMap<ConnId, Entry>,
    events: Vec<LinkEvent>,
    /// Payloads for incoming sessions, taken by [`Mux::poll`] on the remote end's thread.
    to_incoming: Vec<(u32, Vec<u8>)>,
    /// The paths that run now (for the outer layer of the status).
    running: Option<Arc<Running>>,
    dialer: Option<Dialer>,
}

/// The connections, shared by the window, the remote end's thread and the pump threads.
#[derive(Default)]
pub struct Table {
    inner: Mutex<Inner>,
}

impl Table {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The remote end started (`Some`) or stopped: the dialer of its paths.
    pub fn set_dialer(&self, dialer: Option<Dialer>) {
        let mut inner = self.lock();
        inner.running = dialer.as_ref().map(|d| Arc::clone(&d.running));
        inner.dialer = dialer;
    }

    /// What arrived for the sharing and which connections closed, oldest first.
    pub fn take_events(&self) -> Vec<LinkEvent> {
        std::mem::take(&mut self.lock().events)
    }

    /// Whether any connection is up or being made (the application looks more often then).
    pub fn busy(&self) -> bool {
        let inner = self.lock();
        !inner.conns.is_empty() || !inner.events.is_empty()
    }

    /// The remote end stopped: every connection is gone.
    pub fn reset(&self) {
        let mut inner = self.lock();
        let mut gone: Vec<ConnId> = inner.conns.drain().map(|(id, _)| id).collect();
        gone.sort_unstable();
        inner.to_incoming.clear();
        inner.events.extend(gone.into_iter().map(LinkEvent::Closed));
    }

    fn closed(&self, conn: ConnId) {
        let mut inner = self.lock();
        if inner.conns.remove(&conn).is_some() {
            inner.events.push(LinkEvent::Closed(conn));
        }
    }
}

/// The window's remote end service: the kept shells, and the sharing's payloads of incoming
/// connections into the [`Table`].
pub struct Mux {
    pub shells: ShellService,
    pub table: Arc<Table>,
    conns: HashMap<u32, ConnId>,
}

impl Mux {
    pub fn new(shells: ShellService, table: Arc<Table>) -> Self {
        Self {
            shells,
            table,
            conns: HashMap::new(),
        }
    }
}

impl Service for Mux {
    fn opened(
        &mut self,
        session: u32,
        info: &SessionInfo,
        rights: Rights,
        conn: ConnectionId,
        via: &Via,
    ) {
        self.conns.insert(session, conn.0);
        self.table.lock().conns.insert(
            conn.0,
            Entry {
                peer: info.peer,
                side: Side::Incoming(session),
                info: Some(info.clone()),
                via: Some(via.clone()),
                next_rekey_at: None,
                peer_key_changed: false,
                outer: None,
            },
        );
        self.shells.opened(session, info, rights, conn, via);
    }

    fn data(&mut self, session: u32, data: &[u8], rights: Rights) -> Vec<Vec<u8>> {
        if is_sharing(data) {
            if let Some(conn) = self.conns.get(&session) {
                self.table
                    .lock()
                    .events
                    .push(LinkEvent::Received(*conn, data.to_vec()));
            }
            return Vec::new();
        }
        self.shells.data(session, data, rights)
    }

    fn poll(&mut self) -> Vec<(u32, Vec<u8>)> {
        let mut out = std::mem::take(&mut self.table.lock().to_incoming);
        out.extend(self.shells.poll());
        out
    }

    fn closed(&mut self, session: u32) {
        if let Some(conn) = self.conns.remove(&session) {
            self.table.closed(conn);
        }
        self.shells.closed(session);
    }

    fn rights_changed(&mut self, session: u32, rights: Rights) {
        self.shells.rights_changed(session, rights);
    }

    fn moved(&mut self, session: u32, via: &Via) {
        let Some(conn) = self.conns.get(&session) else {
            return;
        };
        if let Some(entry) = self.table.lock().conns.get_mut(conn) {
            entry.via = Some(via.clone());
            // The outer layer seen was the old relay's: claim nothing of it for the new path.
            entry.outer = None;
        }
    }
}

/// The sharing's `Links` on Patina's paths.
pub struct PathsLinks {
    pub table: Arc<Table>,
    pub registry: Registry,
}

/// Carries an outgoing connection: payloads from `rx` out, sharing payloads in.
fn pump(table: Arc<Table>, conn: ConnId, mut link: Outgoing, rx: mpsc::Receiver<Vec<u8>>) {
    loop {
        loop {
            match rx.try_recv() {
                Ok(payload) => {
                    if link.send(&payload).is_err() {
                        table.closed(conn);
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                // The sharing closed it.
                Err(mpsc::TryRecvError::Disconnected) => {
                    link.close();
                    table.closed(conn);
                    return;
                }
            }
        }
        match link.recv(Duration::from_millis(20)) {
            Ok(Some(data)) => {
                if is_sharing(&data) {
                    table
                        .lock()
                        .events
                        .push(LinkEvent::Received(conn, data.to_vec()));
                }
            }
            Ok(None) => {}
            Err(_) => {
                table.closed(conn);
                return;
            }
        }
        let mut inner = table.lock();
        match inner.conns.get_mut(&conn) {
            Some(entry) => {
                entry.via = Some(link.via().clone());
                entry.next_rekey_at = Some(link.next_rekey_at());
            }
            None => return,
        }
    }
}

impl Links for PathsLinks {
    fn open(&mut self, peer: &Fingerprint) -> Option<ConnId> {
        let mut inner = self.table.lock();
        if let Some((id, _)) = inner.conns.iter().find(|(_, e)| e.peer.ct_eq(peer)) {
            return Some(*id);
        }
        let dialer = inner.dialer.clone()?;
        self.registry.peer(peer)?;
        let id = self.registry.reserve_id(peer);
        inner.conns.insert(
            id.0,
            Entry {
                peer: *peer,
                side: Side::Dialing(Vec::new()),
                info: None,
                via: None,
                next_rekey_at: None,
                peer_key_changed: false,
                outer: None,
            },
        );
        drop(inner);
        let (table, peer, registry) = (Arc::clone(&self.table), *peer, self.registry.clone());
        let started = std::thread::Builder::new()
            .name("remote dial".into())
            .spawn(move || {
                // The sharing needs nothing of the other device but its attention: the
                // smallest right; what is shown and typed is decided per share.
                let link = match dialer.connect_as(&peer, Rights::VIEW, Some(id)) {
                    Ok(link) => link,
                    Err(e) => {
                        log::info!("remote: connection failed ({e:?})");
                        registry.release(id);
                        table.closed(id.0);
                        return;
                    }
                };
                let (tx, rx) = mpsc::channel();
                {
                    let mut inner = table.lock();
                    let Some(entry) = inner.conns.get_mut(&id.0) else {
                        // Closed while it was being made.
                        drop(inner);
                        link.close();
                        return;
                    };
                    if let Side::Dialing(queued) =
                        std::mem::replace(&mut entry.side, Side::Outgoing(tx.clone()))
                    {
                        for payload in queued {
                            let _ = tx.send(payload);
                        }
                    }
                    entry.info = Some(link.info());
                    entry.via = Some(link.via().clone());
                    entry.next_rekey_at = Some(link.next_rekey_at());
                    entry.peer_key_changed = link.peer_key_changed();
                }
                drop(tx);
                pump(table, id.0, link, rx);
            });
        if started.is_err() {
            self.registry.release(id);
            self.table.closed(id.0);
            return None;
        }
        Some(id.0)
    }

    fn send(&mut self, conn: ConnId, payload: &[u8]) -> bool {
        let mut inner = self.table.lock();
        let inner = &mut *inner;
        let Some(entry) = inner.conns.get_mut(&conn) else {
            return false;
        };
        match &mut entry.side {
            Side::Dialing(queue) => {
                if queue.len() >= MAX_QUEUED {
                    return false;
                }
                queue.push(payload.to_vec());
                true
            }
            Side::Incoming(session) => {
                inner.to_incoming.push((*session, payload.to_vec()));
                true
            }
            Side::Outgoing(tx) => tx.send(payload.to_vec()).is_ok(),
        }
    }

    fn close(&mut self, conn: ConnId) {
        let side = self.table.lock().conns.remove(&conn).map(|e| e.side);
        match side {
            // The pump ends the session when its sender is gone; the registry learns it.
            Some(Side::Outgoing(_)) | None => {}
            // It fails when it comes up.
            Some(Side::Dialing(_)) => self.registry.release(ConnectionId(conn)),
            // The registry's control ends the session on the remote end's thread.
            Some(Side::Incoming(_)) => self.registry.end(Some(ConnectionId(conn))),
        }
    }

    fn close_all(&mut self) {
        for conn in self.connections() {
            self.close(conn);
        }
        let dialing: Vec<ConnId> = self.table.lock().conns.keys().copied().collect();
        for conn in dialing {
            self.close(conn);
        }
    }

    fn facts(&self, conn: ConnId) -> Option<ConnectionFacts> {
        let mut inner = self.table.lock();
        let inner = &mut *inner;
        let entry = inner.conns.get_mut(&conn)?;
        let info = entry.info.as_ref()?;
        let (path, outer) = match entry.via.as_ref()? {
            Via::Direct { .. } => (PathKind::Direct, Outer::None),
            Via::Relay { relay, .. } => {
                let state = inner
                    .running
                    .as_ref()
                    .and_then(|r| r.pool.as_ref())
                    .and_then(|p| p.status().into_iter().find(|(n, _)| n == relay))
                    .map(|(_, s)| s);
                if let Some(RelayState::Connected { outer }) = state {
                    entry.outer = Some(Outer::Tls {
                        group: outer.group.unwrap_or_else(|| "?".into()),
                        post_quantum: outer.pq,
                    });
                }
                // Between two connections to the relay: what it was; never seen: nothing to
                // claim (not post-quantum).
                let outer = entry.outer.clone().unwrap_or_else(|| Outer::Tls {
                    group: "?".into(),
                    post_quantum: false,
                });
                (PathKind::Relay(relay.clone()), outer)
            }
        };
        Some(ConnectionFacts {
            peer: entry.peer,
            suite: info.suite,
            path,
            outer,
            next_rekey: entry
                .next_rekey_at
                .map(|at| at.saturating_duration_since(Instant::now())),
            peer_key_changed: entry.peer_key_changed,
        })
    }

    fn connections(&self) -> Vec<ConnId> {
        let inner = self.table.lock();
        let mut list: Vec<ConnId> = inner
            .conns
            .iter()
            .filter(|(_, e)| !matches!(e.side, Side::Dialing(_)))
            .map(|(id, _)| *id)
            .collect();
        list.sort_unstable();
        list
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
