// SPDX-License-Identifier: GPL-3.0-or-later
//! Several relays at once: one thread per registered relay keeps a connection open (with
//! backoff after failures), holds this device's random address there and passes sealed frames
//! in both directions. Frames for a paired device go out through the first of its relays (in
//! the order the user gave) that is connected and where the device is not known to be absent;
//! when a relay fails, the next one takes over without the end-to-end session noticing (link
//! frames name the session, not the path).
//!
//! What a relay learns: this device's address at that relay, its contact addresses for its
//! paired devices there (`contact.rs`), the addresses it sends to, sizes and times. The
//! address is random per relay (`access.rs`) and the contact addresses are derived per relay
//! and pairing, so nothing links two relays.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::access::AccessStore;
use super::client::{Connector, Event, LinkError, OuterLayer, RelayLink};
use super::contact::Contacts;
use super::relays::{Addr, Relay};
use super::{Inbound, Via};

/// How long a relay thread waits for incoming frames before it looks at its queue again.
const POLL: Duration = Duration::from_millis(20);
/// A ping after this long without traffic keeps proxies and NAT from dropping the connection.
const KEEPALIVE: Duration = Duration::from_secs(25);
/// How often the contact addresses are read again (a new pairing is reachable after this).
#[cfg(not(test))]
const REFRESH: Duration = Duration::from_secs(30);
#[cfg(test)]
const REFRESH: Duration = Duration::from_millis(50);
/// A device a relay reported absent is not tried there again for this long.
const ABSENT_FOR: Duration = Duration::from_secs(10);
/// Frames queued for one relay at most (the rest is refused: the caller fails over).
const QUEUE: usize = 1024;

/// The waits between connection attempts: doubling from `first` up to `max`, with jitter;
/// back to `first` after a connection that held for `stable`.
#[derive(Clone, Copy, Debug)]
pub struct Backoff {
    pub first: Duration,
    pub max: Duration,
    pub stable: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(1),
            max: Duration::from_secs(60),
            stable: Duration::from_secs(30),
        }
    }
}

impl Backoff {
    /// The wait after `failures` failures in a row (1 = the first), with up to 20 % jitter so
    /// devices do not come back all at once.
    pub fn wait(&self, failures: u32) -> Duration {
        let factor = 1u32 << failures.saturating_sub(1).min(16);
        let base = self.first.saturating_mul(factor).min(self.max);
        let mut byte = [0u8; 1];
        let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut byte);
        base + base.mul_f64(f64::from(byte[0]) / 255.0 * 0.2)
    }
}

/// The state of one relay, for the status display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayState {
    Connecting,
    Connected {
        outer: OuterLayer,
    },
    /// Not connected; `retry`: when the next attempt starts (`None`: only after the user acts,
    /// e.g. a new pinned identity or access key).
    Down {
        error: LinkError,
        retry: Option<Instant>,
    },
}

#[derive(Debug)]
enum Out {
    Send { to: Addr, payload: Vec<u8> },
}

/// Why a frame could not be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// No relay of the device is connected (or knows the device's address).
    NoPath,
    /// The relay is not registered or not running.
    UnknownRelay,
}

struct Worker {
    name: String,
    tx: mpsc::SyncSender<Out>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<HashMap<String, RelayState>>,
    addresses: Mutex<HashMap<String, Addr>>,
    /// (relay, peer address) → until when the relay said nobody holds it.
    absent: Mutex<HashMap<(String, Addr), Instant>>,
    stop: AtomicBool,
}

/// What the pool is started with.
pub struct Setup {
    /// The relays in effect, already checked against the policy.
    pub relays: Vec<Relay>,
    pub pq_only: bool,
    pub connector: Arc<dyn Connector>,
    pub store: Arc<dyn AccessStore>,
    /// Where incoming frames go.
    pub sink: mpsc::Sender<Inbound>,
    pub backoff: Backoff,
    /// The contact addresses to hold at each relay (read again at every keepalive).
    pub contacts: Contacts,
}

