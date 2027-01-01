// SPDX-License-Identifier: GPL-3.0-or-later
//! The direct path (LAN, WireGuard): sealed link frames on plain TCP, each with a `u32`
//! big-endian length in front, without a relay. The end-to-end layer encrypts and
//! authenticates everything; the direct path adds no outer layer of its own.
//!
//! Incoming connections only when the user switched the direct path on (and the policy allows
//! it), and only on the approved addresses: each is bound on its own, an unspecified address
//! (0.0.0.0, ::) is never accepted, so no other interface ever answers. The listener itself
//! never sends a byte: whether a peer gets an answer, the end-to-end layer decides (an unknown
//! device gets none). A connection the end-to-end layer has not accepted ([`Direct::confirm`])
//! within [`UNCONFIRMED`] is closed silently, and an address that keeps doing that is braked.
//! Unconfirmed connections get at most [`MAX_UNCONFIRMED`] of the [`MAX_CONNECTIONS`] slots,
//! at most [`MAX_UNCONFIRMED_PER_NET`] per IPv4 address or IPv6 /64, and at most
//! [`MAX_UNCONFIRMED_PER_SITE`] per IPv6 /48, so a stranger who changes addresses cannot keep
//! paired devices out.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use patina_link::frame::MAX_FRAME_LEN;

use super::{Inbound, Via};

/// An unconfirmed connection is closed after this long.
/// Long enough for the handshake (about 45 KB each way with FrodoKEM) on a slow link.
#[cfg_attr(test, allow(dead_code, reason = "the tests use a shorter wait"))]
pub const UNCONFIRMED: Duration = Duration::from_secs(20);
/// Most direct connections at once.
const MAX_CONNECTIONS: usize = 32;
/// Most unconfirmed connections at once (the other slots are for accepted peers).
const MAX_UNCONFIRMED: usize = MAX_CONNECTIONS / 2;
/// Most unconfirmed connections at once from one IPv4 address or IPv6 /64.
const MAX_UNCONFIRMED_PER_NET: usize = 4;
/// Most unconfirmed connections at once from one IPv6 /48 (a site often holds many /64s).
const MAX_UNCONFIRMED_PER_SITE: usize = 8;
/// Unconfirmed closes from one address within [`BRAKE_WINDOW`] before it is refused.
const BRAKE_AFTER: usize = 8;
/// Most addresses the brake remembers.
const MAX_SOURCES: usize = 4096;
const BRAKE_WINDOW: Duration = Duration::from_secs(60);
/// How often the accept loops look whether they should stop.
const POLL: Duration = Duration::from_millis(50);
/// A confirmed connection without traffic for this long is dead (the session pings).
const IDLE: Duration = Duration::from_secs(120);
/// Most time one frame (up to `MAX_FRAME_LEN`) may take to be written.
const WRITE_FOR: Duration = Duration::from_secs(30);

struct Conn {
    stream: TcpStream,
    peer: SocketAddr,
    opened: Instant,
    confirmed: bool,
    /// Opened by this device ([`Direct::connect`]), not accepted.
    ours: bool,
}

#[derive(Default)]
struct Shared {
    conns: Mutex<HashMap<u64, Conn>>,
    /// Unconfirmed closes per source address.
    failures: Mutex<HashMap<IpAddr, Vec<Instant>>>,
    next: AtomicU64,
    stop: AtomicBool,
}

/// Why a direct frame could not be sent.
#[derive(Debug, PartialEq, Eq)]
pub enum DirectError {
    /// No such connection (closed meanwhile).
    Closed,
    TooLarge,
}

/// The running direct path: listeners on the approved addresses and the open connections.
pub struct Direct {
    shared: Arc<Shared>,
    sink: mpsc::Sender<Inbound>,
    bound: Vec<SocketAddr>,
    threads: Vec<JoinHandle<()>>,
}

