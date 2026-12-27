//! The relay itself: accepts connections, checks access keys, keeps the table of random
//! addresses and forwards sealed frames between them.
//!
//! What it holds in memory per connection: the access key's hash and id, the addresses the
//! connection registered, byte counters. Nothing about devices: an address is a hash of a
//! secret the device picked for this relay alone, and payloads are end-to-end encrypted link
//! frames that are passed on untouched.

use crate::codes::{self, Hash};
use crate::config::{Config, Listen, Mode};
use crate::identity::Identity;
use crate::limits::{Brake, Bucket, Counter};
use crate::log::{stamp, Sink};
use crate::store::Store;
use crate::transport::{self, FrameReader, FrameWriter};
use crate::wire::{self, Addr, Down, Refusal, Up};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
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
    state: Mutex<State>,
}

struct Route {
    conn: u64,
    tx: mpsc::Sender<Vec<u8>>,
}

struct Session {
    key: Hash,
    revoke: watch::Sender<bool>,
}

struct State {
    total: usize,
    per_ip: Counter<IpAddr>,
    per_key: Counter<Hash>,
    buckets: HashMap<Hash, Bucket>,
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
    key: Option<Hash>,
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
            Mode::Tls | Mode::Wss => Some(crate::tls::server_config(config.listen.pq_only)?),
            Mode::Ws => None,
        };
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
    fn key_ids(&self) -> Option<Vec<(Hash, String)>> {
        let mut keys: Vec<(Hash, String)> = self
            .config
            .access_keys
            .iter()
            .filter_map(|k| Some((codes::parse_hash(&k.sha384)?, k.id.clone())))
            .collect();
        match self.store.read() {
            Ok(data) => keys.extend(
                data.keys
                    .into_iter()
                    .filter_map(|k| Some((codes::parse_hash(&k.sha384)?, k.id))),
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
            "listening on {} mode={:?} pq_only={} identity={}",
            l.address,
            l.mode,
            l.pq_only,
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
            let Some(keys) = self.key_ids() else { continue };
            let valid: HashSet<Hash> = keys.into_iter().map(|(h, _)| h).collect();
            let state = self.state.lock().unwrap();
            for session in state.sessions.values() {
                if !valid.contains(&session.key) {
                    let _ = session.revoke.send(true);
                }
            }
        }
    }

    async fn connection(self: Arc<Self>, tcp: TcpStream, peer: IpAddr) {
        let l = &self.config.limits;
        let listen = &self.config.listen;
        let behind_proxy = listen.trusted_proxies.contains(&peer);
        {
            let mut state = self.state.lock().unwrap();
            // A braked address gets no answer at all; nor does anyone beyond the total limit.
            if (!behind_proxy && state.brake.braked(peer, Instant::now()))
                || state.total >= l.max_connections
            {
                return;
            }
            // Counted per address right away, so half-open handshakes cannot pile up; behind a
            // proxy only once the real client address is known.
            if !behind_proxy && !state.per_ip.try_add(&peer, l.max_connections_per_ip) {
                return;
            }
            state.total += 1;
        }
        let mut slot = Slot {
            relay: &self,
            ip: (!behind_proxy).then_some(peer),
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
                l.max_frame_bytes,
            ),
        )
        .await;
        let Ok(Ok(setup)) = setup else { return };
        let ip = setup.client_ip;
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
            self.open(&mut reader, &mut writer, setup.exporter, ip),
        )
        .await;
        let Ok(Some((key, id))) = opened else {
            writer.close().await;
            return;
        };
        slot.key = Some(key);
        self.session(reader, writer, key, &id).await;
    }

    /// Hello, relay hello, then an access key or an invitation. `Some` with the key's hash and
    /// id when the client may use the relay.
    async fn open(
        &self,
        reader: &mut FrameReader,
        writer: &mut FrameWriter,
        exporter: Option<[u8; crate::tls::EXPORTER_LEN]>,
        ip: IpAddr,
    ) -> Option<(Hash, String)> {
        let max = self.config.limits.max_frame_bytes;
        let Some(Up::Hello { version, nonce }) = Up::decode(&reader.next(max).await.ok()?) else {
            return None;
        };
        if version != wire::VERSION {
            let _ = writer
                .send(
                    Down::Refused {
                        reason: Refusal::Version,
                    }
                    .encode(),
                )
                .await;
            return None;
        }
        let relay_nonce = *codes::random::<{ wire::NONCE_LEN }>();
        let transcript =
            wire::hello_transcript(&nonce, &relay_nonce, exporter.as_ref().map(|e| &e[..]));
        let hello = Down::Hello {
            version: wire::VERSION,
            nonce: relay_nonce,
            bound: exporter.is_some(),
            identity: self.identity.public(),
            signature: self.identity.sign(&transcript),
        };
        writer.send(hello.encode()).await.ok()?;

        let max_frame = u32::try_from(max).unwrap_or(u32::MAX);
        let max_addresses =
            u16::try_from(self.config.limits.max_addresses_per_connection).unwrap_or(u16::MAX);
        let (found, reply) = match Up::decode(&reader.next(max).await.ok()?)? {
            Up::Auth { key } => {
                let hash = codes::access_key_hash(&key);
                let keys = self.key_ids().unwrap_or_default();
                let found = codes::find(&hash, keys.iter().map(|(h, id)| (h, id.clone())))
                    .map(|id| (hash, id));
                let reply = Down::AuthOk {
                    max_frame,
                    max_addresses,
                };
                (found, reply)
            }
            Up::Redeem { code } => {
                let redeemed = match codes::invite_hash(&code) {
                    Some(hash) => self.store.redeem(&hash).unwrap_or_else(|e| {
                        self.log(&format!("store: {e}"));
                        None
                    }),
                    None => None,
                };
                match redeemed {
                    Some((key, id)) => {
                        let raw = codes::parse_access_key(&key)?;
                        self.log(&format!("invitation redeemed key={id}"));
                        let found = Some((codes::access_key_hash(&raw), id.clone()));
                        let reply = Down::Redeemed {
                            key,
                            id,
                            max_frame,
                            max_addresses,
                        };
                        (found, reply)
                    }
                    None => (
                        None,
                        Down::Refused {
                            reason: Refusal::Denied,
                        },
                    ),
                }
            }
            _ => return None,
        };
        let Some((hash, id)) = found else {
            let wait = self.state.lock().unwrap().brake.fail(ip, Instant::now());
            self.log("access denied");
            sleep(wait).await;
            let _ = writer
                .send(
                    Down::Refused {
                        reason: Refusal::Denied,
                    }
                    .encode(),
                )
                .await;
            return None;
        };
        let admitted = {
            let mut state = self.state.lock().unwrap();
            state.brake.succeed(ip);
            state
                .per_key
                .try_add(&hash, self.config.limits.max_connections_per_key)
        };
        if !admitted {
            let _ = writer
                .send(
                    Down::Refused {
                        reason: Refusal::Limit,
                    }
                    .encode(),
                )
                .await;
            return None;
        }
        if writer.send(reply.encode()).await.is_err() {
            self.state.lock().unwrap().per_key.remove(&hash);
            return None;
        }
        Some((hash, id))
    }

    async fn session(&self, mut reader: FrameReader, mut writer: FrameWriter, key: Hash, id: &str) {
        let limits = &self.config.limits;
        let max = limits.max_frame_bytes;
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
        loop {
            let reply = tokio::select! {
                _ = revoked.changed() => break,
                _ = tokio::time::sleep_until((last + idle).into()) => break,
                out = rx.recv() => {
                    let Some(out) = out else { break };
                    bytes_out += out.len() as u64;
                    if writer.send(out).await.is_err() { break }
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
                    if !wait.is_zero() {
                        sleep(wait).await;
                    }
                    match Up::decode(&frame).map(|up| self.handle(up, conn, &tx, &mut mine)) {
                        Some(Step::Reply(reply)) => reply,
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
                                        if sent.is_err() { reply = Some(Down::Unreachable { to }) }
                                        break;
                                    }
                                    _ = &mut give_up => {
                                        reply = Some(Down::Unreachable { to });
                                        break;
                                    }
                                    Some(out) = rx.recv() => {
                                        bytes_out += out.len() as u64;
                                        if writer.send(out).await.is_err() { break }
                                    }
                                }
                            }
                            reply
                        }
                        None => Some(Down::Refused { reason: Refusal::Protocol }),
                    }
                }
            };
            if let Some(reply) = reply {
                let fatal = matches!(
                    reply,
                    Down::Refused {
                        reason: Refusal::Protocol
                    }
                );
                let frame = reply.encode();
                bytes_out += frame.len() as u64;
                if writer.send(frame).await.is_err() || fatal {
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
        up: Up,
        conn: u64,
        tx: &mpsc::Sender<Vec<u8>>,
        mine: &mut HashSet<Addr>,
    ) -> Step {
        Step::Reply(match up {
            Up::Register { secret } => {
                let addr = wire::address_of(&secret);
                if mine.contains(&addr) {
                    return Step::Reply(Some(Down::Registered { addr }));
                }
                if mine.len() >= self.config.limits.max_addresses_per_connection {
                    return Step::Reply(Some(Down::Refused {
                        reason: Refusal::Limit,
                    }));
                }
                let mut state = self.state.lock().unwrap();
                if state.routes.contains_key(&addr) {
                    return Step::Reply(Some(Down::Refused {
                        reason: Refusal::Taken,
                    }));
                }
                state.routes.insert(
                    addr,
                    Route {
                        conn,
                        tx: tx.clone(),
                    },
                );
                mine.insert(addr);
                Some(Down::Registered { addr })
            }
            Up::Unregister { addr } => {
                if mine.remove(&addr) {
                    self.state.lock().unwrap().routes.remove(&addr);
                }
                None
            }
            Up::Send { from, to, payload } => {
                if !mine.contains(&from) {
                    return Step::Reply(Some(Down::Refused {
                        reason: Refusal::Protocol,
                    }));
                }
                let target = self
                    .state
                    .lock()
                    .unwrap()
                    .routes
                    .get(&to)
                    .map(|r| r.tx.clone());
                let Some(target) = target else {
                    return Step::Reply(Some(Down::Unreachable { to }));
                };
                let frame = Down::Deliver { from, to, payload }.encode();
                return Step::Forward { target, frame, to };
            }
            Up::Ping { data } => Some(Down::Pong { data }),
            Up::Hello { .. } | Up::Auth { .. } | Up::Redeem { .. } => Some(Down::Refused {
                reason: Refusal::Protocol,
            }),
        })
    }
}

enum Step {
    Reply(Option<Down>),
    Forward {
        target: mpsc::Sender<Vec<u8>>,
        frame: Vec<u8>,
        to: Addr,
    },
}