/// The running relay connections.
pub struct Pool {
    shared: Arc<Shared>,
    workers: Vec<Worker>,
}

impl Pool {
    pub fn start(setup: Setup) -> Pool {
        let shared = Arc::new(Shared::default());
        let workers = setup
            .relays
            .iter()
            .map(|relay| {
                let (tx, rx) = mpsc::sync_channel(QUEUE);
                shared
                    .state
                    .lock()
                    .unwrap()
                    .insert(relay.name.clone(), RelayState::Connecting);
                let job = Job {
                    relay: relay.clone(),
                    pq_only: setup.pq_only,
                    connector: Arc::clone(&setup.connector),
                    store: Arc::clone(&setup.store),
                    sink: setup.sink.clone(),
                    backoff: setup.backoff,
                    contacts: Arc::clone(&setup.contacts),
                    shared: Arc::clone(&shared),
                    rx,
                };
                let handle = std::thread::Builder::new()
                    .name(format!("relay {}", relay.name))
                    .spawn(move || job.run())
                    .ok();
                Worker {
                    name: relay.name.clone(),
                    tx,
                    handle,
                }
            })
            .collect();
        Pool { shared, workers }
    }

    /// The state of every relay, in the order they were given.
    pub fn status(&self) -> Vec<(String, RelayState)> {
        let state = self.shared.state.lock().unwrap();
        self.workers
            .iter()
            .map(|w| {
                let s = state
                    .get(&w.name)
                    .cloned()
                    .unwrap_or(RelayState::Connecting);
                (w.name.clone(), s)
            })
            .collect()
    }

    /// This device's address at `relay` while connected (to tell paired devices, end to end).
    #[cfg(test)]
    pub fn address(&self, relay: &str) -> Option<Addr> {
        self.shared.addresses.lock().unwrap().get(relay).copied()
    }

    fn connected(&self, relay: &str) -> bool {
        matches!(
            self.shared.state.lock().unwrap().get(relay),
            Some(RelayState::Connected { .. })
        )
    }

    fn absent(&self, relay: &str, peer: &Addr) -> bool {
        let mut absent = self.shared.absent.lock().unwrap();
        let key = (relay.to_owned(), *peer);
        match absent.get(&key) {
            Some(until) if *until > Instant::now() => true,
            Some(_) => {
                absent.remove(&key);
                false
            }
            None => false,
        }
    }

    /// Passes `payload` to `peer` through `relay`.
    pub fn send_via(&self, relay: &str, peer: &Addr, payload: Vec<u8>) -> Result<(), SendError> {
        let worker = self
            .workers
            .iter()
            .find(|w| w.name == relay)
            .ok_or(SendError::UnknownRelay)?;
        // Not connected, or the relay said nobody holds that address: the caller fails over.
        if !self.connected(relay) || self.absent(relay, peer) {
            return Err(SendError::NoPath);
        }
        worker
            .tx
            .try_send(Out::Send { to: *peer, payload })
            .map_err(|_| SendError::NoPath)
    }

    /// Passes `payload` to a device through the first usable relay of `route` (relay names
    /// with the device's address there, in the device's order). Returns the relay used.
    #[cfg(test)]
    pub fn send_to(&self, route: &[(String, Addr)], payload: Vec<u8>) -> Result<String, SendError> {
        for (relay, peer) in route {
            if self.send_via(relay, peer, payload.clone()).is_ok() {
                return Ok(relay.clone());
            }
        }
        Err(SendError::NoPath)
    }