impl Direct {
    /// Listens on each of `listen` (refusing unspecified addresses). Returns the path and the
    /// addresses that could not be used, with why.
    pub fn start(
        listen: &[SocketAddr],
        sink: mpsc::Sender<Inbound>,
    ) -> (Direct, Vec<(SocketAddr, io::Error)>) {
        let shared = Arc::new(Shared::default());
        let mut direct = Direct {
            shared,
            sink,
            bound: Vec::new(),
            threads: Vec::new(),
        };
        let mut failed = Vec::new();
        for addr in listen {
            // Port 0 only in tests (the system picks one); the settings never save it.
            // Canonical: `::ffff:0.0.0.0` is 0.0.0.0 (every IPv4 interface).
            let ip = addr.ip().to_canonical();
            if ip.is_unspecified() || ip.is_multicast() || (addr.port() == 0 && !cfg!(test)) {
                failed.push((
                    *addr,
                    io::Error::new(io::ErrorKind::InvalidInput, "not a concrete address"),
                ));
                continue;
            }
            match TcpListener::bind(addr).and_then(|l| l.set_nonblocking(true).map(|()| l)) {
                Ok(listener) => {
                    let local = listener.local_addr().unwrap_or(*addr);
                    direct.bound.push(local);
                    let shared = Arc::clone(&direct.shared);
                    let sink = direct.sink.clone();
                    if let Ok(t) = std::thread::Builder::new()
                        .name("direct path".into())
                        .spawn(move || accept_loop(listener, shared, sink))
                    {
                        direct.threads.push(t);
                    }
                }
                Err(e) => failed.push((*addr, e)),
            }
        }
        let shared = Arc::clone(&direct.shared);
        if let Ok(t) = std::thread::Builder::new()
            .name("direct reaper".into())
            .spawn(move || reaper(shared))
        {
            direct.threads.push(t);
        }
        (direct, failed)
    }

    /// The addresses actually listened on (with the ports the system chose for port 0 in
    /// tests).
    #[cfg(test)]
    pub fn bound(&self) -> &[SocketAddr] {
        &self.bound
    }

    /// Opens a direct connection to a paired device (initiator side). Its frames arrive like
    /// incoming ones; it counts as confirmed (we chose to call it).
    pub fn connect(&self, addr: SocketAddr, timeout: Duration) -> io::Result<u64> {
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        Ok(add(&self.shared, &self.sink, stream, addr, true))
    }

    /// The end-to-end layer accepted the peer on `conn` (authenticated handshake).
    pub fn confirm(&self, conn: u64) {
        if let Some(c) = self.shared.conns.lock().unwrap().get_mut(&conn) {
            c.confirmed = true;
        }
    }

    pub fn send(&self, conn: u64, payload: &[u8]) -> Result<(), DirectError> {
        if payload.len() > MAX_FRAME_LEN {
            return Err(DirectError::TooLarge);
        }
        let mut stream = {
            let conns = self.shared.conns.lock().unwrap();
            let c = conns.get(&conn).ok_or(DirectError::Closed)?;
            c.stream.try_clone().map_err(|_| DirectError::Closed)?
        };
        let mut frame = Vec::with_capacity(4 + payload.len());
        frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        frame.extend_from_slice(payload);
        stream.write_all(&frame).map_err(|_| {
            close(&self.shared, conn);
            DirectError::Closed
        })
    }

    pub fn close(&self, conn: u64) {
        close(&self.shared, conn);
    }

    /// Closes `conn` if a peer opened it (the end-to-end layer ended its last session there);
    /// a connection this device opened stays for its own session.
    pub fn close_incoming(&self, conn: u64) {
        let incoming = self
            .shared
            .conns
            .lock()
            .unwrap()
            .get(&conn)
            .is_some_and(|c| !c.ours);
        if incoming {
            close(&self.shared, conn);
        }
    }

    /// The open connections and their peers (for the status display).
    #[cfg(test)]
    pub fn connections(&self) -> Vec<(u64, SocketAddr, bool)> {
        let conns = self.shared.conns.lock().unwrap();
        let mut list: Vec<_> = conns
            .iter()
            .map(|(id, c)| (*id, c.peer, c.confirmed))
            .collect();
        list.sort_unstable();
        list
    }

    #[cfg(test)]
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Stops listening and closes every connection (the threads are joined when it drops).
    pub fn halt(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let ids: Vec<u64> = self.shared.conns.lock().unwrap().keys().copied().collect();
        for id in ids {
            close(&self.shared, id);
        }
    }

