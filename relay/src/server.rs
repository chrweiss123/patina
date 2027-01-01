//! The relay itself: accepts connections, checks access keys, keeps the table of random
//! addresses and forwards sealed frames between them.
//!
//! What it holds in memory per connection: the access key's hash and id, the addresses the
//! connection registered with a hash of each one's takeover guard, byte counters. Nothing about
//! devices: an address is a hash of a secret the device picked for this relay alone, and
//! payloads are end-to-end encrypted link frames that are passed on untouched.

use crate::codes;
use crate::config::{Config, Listen, Mode};
use crate::identity::Identity;
use crate::limits::{Brake, Bucket, Counter};
use crate::log::{stamp, Sink};
use crate::store::Store;
use crate::team::{self, Team};
use crate::transport::{self, FrameReader, FrameWriter};
use patina_link::relay::{
    self as link, AccessVerifier, RelayAddress as Addr, RelayError, RelayFrame,
    MAX_RELAY_FRAME_LEN, RELAY_PROTOCOL_VERSION,
};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};

/// Frames queued for one connection; a receiver that does not drain them within
/// [`DELIVER_WAIT`] counts as gone for that frame.
const QUEUE: usize = 16;
const DELIVER_WAIT: Duration = Duration::from_secs(10);
/// How often revoked access keys are looked for in the store.
const SWEEP: Duration = Duration::from_secs(2);

pub struct Relay {
    config: Config,
    identity: Identity,
    store: Store,
    tls: Option<Arc<rustls::ServerConfig>>,
    log: Sink,
    team: Team,
    state: Mutex<State>,
}

struct Route {
    conn: u64,
    tx: mpsc::Sender<Vec<u8>>,
    /// The registration's takeover guard (`None` from older clients: never taken over).
    guard: Option<link::GuardId>,
}

struct Session {
    key: AccessVerifier,
    revoke: watch::Sender<bool>,
}

struct State {
    total: usize,
    per_ip: Counter<IpAddr>,
    per_key: Counter<AccessVerifier>,
    buckets: HashMap<AccessVerifier, Bucket>,
    brake: Brake,
    routes: HashMap<Addr, Route>,
    sessions: HashMap<u64, Session>,
    next_conn: u64,
}

/// What the relay holds at a moment, for tests and the `status` view: counts and key ids only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub connections: usize,
    pub addresses: usize,
    pub key_ids: Vec<String>,
}

/// Gives back a connection slot (total, per address, per key) when the connection ends.
struct Slot<'a> {
    relay: &'a Relay,
    ip: Option<IpAddr>,
    key: Option<AccessVerifier>,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut state = self.relay.state.lock().unwrap();
        state.total -= 1;
        if let Some(ip) = self.ip {
            state.per_ip.remove(&ip);
        }
        if let Some(key) = self.key {
            state.per_key.remove(&key);
            if state.per_key.get(&key) == 0 {
                state.buckets.remove(&key);
            }
        }
    }
}