    /// Ends every connection and waits for the threads.
    #[cfg(test)]
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Ends every connection (the threads are joined when the pool drops).
    pub fn halt(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for w in &mut self.workers {
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// One relay's thread.
struct Job {
    relay: Relay,
    pq_only: bool,
    connector: Arc<dyn Connector>,
    store: Arc<dyn AccessStore>,
    sink: mpsc::Sender<Inbound>,
    backoff: Backoff,
    contacts: Contacts,
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Out>,
}

impl Job {
    fn set(&self, state: RelayState) {
        self.shared
            .state
            .lock()
            .unwrap()
            .insert(self.relay.name.clone(), state);
    }

    fn stopping(&self) -> bool {
        self.shared.stop.load(Ordering::SeqCst)
    }

    /// Sleeps up to `wait`, but ends early when the pool stops.
    fn pause(&self, wait: Duration) {
        let end = Instant::now() + wait;
        while !self.stopping() && Instant::now() < end {
            std::thread::sleep(POLL.min(end.saturating_duration_since(Instant::now())));
        }
    }

    fn run(self) {
        let mut failures = 0u32;
        while !self.stopping() {
            self.set(RelayState::Connecting);
            let started = Instant::now();
            let error = match self.session() {
                Ok(()) => break,
                Err(e) => e,
            };
            self.shared
                .addresses
                .lock()
                .unwrap()
                .remove(&self.relay.name);
            // Frames queued for the lost connection are dropped: the caller fails over.
            while self.rx.try_recv().is_ok() {}
            if started.elapsed() >= self.backoff.stable {
                failures = 0;
            }
            failures = failures.saturating_add(1);
            // A refusal that needs the user (another identity, no PQ, no key) is retried at
            // the longest interval only, in case the relay or the keyring comes back right.
            let wait = if error.retry() {
                self.backoff.wait(failures)
            } else {
                self.backoff.max
            };
            log::info!(
                "relay {}: {:?}, next attempt in {} s",
                self.relay.name,
                error,
                wait.as_secs()
            );
            self.set(RelayState::Down {
                error,
                retry: Some(Instant::now() + wait),
            });
            self.pause(wait);
        }
        self.shared.state.lock().unwrap().insert(
            self.relay.name.clone(),
            RelayState::Down {
                error: LinkError::Io("stopped".into()),
                retry: None,
            },
        );
    }

    /// One connection, until it fails (`Err`) or the pool stops (`Ok`).
    fn session(&self) -> Result<(), LinkError> {
        let credentials = self
            .store
            .get(&self.relay.fingerprint, false)
            .map_err(|e| LinkError::Refused(e.message()))?
            .ok_or(LinkError::NoAccessKey)?;
        let mut link =
            self.connector
                .connect(&self.relay, self.pq_only, &credentials.access_key)?;
        if self.pq_only && !link.outer().pq {
            return Err(LinkError::NotPq);
        }
        let own = credentials.address_key.clone();
        drop(credentials);
        let address = link.register(&own, &own)?;
        self.shared
            .addresses
            .lock()
            .unwrap()
            .insert(self.relay.name.clone(), address);
        let mut mine = vec![address];
        self.hold_contacts(link.as_mut(), &own, &mut mine)?;
        self.set(RelayState::Connected {
            outer: link.outer().clone(),
        });
        self.pump(link.as_mut(), &own, &mut mine)
    }

    /// Registers the contact addresses that are not held yet and gives back those no longer
    /// wanted (a blocked or removed device, a past day); `mine[0]` is this device's own address,
    /// the one of `own`.
    fn hold_contacts(
        &self,
        link: &mut dyn RelayLink,
        own: &patina_link::AddressKey,
        mine: &mut Vec<Addr>,
    ) -> Result<(), LinkError> {
        let wanted = (self.contacts)(&self.relay);
        let addresses: Vec<Addr> = wanted.iter().map(|k| k.address().0).collect();
        let mut kept = vec![mine[0]];
        for addr in mine.drain(1..) {
            if addresses.contains(&addr) {
                kept.push(addr);
            } else {
                link.unregister(&addr)?;
            }
        }
        *mine = kept;
        for (key, addr) in wanted.iter().zip(&addresses) {
            if !mine.contains(addr) {
                mine.push(link.register(key, own)?);
            }
        }
        Ok(())
    }

    fn pump(
        &self,
        link: &mut dyn RelayLink,
        own: &patina_link::AddressKey,
        mine: &mut Vec<Addr>,
    ) -> Result<(), LinkError> {
        let address = mine[0];
        let mut quiet = Instant::now();
        let mut refreshed = Instant::now();
        loop {
            if self.stopping() {
                return Ok(());
            }
            if refreshed.elapsed() >= REFRESH {
                self.hold_contacts(link, own, mine)?;
                refreshed = Instant::now();
            }
            while let Ok(out) = self.rx.try_recv() {
                match out {
                    Out::Send { to, payload } => link.send(&address, &to, &payload)?,
                }
                quiet = Instant::now();
            }
            match link.recv(POLL)? {
                Some(Event::Deliver { from, to, payload }) if mine.contains(&to) => {
                    quiet = Instant::now();
                    let via = Via::Relay {
                        relay: self.relay.name.clone(),
                        peer: from,
                    };
                    if self.sink.send(Inbound { via, payload }).is_err() {
                        return Ok(());
                    }
                }
                // A frame for an address that is not ours: the relay is broken.
                Some(Event::Deliver { .. }) => return Err(LinkError::Protocol),
                Some(Event::Unreachable { to }) => {
                    self.shared
                        .absent
                        .lock()
                        .unwrap()
                        .insert((self.relay.name.clone(), to), Instant::now() + ABSENT_FOR);
                }
                Some(Event::Pong) => quiet = Instant::now(),
                None => {
                    if quiet.elapsed() >= KEEPALIVE {
                        link.ping()?;
                        quiet = Instant::now();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::remote::paths::access::{Credentials, MemoryStore};
    use crate::remote::paths::relays::tests::relay;
    use crate::remote::paths::relays::RelayFingerprint;
    use zeroize::Zeroizing;

    /// Relays in memory: each a mailbox per address; a relay can be killed and revived.
    #[derive(Default)]
    pub(crate) struct FakeNet {
        relays: Mutex<HashMap<String, FakeRelay>>,
        /// Everything a relay received, per relay name, for the unlinkability checks.
        pub(crate) seen: Mutex<HashMap<String, Vec<Vec<u8>>>>,
    }

    #[derive(Default)]
    struct FakeRelay {
        alive: bool,
        pq: bool,
        generation: u64,
        boxes: HashMap<Addr, Vec<Event>>,
        attempts: Vec<Instant>,
    }

    impl FakeNet {
        pub(crate) fn add(&self, name: &str, pq: bool) {
            self.relays.lock().unwrap().insert(
                name.into(),
                FakeRelay {
                    alive: true,
                    pq,
                    ..FakeRelay::default()
                },
            );
        }

        pub(crate) fn kill(&self, name: &str) {
            let mut relays = self.relays.lock().unwrap();
            let r = relays.get_mut(name).unwrap();
            r.alive = false;
            r.generation += 1;
            r.boxes.clear();
        }

        pub(crate) fn revive(&self, name: &str) {
            self.relays.lock().unwrap().get_mut(name).unwrap().alive = true;
        }

        fn attempts(&self, name: &str) -> Vec<Instant> {
            self.relays.lock().unwrap()[name].attempts.clone()
        }

        fn record(&self, relay: &str, bytes: Vec<u8>) {
            self.seen
                .lock()
                .unwrap()
                .entry(relay.into())
                .or_default()
                .push(bytes);
        }
    }

    pub(crate) struct FakeConnector(pub(crate) Arc<FakeNet>);

    struct FakeLink {
        net: Arc<FakeNet>,
        relay: String,
        generation: u64,
        outer: OuterLayer,
        mine: Vec<Addr>,
    }

    impl FakeLink {
        fn alive(&self) -> Result<(), LinkError> {
            let relays = self.net.relays.lock().unwrap();
            let r = &relays[&self.relay];
            if r.alive && r.generation == self.generation {
                Ok(())
            } else {
                Err(LinkError::Io("connection reset".into()))
            }
        }
    }

    impl RelayLink for FakeLink {
        fn outer(&self) -> &OuterLayer {
            &self.outer
        }

        fn register(
            &mut self,
            key: &patina_link::AddressKey,
            // The guard comes from the own key, which differs per relay (link's tests).
            _own: &patina_link::AddressKey,
        ) -> Result<Addr, LinkError> {
            self.alive()?;
            // What the relay sees: the address and the public half of its key.
            let addr = key.address().0;
            self.net.record(&self.relay, addr.to_vec());
            self.net
                .record(&self.relay, key.public().as_bytes().to_vec());
            self.net
                .relays
                .lock()
                .unwrap()
                .get_mut(&self.relay)
                .unwrap()
                .boxes
                .entry(addr)
                .or_default();
            if !self.mine.contains(&addr) {
                self.mine.push(addr);
            }
            Ok(addr)
        }

        fn unregister(&mut self, addr: &Addr) -> Result<(), LinkError> {
            self.alive()?;
            self.mine.retain(|a| a != addr);
            if let Some(r) = self.net.relays.lock().unwrap().get_mut(&self.relay) {
                r.boxes.remove(addr);
            }
            Ok(())
        }

        fn send(&mut self, from: &Addr, to: &Addr, payload: &[u8]) -> Result<(), LinkError> {
            self.alive()?;
            if !self.mine.contains(from) {
                return Err(LinkError::Protocol);
            }
            let mut record = from.to_vec();
            record.extend_from_slice(to);
            record.extend_from_slice(payload);
            self.net.record(&self.relay, record);
            let mut relays = self.net.relays.lock().unwrap();
            let r = relays.get_mut(&self.relay).unwrap();
            let event = match r.boxes.get_mut(to) {
                Some(mailbox) => {
                    mailbox.push(Event::Deliver {
                        from: *from,
                        to: *to,
                        payload: payload.to_vec(),
                    });
                    return Ok(());
                }
                None => Event::Unreachable { to: *to },
            };
            r.boxes.get_mut(from).unwrap().push(event);
            Ok(())
        }

        fn recv(&mut self, wait: Duration) -> Result<Option<Event>, LinkError> {
            self.alive()?;
            let next = {
                let mut relays = self.net.relays.lock().unwrap();
                let r = relays.get_mut(&self.relay).unwrap();
                let full = self
                    .mine
                    .iter()
                    .find(|m| r.boxes.get(*m).is_some_and(|b| !b.is_empty()));
                full.map(|m| r.boxes.get_mut(m).unwrap().remove(0))
            };
            if next.is_none() {
                std::thread::sleep(wait.min(Duration::from_millis(5)));
            }
            Ok(next)
        }

        fn ping(&mut self) -> Result<(), LinkError> {
            self.alive()
        }
    }

    impl Connector for FakeConnector {
        fn connect(
            &self,
            relay: &Relay,
            pq_only: bool,
            access_key: &str,
        ) -> Result<Box<dyn RelayLink>, LinkError> {
            let mut relays = self.0.relays.lock().unwrap();
            let r = relays
                .get_mut(&relay.name)
                .ok_or(LinkError::Io("no such host".into()))?;
            r.attempts.push(Instant::now());
            if !r.alive {
                return Err(LinkError::Io("connection refused".into()));
            }
            let generation = r.generation;
            let pq = r.pq;
            drop(relays);
            // As the real client: the access key never goes to a relay without PQ then.
            if pq_only && !pq {
                return Err(LinkError::NotPq);
            }
            self.0.record(&relay.name, access_key.as_bytes().to_vec());
            Ok(Box::new(FakeLink {
                net: Arc::clone(&self.0),
                relay: relay.name.clone(),
                generation,
                outer: OuterLayer {
                    group: Some(if pq { "X25519MLKEM768" } else { "X25519" }.into()),
                    pq,
                    bound: true,
                },
                mine: Vec::new(),
            }))
        }

        fn redeem(
            &self,
            _relay: &Relay,
            _pq_only: bool,
            _code: &str,
        ) -> Result<(Zeroizing<String>, OuterLayer), LinkError> {
            Err(LinkError::Refused("not in the fake".into()))
        }

        fn probe(
            &self,
            relay: &Relay,
            _pq_only: bool,
        ) -> Result<(RelayFingerprint, OuterLayer), LinkError> {
            Ok((relay.fingerprint.clone(), OuterLayer::default()))
        }
    }

    pub(crate) fn fast() -> Backoff {
        Backoff {
            first: Duration::from_millis(40),
            max: Duration::from_millis(400),
            stable: Duration::from_secs(30),
        }
    }

    /// Relays `names` (each with its own fingerprint and key) and a store with credentials.
    pub(crate) fn relays_with_keys(names: &[&str]) -> (Vec<Relay>, Arc<MemoryStore>) {
        let store = Arc::new(MemoryStore::default());
        let relays: Vec<Relay> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let mut r = relay(n);
                r.fingerprint = RelayFingerprint::parse(&format!("{:064x}", i + 1)).unwrap();
                let key = Zeroizing::new(format!("prk1-key-of-{n}"));
                store.set(&r.fingerprint, &Credentials::new(key)).unwrap();
                r
            })
            .collect();
        (relays, store)
    }

    pub(crate) fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !f() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn start(net: &Arc<FakeNet>, names: &[&str], pq_only: bool) -> (Pool, mpsc::Receiver<Inbound>) {
        let (relays, store) = relays_with_keys(names);
        let (sink, rx) = mpsc::channel();
        let pool = Pool::start(Setup {
            relays,
            pq_only,
            connector: Arc::new(FakeConnector(Arc::clone(net))),
            store,
            sink,
            backoff: fast(),
            contacts: crate::remote::paths::contact::none(),
        });
        (pool, rx)
    }

    fn all_connected(pool: &Pool) -> bool {
        pool.status()
            .iter()
            .all(|(_, s)| matches!(s, RelayState::Connected { .. }))
    }

    #[test]
    fn contact_addresses_no_longer_wanted_are_given_back() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        let seeds = Arc::new(Mutex::new(vec![[1u8; 32], [2u8; 32]]));
        let wanted = Arc::clone(&seeds);
        let (relays, store) = relays_with_keys(&["a"]);
        let (sink, _rx) = mpsc::channel();
        let pool = Pool::start(Setup {
            relays,
            pq_only: true,
            connector: Arc::new(FakeConnector(Arc::clone(&net))),
            store,
            sink,
            backoff: fast(),
            contacts: Arc::new(move |_: &Relay| {
                wanted
                    .lock()
                    .unwrap()
                    .iter()
                    .map(patina_link::AddressKey::from_bytes)
                    .collect()
            }),
        });
        let held = |seed: [u8; 32]| {
            let addr = patina_link::AddressKey::from_bytes(&seed).address().0;
            net.relays.lock().unwrap()["a"].boxes.contains_key(&addr)
        };
        wait_for("both contacts", || held([1; 32]) && held([2; 32]));
        // The first device was blocked: its address is given back, the other one stays.
        seeds.lock().unwrap().remove(0);
        wait_for("the first contact given back", || !held([1; 32]));
        assert!(held([2; 32]));
        assert!(pool.address("a").is_some());
        pool.stop();
    }

    #[test]
    fn frames_fail_over_to_the_next_relay_when_one_dies() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        net.add("b", true);
        // Two devices on the same two relays.
        let (pc, pc_rx) = start(&net, &["a", "b"], true);
        let (laptop, laptop_rx) = start(&net, &["a", "b"], true);
        wait_for("connections", || {
            all_connected(&pc) && all_connected(&laptop)
        });
        let route = |p: &Pool| -> Vec<(String, Addr)> {
            ["a", "b"]
                .iter()
                .map(|r| (r.to_string(), p.address(r).unwrap()))
                .collect()
        };
        let to_laptop = route(&laptop);
        assert_eq!(pc.send_to(&to_laptop, b"one".to_vec()), Ok("a".into()));
        let got = laptop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got.payload, b"one");
        let Via::Relay { relay, peer } = &got.via else {
            panic!("{:?}", got.via)
        };
        assert_eq!((relay.as_str(), *peer), ("a", pc.address("a").unwrap()));
        // Relay a goes away: the next frame takes relay b.
        net.kill("a");
        wait_for("a down", || {
            matches!(pc.status()[0].1, RelayState::Down { .. })
        });
        assert_eq!(pc.send_to(&to_laptop, b"two".to_vec()), Ok("b".into()));
        let got = laptop_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got.payload, b"two");
        assert!(matches!(got.via, Via::Relay { ref relay, .. } if relay == "b"));
        // Nothing reachable at all: an error, not a hang.
        net.kill("b");
        wait_for("b down", || {
            matches!(pc.status()[1].1, RelayState::Down { .. })
        });
        assert_eq!(
            pc.send_to(&to_laptop, b"x".to_vec()),
            Err(SendError::NoPath)
        );
        // Relay a comes back: reconnected after the backoff, with a fresh registration.
        net.revive("a");
        wait_for("a again", || {
            matches!(pc.status()[0].1, RelayState::Connected { .. })
        });
        drop(pc_rx);
        pc.stop();
        laptop.stop();
    }

    #[test]
    fn reconnects_back_off() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        net.kill("a");
        let (pool, _rx) = start(&net, &["a"], true);
        wait_for("four attempts", || net.attempts("a").len() >= 4);
        let at = net.attempts("a");
        let gaps: Vec<Duration> = at.windows(2).map(|w| w[1] - w[0]).collect();
        // 40 ms, 80 ms, 160 ms (+ up to 20 % jitter): every wait longer than the one before.
        assert!(gaps[0] >= Duration::from_millis(40), "{gaps:?}");
        assert!(gaps[1] > gaps[0] && gaps[2] > gaps[1], "{gaps:?}");
        assert!(matches!(
            pool.status()[0].1,
            RelayState::Down {
                error: LinkError::Io(_),
                retry: Some(_)
            }
        ));
        pool.stop();
        let b = fast();
        assert!(b.wait(30) <= b.max.mul_f64(1.2));
    }

    #[test]
    fn the_outer_layer_is_reported_and_pq_only_refuses_a_relay_without_it() {
        let net = Arc::new(FakeNet::default());
        net.add("pq", true);
        net.add("classic", false);
        let (pool, _rx) = start(&net, &["pq", "classic"], true);
        wait_for("states", || {
            let s = pool.status();
            matches!(s[0].1, RelayState::Connected { .. })
                && matches!(s[1].1, RelayState::Down { .. })
        });
        let s = pool.status();
        let RelayState::Connected { outer } = &s[0].1 else {
            unreachable!()
        };
        assert!(outer.pq);
        assert_eq!(outer.group.as_deref(), Some("X25519MLKEM768"));
        assert!(matches!(
            s[1].1,
            RelayState::Down {
                error: LinkError::NotPq,
                ..
            }
        ));
        // The refused relay never got an address registered.
        assert!(pool.address("classic").is_none());
        pool.stop();
        // Without "only post-quantum" it connects and reports the classical group.
        let (pool, _rx) = start(&net, &["classic"], false);
        wait_for("classic", || all_connected(&pool));
        let RelayState::Connected { outer } = &pool.status()[0].1 else {
            unreachable!()
        };
        assert_eq!((outer.pq, outer.group.as_deref()), (false, Some("X25519")));
        pool.stop();
    }

    #[test]
    fn addresses_and_keys_differ_per_relay_and_nothing_is_shared() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        net.add("b", true);
        let (pool, _rx) = start(&net, &["a", "b"], true);
        let (peer, _peer_rx) = start(&net, &["a", "b"], true);
        wait_for("connections", || {
            all_connected(&pool) && all_connected(&peer)
        });
        let (a, b) = (pool.address("a").unwrap(), pool.address("b").unwrap());
        assert_ne!(a, b);
        pool.send_via("a", &peer.address("a").unwrap(), b"sealed-1".to_vec())
            .unwrap();
        pool.send_via("b", &peer.address("b").unwrap(), b"sealed-2".to_vec())
            .unwrap();
        wait_for("records", || {
            let seen = net.seen.lock().unwrap();
            seen.get("a").is_some_and(|v| v.len() >= 5)
                && seen.get("b").is_some_and(|v| v.len() >= 5)
        });
        // No sequence of 8 bytes that relay a saw (keys, address secrets, addresses) shows up
        // at relay b, apart from the payloads the test chose.
        let seen = net.seen.lock().unwrap();
        let strip = |v: &Vec<u8>| -> Vec<u8> {
            let mut v = v.clone();
            for p in [&b"sealed-1"[..], b"sealed-2", b"prk1-key-of-"] {
                if let Some(i) = v.windows(p.len()).position(|w| w == p) {
                    v.drain(i..i + p.len());
                }
            }
            v
        };
        let at_a: Vec<Vec<u8>> = seen["a"].iter().map(strip).collect();
        let at_b: Vec<Vec<u8>> = seen["b"].iter().map(strip).collect();
        for x in &at_a {
            for window in x.windows(8) {
                assert!(
                    !at_b.iter().any(|y| y.windows(8).any(|w| w == window)),
                    "shared bytes {window:02x?}"
                );
            }
        }
        drop(seen);
        pool.stop();
        peer.stop();
    }