    fn shutdown(&mut self) {
        self.halt();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Direct {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Closes `conn`; one that was never confirmed counts against its address (the brake).
fn close(shared: &Shared, conn: u64) {
    let removed = shared.conns.lock().unwrap().remove(&conn);
    if let Some(c) = removed {
        let _ = c.stream.shutdown(Shutdown::Both);
        if !c.confirmed && !shared.stop.load(Ordering::SeqCst) {
            failed(shared, c.peer.ip());
        }
    }
}

/// Counts an unconfirmed close against `ip`; at most [`MAX_SOURCES`] addresses are kept.
fn failed(shared: &Shared, ip: IpAddr) {
    let mut failures = shared.failures.lock().unwrap();
    if !failures.contains_key(&ip) && failures.len() >= MAX_SOURCES {
        failures.retain(|_, list| {
            list.retain(|t| t.elapsed() < BRAKE_WINDOW);
            !list.is_empty()
        });
        if failures.len() >= MAX_SOURCES {
            return;
        }
    }
    failures.entry(ip).or_default().push(Instant::now());
}

fn braked(shared: &Shared, ip: IpAddr) -> bool {
    let mut failures = shared.failures.lock().unwrap();
    let Some(list) = failures.get_mut(&ip) else {
        return false;
    };
    list.retain(|t| t.elapsed() < BRAKE_WINDOW);
    let braked = list.len() >= BRAKE_AFTER;
    if list.is_empty() {
        failures.remove(&ip);
    }
    braked
}

/// The network a peer address belongs to for the limits: the IPv4 address, or the IPv6 /64
/// (one host or LAN usually holds a whole /64).
fn net(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => IpAddr::V6(std::net::Ipv6Addr::from(u128::from(a) & (u128::MAX << 64))),
        v4 => v4,
    }
}

/// The IPv6 /48 of a peer address; none for IPv4 (also IPv4-mapped).
fn site(ip: IpAddr) -> Option<u128> {
    match ip.to_canonical() {
        IpAddr::V6(a) => Some(u128::from(a) & (u128::MAX << 80)),
        IpAddr::V4(_) => None,
    }
}

/// What [`counts`] found for a new connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    all: usize,
    unconfirmed: usize,
    /// Unconfirmed from the same network ([`net`]).
    same: usize,
    /// Unconfirmed from the same IPv6 /48 ([`site`]); 0 for IPv4.
    same_site: usize,
}

impl Counts {
    /// Over the share of its own network or /48: the address counts towards the brake.
    fn over_share(self) -> bool {
        self.same >= MAX_UNCONFIRMED_PER_NET || self.same_site >= MAX_UNCONFIRMED_PER_SITE
    }

    /// Whether a new unconfirmed connection fits.
    fn fits(self) -> bool {
        self.all < MAX_CONNECTIONS && self.unconfirmed < MAX_UNCONFIRMED && !self.over_share()
    }
}

/// Counts `conns` (peer, confirmed) for a new connection from `ip`.
fn counts(conns: impl Iterator<Item = (IpAddr, bool)>, ip: IpAddr) -> Counts {
    let (net, site) = (self::net(ip), self::site(ip));
    let mut c = Counts::default();
    for (peer, confirmed) in conns {
        c.all += 1;
        if !confirmed {
            c.unconfirmed += 1;
            c.same += usize::from(self::net(peer) == net);
            c.same_site += usize::from(site.is_some() && self::site(peer) == site);
        }
    }
    c
}

/// Whether a new unconfirmed connection from `ip` fits next to `conns` (peer, confirmed).
#[cfg(test)]
fn room(conns: impl Iterator<Item = (IpAddr, bool)>, ip: IpAddr) -> bool {
    counts(conns, ip).fits()
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>, sink: mpsc::Sender<Inbound>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let counted = counts(
                    shared
                        .conns
                        .lock()
                        .unwrap()
                        .values()
                        .map(|c| (c.peer.ip(), c.confirmed)),
                    peer.ip(),
                );
                // Over its own network's or /48's share: that address counts towards the brake
                // too (refusing it only would let it knock without end). A full table alone
                // does not, or a flood from elsewhere would brake paired devices.
                if counted.over_share() {
                    failed(&shared, peer.ip());
                }
                let full = !counted.fits();
                if full || braked(&shared, peer.ip()) {
                    // Closed without a byte.
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let _ = stream.set_nonblocking(false);
                add(&shared, &sink, stream, peer, false);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(_) => std::thread::sleep(POLL),
        }
    }
}