/// Binds the listening socket: the configured address, and the interface when one is named.
pub fn bind(listen: &Listen) -> std::io::Result<TcpListener> {
    let socket = match listen.address {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    socket.set_reuseaddr(true)?;
    if let Some(interface) = &listen.interface {
        socket.bind_device(Some(interface.as_bytes()))?;
    }
    socket.bind(listen.address)?;
    socket.listen(1024)
}

impl Relay {
    pub fn new(
        config: Config,
        identity: Identity,
        store: Store,
        log: Sink,
    ) -> Result<Self, String> {
        let tls = match config.listen.mode {
            Mode::Tls | Mode::Wss => Some(crate::tls::server_config()?),
            Mode::Ws => None,
        };
        // A team log that does not verify stops the relay here (never repaired silently); a
        // damaged object file is only left out, with a log line.
        let team = Team::open(store.dir(), &identity.key().verifying_key(), &|line| {
            log(&stamp(line));
        })?;
        let limits = &config.limits;
        let brake = Brake::new(
            Duration::from_secs(limits.brake_base_secs),
            Duration::from_secs(limits.brake_max_secs.max(limits.brake_base_secs)),
        );
        Ok(Self {
            config,
            identity,
            store,
            tls,
            log,
            team,
            state: Mutex::new(State {
                total: 0,
                per_ip: Counter::default(),
                per_key: Counter::default(),
                buckets: HashMap::new(),
                brake,
                routes: HashMap::new(),
                sessions: HashMap::new(),
                next_conn: 0,
            }),
        })
    }

    fn log(&self, line: &str) {
        (self.log)(&stamp(line));
    }

    pub fn snapshot(&self) -> Snapshot {
        let ids = self.key_ids().unwrap_or_default();
        let state = self.state.lock().unwrap();
        let mut key_ids: Vec<String> = state
            .sessions
            .values()
            .map(|s| {
                codes::find(&s.key, ids.iter().map(|(h, id)| (h, id.clone()))).unwrap_or_default()
            })
            .collect();
        key_ids.sort();
        Snapshot {
            connections: state.sessions.len(),
            addresses: state.routes.len(),
            key_ids,
        }
    }

    /// Every valid access key: the config's and the redeemed ones in the store; `None` when the
    /// store cannot be read (nobody gets in then, and nobody is thrown out).
    fn key_ids(&self) -> Option<Vec<(AccessVerifier, String)>> {
        let mut keys: Vec<(AccessVerifier, String)> = self
            .config
            .access_keys
            .iter()
            .filter_map(|k| Some((codes::parse_hex(&k.verifier)?, k.id.clone())))
            .collect();
        match self.store.read() {
            Ok(data) => keys.extend(
                data.keys
                    .into_iter()
                    .filter_map(|k| Some((codes::parse_hex(&k.verifier)?, k.id))),
            ),
            Err(e) => {
                self.log(&format!("store unreadable: {e}"));
                return None;
            }
        }
        Some(keys)
    }

    /// Accepts connections until `shutdown` resolves.
    pub async fn serve(
        self: Arc<Self>,
        listener: TcpListener,
        shutdown: impl std::future::Future<Output = ()>,
    ) {
        let l = &self.config.listen;
        self.log(&format!(
            "listening on {} mode={:?} identity={}",
            l.address,
            l.mode,
            self.identity.fingerprint()
        ));
        let sweeper = tokio::spawn(Arc::clone(&self).sweep());
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                accepted = listener.accept() => {
                    let Ok((tcp, peer)) = accepted else { continue };
                    let relay = Arc::clone(&self);
                    tokio::spawn(async move { relay.connection(tcp, peer.ip()).await });
                }
            }
        }
        sweeper.abort();
        let state = self.state.lock().unwrap();
        for session in state.sessions.values() {
            let _ = session.revoke.send(true);
        }
        drop(state);
        self.log("stopped");
    }

    /// Ends the connections of access keys that were revoked.
    async fn sweep(self: Arc<Self>) {
        loop {
            sleep(SWEEP).await;
            // Before the read: queue entries from this moment on may be newer than it.
            let read_at = crate::store::now();
            let Some(keys) = self.key_ids() else { continue };
            let valid: HashSet<AccessVerifier> = keys.iter().map(|(h, _)| *h).collect();
            // Blocked and removed members too (normally ended right when the entry is
            // appended; this catches anything else).
            let refused = self.team.refused();
            let connected: HashSet<AccessVerifier> = {
                let state = self.state.lock().unwrap();
                for session in state.sessions.values() {
                    if !valid.contains(&session.key) || refused.contains(&session.key) {
                        let _ = session.revoke.send(true);
                    }
                }
                state.sessions.values().map(|s| s.key).collect()
            };
            // Keys connected since before the team existed wait for approval too.
            let named: Vec<(AccessVerifier, String)> = keys
                .into_iter()
                .filter(|(k, _)| connected.contains(k))
                .collect();
            if let Err(e) = self.team.queue_waiting(&named) {
                self.log(&format!("pending: {e}"));
            }
            // And keys that wait for nothing any more leave it.
            match self
                .team
                .prune_pending(&valid, read_at, &connected, crate::store::now())
            {
                Ok(0) => {}
                Ok(n) => self.log(&format!("pending: {n} stale entries removed")),
                Err(e) => self.log(&format!("pending: {e}")),
            }
        }
    }

    async fn connection(self: Arc<Self>, tcp: TcpStream, peer: IpAddr) {
        let l = &self.config.limits;
        let listen = &self.config.listen;
        let peer = peer.to_canonical();
        let behind_proxy = listen.trusted_proxies.contains(&peer);
        let peer_key = crate::limits::client_key(peer);
        {
            let mut state = self.state.lock().unwrap();
            // A braked address gets no answer at all; nor does anyone beyond the total limit.
            if (!behind_proxy && state.brake.braked(peer_key, Instant::now()))
                || state.total >= l.max_connections
            {
                return;
            }
            // Counted per address right away, so half-open handshakes cannot pile up; behind a
            // proxy only once the real client address is known.
            if !behind_proxy && !state.per_ip.try_add(&peer_key, l.max_connections_per_ip) {
                return;
            }
            state.total += 1;
        }
        let mut slot = Slot {
            relay: &self,
            ip: (!behind_proxy).then_some(peer_key),
            key: None,
        };
        let handshake = Duration::from_secs(l.handshake_timeout_secs);
        let deadline = Instant::now() + handshake;
        let setup = timeout(
            handshake,
            transport::accept(
                tcp,
                peer,
                listen.mode,
                self.tls.clone(),
                &listen.trusted_proxies,
                listen.forwarded_header,
                MAX_RELAY_FRAME_LEN,
            ),
        )
        .await;
        let Ok(Ok(setup)) = setup else { return };
        let ip = crate::limits::client_key(setup.client_ip);
        if behind_proxy {
            let mut state = self.state.lock().unwrap();
            if state.brake.braked(ip, Instant::now())
                || !state.per_ip.try_add(&ip, l.max_connections_per_ip)
            {
                return;
            }
            slot.ip = Some(ip);
        }
        let (mut reader, mut writer) = (setup.reader, setup.writer);
        let remaining = deadline.saturating_duration_since(Instant::now());
        let opened = timeout(
            remaining,
            self.open(&mut reader, &mut writer, setup.exporter, ip, &mut slot),
        )
        .await;
        let Ok(Some((key, id, transcript))) = opened else {
            writer.close().await;
            return;
        };
        self.session(reader, writer, key, &id, &transcript, ip)
            .await;
    }

    /// Client hello, relay hello, then an access proof or an invitation. `Some` with the key's
    /// verifier, its id and the connection's transcript when the client may use the relay.
    async fn open(
        &self,
        reader: &mut FrameReader,
        writer: &mut FrameWriter,
        exporter: Option<[u8; crate::tls::EXPORTER_LEN]>,
        ip: IpAddr,
        slot: &mut Slot<'_>,
    ) -> Option<(AccessVerifier, String, Transcript)> {
        let refuse = |e: RelayError| RelayFrame::Error(e).encode();
        let frame = RelayFrame::decode(&reader.next(MAX_RELAY_FRAME_LEN).await.ok()?).ok()?;
        let RelayFrame::ClientHello { version, nonce } = frame else {
            return None;
        };
        if version != RELAY_PROTOCOL_VERSION {
            let _ = writer.send(refuse(RelayError::UnsupportedVersion)).await;
            return None;
        }
        let binding: &[u8] = exporter.as_ref().map_or(&[], |e| &e[..]);
        let (hello, challenge) = link::relay_hello(self.identity.key(), &nonce, binding).ok()?;
        writer.send(hello.encode()).await.ok()?;

        let proof = RelayFrame::decode(&reader.next(MAX_RELAY_FRAME_LEN).await.ok()?).ok()?;
        if !matches!(proof, RelayFrame::Auth { .. } | RelayFrame::Redeem { .. }) {
            return None;
        }
        // A bad signature counts as a failed attempt like an unknown key.
        let verifier = link::verify_access(&proof, &nonce, &challenge, binding).ok();
        let found = match (&proof, verifier) {
            (RelayFrame::Auth { .. }, Some(verifier)) => {
                let keys = self.key_ids().unwrap_or_default();
                codes::find(&verifier, keys.iter().map(|(h, id)| (h, id.clone())))
                    .map(|id| (verifier, id))
            }
            (RelayFrame::Redeem { code, .. }, Some(verifier)) => codes::invite_hash(code)
                .and_then(|hash| {
                    let taken: Vec<String> = self
                        .config
                        .access_keys
                        .iter()
                        .map(|k| k.id.clone())
                        .collect();
                    self.store
                        .redeem(&hash, &verifier, &taken)
                        .unwrap_or_else(|e| {
                            self.log(&format!("store: {e}"));
                            None
                        })
                })
                .map(|id| {
                    self.log(&format!("invitation redeemed key={id}"));
                    (verifier, id)
                }),
            _ => None,
        };
        let Some((verifier, id)) = found else {
            let wait = self.state.lock().unwrap().brake.fail(ip, Instant::now());
            self.log("access denied");
            sleep(wait).await;
            let _ = writer.send(refuse(RelayError::AccessDenied)).await;
            return None;
        };
        // Once a team exists: blocked and removed members stay outside; keys that are not
        // members wait for approval (they may only read the team's status and log).
        match self.team.admit(&verifier, &id) {
            Ok(None) => {}
            Ok(Some(warning)) => self.log(&format!("pending key={id}: {warning}")),
            Err(e) => {
                self.log(&format!("access refused key={id}: blocked or removed"));
                let _ = writer.send(refuse(e)).await;
                return None;
            }
        }
        let admitted = {
            let mut state = self.state.lock().unwrap();
            state.brake.succeed(ip);
            state
                .per_key
                .try_add(&verifier, self.config.limits.max_connections_per_key)
        };
        if !admitted {
            let _ = writer.send(refuse(RelayError::LimitReached)).await;
            return None;
        }
        // Held by the slot right away: the handshake time may cut off the answer below.
        slot.key = Some(verifier);
        writer.send(RelayFrame::AuthOk.encode()).await.ok()?;
        let transcript = Transcript {
            nonce,
            challenge,
            binding: binding.to_vec(),
        };
        Some((verifier, id, transcript))
    }

    async fn session(
        &self,
        mut reader: FrameReader,
        mut writer: FrameWriter,
        key: AccessVerifier,
        id: &str,
        transcript: &Transcript,
        ip: IpAddr,
    ) {
        let limits = &self.config.limits;
        let max = MAX_RELAY_FRAME_LEN;
        let idle = Duration::from_secs(limits.idle_timeout_secs);
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(QUEUE);
        let (revoke, mut revoked) = watch::channel(false);
        let conn = {
            let mut state = self.state.lock().unwrap();
            state.next_conn += 1;
            let conn = state.next_conn;
            state.sessions.insert(conn, Session { key, revoke });
            state
                .buckets
                .entry(key)
                .or_insert_with(|| Bucket::new(limits.bandwidth_per_key, Instant::now()));
            conn
        };
        let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(4);
        let reading = tokio::spawn(async move {
            while let Ok(frame) = reader.next(max).await {
                if in_tx.send(frame).await.is_err() {
                    break;
                }
            }
        });
        let started = Instant::now();
        let (mut bytes_in, mut bytes_out) = (0u64, 0u64);
        let mut mine: HashSet<Addr> = HashSet::new();
        let mut last = Instant::now();
        'session: loop {
            let reply = tokio::select! {
                _ = revoked.changed() => break,
                _ = tokio::time::sleep_until((last + idle).into()) => break,
                out = rx.recv() => {
                    let Some(out) = out else { break };
                    bytes_out += out.len() as u64;
                    if !send_unless_revoked(&mut writer, out, &mut revoked).await { break }
                    continue;
                }
                frame = in_rx.recv() => {
                    let Some(frame) = frame else { break };
                    last = Instant::now();
                    bytes_in += frame.len() as u64;
                    let wait = {
                        let mut state = self.state.lock().unwrap();
                        state.buckets.get_mut(&key).map_or(Duration::ZERO, |b| b.take(frame.len(), last))
                    };
                    // A revocation does not wait for the throttle either.
                    if !wait.is_zero() {
                        tokio::select! {
                            _ = sleep(wait) => {}
                            _ = revoked.changed() => break 'session,
                        }
                    }
                    match RelayFrame::decode(&frame).ok().map(|f| self.handle(f, conn, &key, &tx, &mut mine, transcript)) {
                        Some(Step::Reply(reply)) => reply,
                        Some(Step::Team { reply, failed_attempt }) => {
                            if failed_attempt {
                                let wait = self.state.lock().unwrap().brake.fail(ip, Instant::now());
                                self.log(&format!("team request failed key={id}"));
                                tokio::select! {
                                    _ = sleep(wait) => {}
                                    _ = revoked.changed() => break 'session,
                                }
                            }
                            Some(reply)
                        }
                        Some(Step::Denied) => {
                            // An address claimed without its key: a failed attempt like a wrong
                            // access proof, and the end of this connection.
                            let wait = self.state.lock().unwrap().brake.fail(ip, Instant::now());
                            self.log(&format!("register denied key={id}"));
                            // Its addresses stay held while it waits: a revocation ends it now.
                            tokio::select! {
                                _ = sleep(wait) => {}
                                _ = revoked.changed() => break 'session,
                            }
                            let frame = RelayFrame::Error(RelayError::AccessDenied).encode();
                            bytes_out += frame.len() as u64;
                            let _ = send_unless_revoked(&mut writer, frame, &mut revoked).await;
                            break;
                        }
                        Some(Step::Forward { target, frame, to }) => {
                            // Keep draining our own queue while waiting for the receiver's, so
                            // two busy connections sending to each other never block each other.
                            let send = target.send(frame);
                            tokio::pin!(send);
                            let give_up = sleep(DELIVER_WAIT);
                            tokio::pin!(give_up);
                            let mut reply = None;
                            loop {
                                tokio::select! {
                                    sent = &mut send => {
                                        if sent.is_err() { reply = Some(RelayFrame::Unreachable(to)) }
                                        break;
                                    }
                                    _ = &mut give_up => {
                                        reply = Some(RelayFrame::Unreachable(to));
                                        break;
                                    }
                                    // A revocation does not wait for a slow receiver.
                                    _ = revoked.changed() => break 'session,
                                    Some(out) = rx.recv() => {
                                        bytes_out += out.len() as u64;
                                        if !send_unless_revoked(&mut writer, out, &mut revoked).await { break 'session }
                                    }
                                }
                            }
                            reply
                        }
                        None => Some(RelayFrame::Error(RelayError::Malformed)),
                    }
                }
            };
            if let Some(reply) = reply {
                let fatal = matches!(reply, RelayFrame::Error(RelayError::Malformed));
                let frame = reply.encode();
                bytes_out += frame.len() as u64;
                if !send_unless_revoked(&mut writer, frame, &mut revoked).await || fatal {
                    break;
                }
            }
        }
        reading.abort();
        writer.close().await;
        {
            let mut state = self.state.lock().unwrap();
            for addr in &mine {
                if state.routes.get(addr).is_some_and(|r| r.conn == conn) {
                    state.routes.remove(addr);
                }
            }
            state.sessions.remove(&conn);
        }
        self.log(&format!(
            "session key={id} in={bytes_in} out={bytes_out} secs={}",
            started.elapsed().as_secs()
        ));
    }

    /// One message of an open session: the answer to send back, or a frame to pass on.
    fn handle(
        &self,
        frame: RelayFrame,
        conn: u64,
        key: &AccessVerifier,
        tx: &mpsc::Sender<Vec<u8>>,
        mine: &mut HashSet<Addr>,
        transcript: &Transcript,
    ) -> Step {
        let refuse = |e| Step::Reply(Some(RelayFrame::Error(e)));
        // With a team: only Active members with REMOTE or SHARE_SESSION register and send.
        if matches!(frame, RelayFrame::Register { .. } | RelayFrame::Send { .. }) {
            if let Err(e) = self.team.may_forward(key) {
                return refuse(e);
            }
        }
        Step::Reply(match frame {
            RelayFrame::Register { .. } => {
                // Only the address key's owner may claim the address, on this connection.
                let Ok((addr, guard)) = link::verify_register(
                    &frame,
                    &transcript.nonce,
                    &transcript.challenge,
                    &transcript.binding,
                ) else {
                    return Step::Denied;
                };
                let mut state = self.state.lock().unwrap();
                let holds =
                    |state: &State, a: &Addr| state.routes.get(a).is_some_and(|r| r.conn == conn);
                if holds(&state, &addr) {
                    return Step::Reply(Some(RelayFrame::Registered(addr)));
                }
                // Addresses another connection took over no longer count here.
                mine.retain(|a| holds(&state, a));
                if mine.len() >= self.config.limits.max_addresses_per_connection {
                    return refuse(RelayError::LimitReached);
                }
                // A held address goes to another connection only with a proof of the same
                // guard key as its holder's: the same device, whose old connection has not
                // timed out yet (back from sleep, or a new access key). The address key alone is
                // not enough, whatever the access key: a paired device can derive a contact
                // address key and anyone a typed pairing code's rendezvous key, but neither
                // knows the guard key. The old connection is closed, so its other addresses are
                // free for the new one too.
                if let Some(route) = state.routes.get(&addr) {
                    let same = match (route.guard, guard) {
                        (Some(held), Some(new)) => bool::from(held.ct_eq(&new)),
                        _ => false,
                    };
                    if !same {
                        return refuse(RelayError::AddressInUse);
                    }
                    if let Some(old) = state.sessions.get(&route.conn) {
                        let _ = old.revoke.send(true);
                    }
                }
                state.routes.insert(
                    addr,
                    Route {
                        conn,
                        tx: tx.clone(),
                        guard,
                    },
                );
                mine.insert(addr);
                Some(RelayFrame::Registered(addr))
            }
            RelayFrame::Unregister(addr) => {
                let mut state = self.state.lock().unwrap();
                // Never the route of a connection that took the address over.
                if mine.remove(&addr) && state.routes.get(&addr).is_some_and(|r| r.conn == conn) {
                    state.routes.remove(&addr);
                }
                None
            }
            RelayFrame::Send { from, to, payload } => {
                let target = {
                    let state = self.state.lock().unwrap();
                    // Only an address this connection still holds (not one taken over).
                    if state.routes.get(&from).is_none_or(|r| r.conn != conn) {
                        return refuse(RelayError::NotRegistered);
                    }
                    state.routes.get(&to).map(|r| r.tx.clone())
                };
                let Some(target) = target else {
                    return Step::Reply(Some(RelayFrame::Unreachable(to)));
                };
                let frame = RelayFrame::Deliver { from, to, payload }.encode();
                return Step::Forward { target, frame, to };
            }
            RelayFrame::Ping(n) => Some(RelayFrame::Pong(n)),
            RelayFrame::Pong(_) => None,
            RelayFrame::Team { id, body } => {
                let TeamOutcome {
                    body,
                    failed_attempt,
                } = self.handle_team(conn, key, id, &body);
                return Step::Team {
                    reply: RelayFrame::TeamReply { id, body },
                    failed_attempt,
                };
            }
            _ => Some(RelayFrame::Error(RelayError::Malformed)),
        })
    }

    /// One team request (management, storage) of the connection `conn`, authenticated with
    /// the access key `key`: the encoded reply (at most `MAX_TEAM_BODY_LEN` bytes), see
    /// [`crate::team`]. A request that guesses a secret (a wrong admin code) sets
    /// `failed_attempt`: the session then counts it in the brake like a wrong access proof and
    /// waits before it sends the reply. Connections of members that were just blocked or
    /// removed end here.
    fn handle_team(&self, conn: u64, key: &AccessVerifier, id: u32, body: &[u8]) -> TeamOutcome {
        let _ = (conn, id);
        // The valid keys are read at most once per request (a queue asks for many).
        let ids = std::cell::OnceCell::new();
        let known = |k: &AccessVerifier| {
            ids.get_or_init(|| self.key_ids())
                .as_ref()
                .is_some_and(|ids| ids.iter().any(|(h, _)| bool::from(h.ct_eq(k))))
        };
        let log = |line: &str| self.log(line);
        let ctx = team::Ctx {
            identity: self.identity.key(),
            store: &self.store,
            limits: &self.config.storage,
            known: &known,
            now: crate::store::now(),
            log: &log,
        };
        let out = self.team.handle(&ctx, key, body);
        if !out.revoke.is_empty() {
            let state = self.state.lock().unwrap();
            for session in state.sessions.values() {
                if out.revoke.contains(&session.key) {
                    let _ = session.revoke.send(true);
                }
            }
        }
        TeamOutcome {
            body: out.body,
            failed_attempt: out.failed_attempt,
        }
    }
}

