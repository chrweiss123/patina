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
pub const UNCONFIRMED: Duration = Duration::from_secs(30);
/// Most direct connections at once.
const MAX_CONNECTIONS: usize = 32;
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
            if ip.is_unspecified() || ip.is_multicast() || (addr.port() == 0 && !cfg!(test))
            {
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

fn accept_loop(listener: TcpListener, shared: Arc<Shared>, sink: mpsc::Sender<Inbound>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let full = shared.conns.lock().unwrap().len() >= MAX_CONNECTIONS;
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