fn add(
    shared: &Arc<Shared>,
    sink: &mpsc::Sender<Inbound>,
    stream: TcpStream,
    peer: SocketAddr,
    confirmed: bool,
) -> u64 {
    let id = shared.next.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(IDLE));
    // A peer that stops reading must not hold the sending thread.
    let _ = stream.set_write_timeout(Some(WRITE_FOR));
    let Ok(reader) = stream.try_clone() else {
        return id;
    };
    shared.conns.lock().unwrap().insert(
        id,
        Conn {
            stream,
            peer,
            opened: Instant::now(),
            confirmed,
            // Only the connections this device opens start confirmed.
            ours: confirmed,
        },
    );
    let shared = Arc::clone(shared);
    let sink = sink.clone();
    let spawned = std::thread::Builder::new()
        .name("direct conn".into())
        .spawn(move || {
            read_loop(reader, id, peer.ip(), &sink);
            close(&shared, id);
        });
    if spawned.is_err() {
        log::warn!("direct path: no thread for a connection");
    }
    id
}

fn read_loop(mut stream: TcpStream, conn: u64, ip: IpAddr, sink: &mpsc::Sender<Inbound>) {
    loop {
        let mut len = [0u8; 4];
        if stream.read_exact(&mut len).is_err() {
            return;
        }
        let len = u32::from_be_bytes(len) as usize;
        // Checked before anything is allocated; a frame too large ends the connection.
        if len > MAX_FRAME_LEN {
            return;
        }
        let mut payload = vec![0u8; len];
        if stream.read_exact(&mut payload).is_err() {
            return;
        }
        let inbound = Inbound {
            via: Via::Direct { conn, ip },
            payload,
        };
        if sink.send(inbound).is_err() {
            return;
        }
    }
}

/// Closes connections that were not confirmed in time, and counts them against their address.
fn reaper(shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(POLL);
        let expired: Vec<u64> = shared
            .conns
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, c)| !c.confirmed && c.opened.elapsed() >= unconfirmed())
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            close(&shared, id);
        }
    }
}

#[cfg(not(test))]
fn unconfirmed() -> Duration {
    UNCONFIRMED
}