/// Sends `frame` unless the access key is revoked first: a client that stops reading must not
/// keep a revoked connection (and its addresses) open. Whether the frame went out.
async fn send_unless_revoked(
    writer: &mut FrameWriter,
    frame: Vec<u8>,
    revoked: &mut watch::Receiver<bool>,
) -> bool {
    tokio::select! {
        sent = writer.send(frame) => sent.is_ok(),
        _ = revoked.changed() => false,
    }
}

/// What both signatures of a connection cover besides their own data (see
/// [`link::verify_access`], [`link::verify_register`]).
struct Transcript {
    nonce: [u8; 32],
    challenge: [u8; 32],
    binding: Vec<u8>,
}

/// What [`Relay::handle_team`] answers.
struct TeamOutcome {
    /// The encoded reply.
    body: Vec<u8>,
    /// The request guessed a secret and failed (a wrong admin code): braked like a wrong
    /// access proof.
    failed_attempt: bool,
}

enum Step {
    Reply(Option<RelayFrame>),
    /// A team reply; after a failed attempt the brake's wait comes first.
    Team {
        reply: RelayFrame,
        failed_attempt: bool,
    },
    /// A registration without a valid proof of its address key.
    Denied,
    Forward {
        target: mpsc::Sender<Vec<u8>>,
        frame: Vec<u8>,
        to: Addr,
    },
}