    #[test]
    fn a_relay_without_access_key_waits_for_one() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        let (sink, _rx) = mpsc::channel();
        let pool = Pool::start(Setup {
            relays: vec![relay("a")],
            pq_only: true,
            connector: Arc::new(FakeConnector(Arc::clone(&net))),
            store: Arc::new(MemoryStore::default()),
            sink,
            backoff: fast(),
            contacts: crate::remote::paths::contact::none(),
        });
        wait_for("down", || {
            matches!(
                pool.status()[0].1,
                RelayState::Down {
                    error: LinkError::NoAccessKey,
                    ..
                }
            )
        });
        assert!(net.attempts("a").is_empty(), "connected without a key");
        assert_eq!(
            pool.send_via("x", &[0; 16], Vec::new()),
            Err(SendError::UnknownRelay)
        );
        pool.stop();
    }

    #[test]
    fn a_device_absent_at_a_relay_is_reached_through_the_next() {
        let net = Arc::new(FakeNet::default());
        net.add("a", true);
        net.add("b", true);
        let (pc, _pc_rx) = start(&net, &["a", "b"], true);
        let (laptop, laptop_rx) = start(&net, &["b"], true);
        wait_for("connections", || {
            all_connected(&pc) && all_connected(&laptop)
        });
        // The laptop's address at a is stale (it is not there).
        let route = vec![
            ("a".to_string(), [9u8; 16]),
            ("b".to_string(), laptop.address("b").unwrap()),
        ];
        assert_eq!(pc.send_to(&route, b"1".to_vec()), Ok("a".into()));
        wait_for("absent", || pc.absent("a", &[9u8; 16]));
        assert_eq!(pc.send_to(&route, b"2".to_vec()), Ok("b".into()));
        assert_eq!(
            laptop_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .payload,
            b"2"
        );
        pc.stop();
        laptop.stop();
    }
}