/// Tests: a short wait (long enough for a debug-build handshake on a busy machine).
#[cfg(test)]
fn unconfirmed() -> Duration {
    Duration::from_secs(3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::paths::pool::tests::wait_for;

    fn frame(payload: &[u8]) -> Vec<u8> {
        let mut f = (payload.len() as u32).to_be_bytes().to_vec();
        f.extend_from_slice(payload);
        f
    }

    #[test]
    fn only_approved_addresses_listen_and_never_an_unspecified_one() {
        let (sink, _rx) = mpsc::channel();
        let (direct, failed) = Direct::start(
            &[
                "127.0.0.1:0".parse().unwrap(),
                "0.0.0.0:0".parse().unwrap(),
                "[::]:0".parse().unwrap(),
                // The IPv4-mapped form of 0.0.0.0 listens on every IPv4 interface too.
                "[::ffff:0.0.0.0]:0".parse().unwrap(),
            ],
            sink,
        );
        assert_eq!(direct.bound().len(), 1);
        assert_eq!(failed.len(), 3);
        let port = direct.bound()[0].port();
        // The approved address answers the TCP handshake; another loopback address of the
        // same machine (another "interface") does not.
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
        let refused = TcpStream::connect(("127.0.0.2", port));
        assert!(refused.is_err(), "{refused:?}");
        direct.stop();
    }

    #[test]
    fn frames_arrive_and_answers_go_back_only_when_sent() {
        let (sink, rx) = mpsc::channel();
        let (direct, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink);
        let mut peer = TcpStream::connect(direct.bound()[0]).unwrap();
        peer.write_all(&frame(b"hello")).unwrap();
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got.payload, b"hello");
        let Via::Direct { conn, .. } = got.via else {
            panic!()
        };
        direct.confirm(conn);
        direct.send(conn, b"answer").unwrap();
        let mut back = [0u8; 10];
        peer.read_exact(&mut back).unwrap();
        assert_eq!(&back, &frame(b"answer")[..]);
        assert_eq!(
            direct.connections(),
            [(conn, peer.local_addr().unwrap(), true)]
        );
        // Outgoing connections work the same way.
        let (sink2, rx2) = mpsc::channel();
        let (other, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink2);
        let out = direct
            .connect(other.bound()[0], Duration::from_secs(2))
            .unwrap();
        direct.send(out, b"ping").unwrap();
        assert_eq!(
            rx2.recv_timeout(Duration::from_secs(5)).unwrap().payload,
            b"ping"
        );
        direct.stop();
        other.stop();
    }

    /// When the end-to-end layer ends the last session of a peer's connection, the connection
    /// goes (a confirmed one would otherwise stay as long as the peer sends something); one this
    /// device opened stays.
    #[test]
    fn the_end_of_its_session_closes_a_peers_connection_but_not_our_own() {
        let (sink, rx) = mpsc::channel();
        let (direct, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink);
        let mut peer = TcpStream::connect(direct.bound()[0]).unwrap();
        peer.write_all(&frame(b"hello")).unwrap();
        let Via::Direct { conn, .. } = rx.recv_timeout(Duration::from_secs(5)).unwrap().via else {
            panic!()
        };
        direct.confirm(conn);
        let (sink2, _rx2) = mpsc::channel();
        let (other, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink2);
        let out = direct
            .connect(other.bound()[0], Duration::from_secs(2))
            .unwrap();
        direct.close_incoming(out);
        direct.close_incoming(conn);
        assert_eq!(
            direct.connections().iter().map(|c| c.0).collect::<Vec<_>>(),
            [out]
        );
        // The peer sees its connection end.
        peer.set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        let mut byte = [0u8; 1];
        assert!(matches!(peer.read(&mut byte), Ok(0) | Err(_)));
        direct.stop();
        other.stop();
    }

    #[test]
    fn unconfirmed_connections_leave_room_for_accepted_peers() {
        let v6 = |n: u128| IpAddr::V6(std::net::Ipv6Addr::from(n));
        // A stranger with many addresses in one /64 gets a few slots only.
        let same_net: Vec<_> = (0..MAX_UNCONFIRMED_PER_NET as u128)
            .map(|n| (v6((1 << 64) + n), false))
            .collect();
        assert!(!room(same_net.iter().copied(), v6((1 << 64) + 999)));
        assert!(room(same_net.iter().copied(), v6(2 << 64)));
        // With many /48s, at most half the slots; the rest stay for accepted peers.
        let spread: Vec<_> = (0..MAX_UNCONFIRMED as u128)
            .map(|n| (v6((n + 10) << 80), false))
            .collect();
        assert!(!room(spread.iter().copied(), v6(9 << 80)));
        let accepted = (0..MAX_CONNECTIONS - MAX_UNCONFIRMED).map(|n| (v6(n as u128), true));
        let fewer = spread[1..].iter().copied();
        assert!(room(accepted.clone().chain(fewer.clone()), v6(9 << 80)));
        assert!(!room(
            accepted.chain(fewer).chain([(v6(5), true)]),
            v6(9 << 80)
        ));
        // IPv4 counts per address, also in its IPv6-mapped form.
        let v4: IpAddr = "192.0.2.1".parse().unwrap();
        let mapped: IpAddr = "::ffff:192.0.2.1".parse().unwrap();
        let four = [(v4, false); MAX_UNCONFIRMED_PER_NET];
        assert!(!room(four.iter().copied(), mapped));
        assert!(room(four.iter().copied(), "192.0.2.2".parse().unwrap()));
    }

    #[test]
    fn one_ipv6_site_gets_a_limited_share_of_the_unconfirmed_slots() {
        let v6 = |n: u128| IpAddr::V6(std::net::Ipv6Addr::from(n));
        // One /48, every connection from another /64 in it.
        let site = 0x2001_0db8_0001_u128 << 80;
        let held: Vec<_> = (0..MAX_UNCONFIRMED_PER_SITE as u128)
            .map(|n| (v6(site + ((n + 1) << 64) + 1), false))
            .collect();
        let next = v6(site + (0xffff << 64) + 1);
        assert_eq!(counts(held.iter().copied(), next).same, 0);
        assert!(counts(held.iter().copied(), next).over_share());
        assert!(!room(held.iter().copied(), next));
        // Below the limit it fits; accepted peers of the /48 do not count.
        assert!(room(held[1..].iter().copied(), next));
        let accepted = held.iter().map(|(ip, _)| (*ip, true));
        assert!(room(accepted, next));
        // Another /48 still gets a slot.
        let other = v6((0x2001_0db8_0002_u128 << 80) + 1);
        assert!(!counts(held.iter().copied(), other).over_share());
        assert!(room(held.iter().copied(), other));
        // IPv4 has no /48: as many addresses (also IPv6-mapped) leave room for another one.
        let v4: Vec<_> = (1..=MAX_UNCONFIRMED_PER_SITE)
            .map(|n| (format!("192.0.2.{n}").parse().unwrap(), false))
            .collect();
        assert!(room(v4.iter().copied(), "192.0.2.99".parse().unwrap()));
        let mapped: Vec<_> = (1..=MAX_UNCONFIRMED_PER_SITE)
            .map(|n| (format!("::ffff:192.0.2.{n}").parse().unwrap(), false))
            .collect();
        assert!(room(
            mapped.iter().copied(),
            "::ffff:192.0.2.99".parse().unwrap()
        ));
    }

    #[test]
    fn one_address_cannot_hold_all_unconfirmed_slots() {
        let (sink, rx) = mpsc::channel();
        let (direct, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink);
        let addr = direct.bound()[0];
        let mut held = Vec::new();
        for _ in 0..MAX_UNCONFIRMED_PER_NET {
            let mut s = TcpStream::connect(addr).unwrap();
            s.write_all(&frame(b"x")).unwrap();
            assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
            held.push(s);
        }
        let mut extra = TcpStream::connect(addr).unwrap();
        let _ = extra.write_all(&frame(b"y"));
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());
        direct.stop();
    }

    #[test]
    fn the_brake_memory_stays_bounded_under_changing_addresses() {
        let shared = Shared::default();
        for n in 0..(MAX_SOURCES as u32 * 3) {
            let ip = IpAddr::V6(std::net::Ipv6Addr::from(u128::from(n) + 1));
            assert!(!braked(&shared, ip));
            failed(&shared, ip);
        }
        assert!(shared.failures.lock().unwrap().len() <= MAX_SOURCES);
    }

    #[test]
    fn an_address_over_its_share_of_unconfirmed_slots_is_braked() {
        let (sink, _rx) = mpsc::channel();
        let (direct, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink);
        let addr = direct.bound()[0];
        // Four connections kept open fill this address's share.
        let held: Vec<_> = (0..MAX_UNCONFIRMED_PER_NET)
            .map(|_| TcpStream::connect(addr).unwrap())
            .collect();
        wait_for("held", || {
            direct.connections().len() == MAX_UNCONFIRMED_PER_NET
        });
        // Every further knock is refused and counts towards the brake.
        for _ in 0..BRAKE_AFTER {
            drop(TcpStream::connect(addr).unwrap());
        }
        wait_for("brake", || {
            braked(&direct.shared, "127.0.0.1".parse().unwrap())
        });
        drop(held);
        direct.stop();
    }

    #[test]
    fn an_unconfirmed_peer_gets_no_answer_and_is_braked() {
        let (sink, rx) = mpsc::channel();
        let (direct, _) = Direct::start(&["127.0.0.1:0".parse().unwrap()], sink);
        let addr = direct.bound()[0];
        let mut stranger = TcpStream::connect(addr).unwrap();
        stranger.write_all(&frame(b"handshake")).unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        // Nobody confirms it: closed without a single byte.
        stranger
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = [0u8; 1];
        assert_eq!(stranger.read(&mut buf).unwrap_or(0), 0);
        // An oversized frame ends the connection at once.
        let mut big = TcpStream::connect(addr).unwrap();
        big.write_all(&((MAX_FRAME_LEN as u32) + 1).to_be_bytes())
            .unwrap();
        big.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(big.read(&mut buf).unwrap_or(0), 0);
        // After enough of that, the address is refused at once.
        for _ in 0..BRAKE_AFTER {
            drop(TcpStream::connect(addr).unwrap());
        }
        wait_for("brake", || {
            direct.connections().is_empty() && braked(&direct.shared, "127.0.0.1".parse().unwrap())
        });
        let mut late = TcpStream::connect(addr).unwrap();
        late.write_all(&frame(b"again")).unwrap();
        late.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        assert_eq!(late.read(&mut buf).unwrap_or(0), 0);
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        direct.stop();
    }
}
