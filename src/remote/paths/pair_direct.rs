// SPDX-License-Identifier: GPL-3.0-or-later
//! Pairing on the direct path (LAN, WireGuard) without a relay: the devices part's
//! [`Rendezvous`] on plain TCP, each frame with a `u32` big-endian length in front, like the
//! direct path. Every pairing message is already protected by the pairing protocol (the code
//! is never sent), so the network sees only ciphertext.
//!
//! Only when the user starts it. The device that shows the code listens on its approved direct
//! addresses, with the same checks as the direct path (never 0.0.0.0, ::, `::ffff:0.0.0.0` or
//! a multicast address); while the direct path itself holds an address, the pairing takes a
//! free port on the same address. The listener takes exactly one connection and closes at
//! once, so a second device is refused; it also closes when the pairing window ends and when
//! the pairing ends. A failed pairing on a connection counts towards a brake: after
//! [`BRAKE_AFTER`] failures within [`BRAKE_WINDOW`] no listener starts until the oldest one
//! is out of the window. The device that enters the code connects to the address the user
//! typed; nothing is discovered or broadcast.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use patina_link::frame::MAX_FRAME_LEN;
use patina_link::PairingInvite;

use crate::i18n::tr;
use crate::remote::devices::pairing::{PairingChannel, Rendezvous};

/// Failed direct pairings within [`BRAKE_WINDOW`] before no listener starts.
pub const BRAKE_AFTER: usize = 3;
pub const BRAKE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How long the entering device tries to reach the address.
const CONNECT_FOR: Duration = Duration::from_secs(10);
/// How often the listener looks for a connection.
const POLL: Duration = Duration::from_millis(50);
/// Most time one frame may take to be written.
const WRITE_FOR: Duration = Duration::from_secs(30);
/// Once a peer connected, its first message must come within this (a silent connection does
/// not hold the one pairing for the whole window).
const FIRST_FRAME_FOR: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(30)
};

/// The failed direct pairings of this device (kept by the application across pairings).
#[derive(Clone, Default)]
pub struct DirectBrake(Arc<Mutex<Vec<Instant>>>);

impl DirectBrake {
    fn engaged(&self, now: Instant) -> bool {
        let mut failures = self.0.lock().unwrap_or_else(|p| p.into_inner());
        failures.retain(|at| now.duration_since(*at) < BRAKE_WINDOW);
        failures.len() >= BRAKE_AFTER
    }

    fn failed(&self, now: Instant) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).push(now);
    }
}

/// A concrete address: never unspecified, multicast or the IPv4 broadcast address.
fn concrete(ip: IpAddr) -> bool {
    // Canonical: `::ffff:0.0.0.0` is 0.0.0.0.
    let ip = ip.to_canonical();
    !ip.is_unspecified() && !ip.is_multicast() && !matches!(ip, IpAddr::V4(v4) if v4.is_broadcast())
}

enum Mode {
    /// Bound listeners (taken by the one [`Rendezvous::listen`]) and when they close.
    Listen {
        listeners: Mutex<Option<Vec<TcpListener>>>,
        bound: Vec<SocketAddr>,
        until: Instant,
    },
    Connect(SocketAddr),
}

/// One direct pairing: either this device listens, or it connects to the address the user
/// typed.
pub struct DirectRendezvous {
    mode: Mode,
    brake: DirectBrake,
    /// A peer connected (only then does a failure count towards the brake).
    accepted: Arc<AtomicBool>,
}

impl DirectRendezvous {
    /// Listens on each of the approved `addresses` for `window` at most.
    pub fn listen_on(
        addresses: &[SocketAddr],
        window: Duration,
        brake: &DirectBrake,
    ) -> Result<DirectRendezvous, &'static str> {
        if brake.engaged(Instant::now()) {
            return Err(tr(
                "Too many direct pairings failed. Wait a few minutes or pair through a relay.",
            ));
        }
        let mut listeners = Vec::new();
        for addr in addresses {
            // Port 0 only in tests (the system picks one); the settings never save it.
            if !concrete(addr.ip()) || (addr.port() == 0 && !cfg!(test)) {
                continue;
            }
            let bound = TcpListener::bind(addr).or_else(|e| match e.kind() {
                // The direct path holds it: a free port on the same approved address.
                io::ErrorKind::AddrInUse => TcpListener::bind(SocketAddr::new(addr.ip(), 0)),
                _ => Err(e),
            });
            match bound.and_then(|l| l.set_nonblocking(true).map(|()| l)) {
                Ok(listener) => listeners.push(listener),
                Err(e) => log::warn!("direct pairing: cannot listen on {addr}: {e}"),
            }
        }
        if listeners.is_empty() {
            return Err(tr(
                "The direct pairing could not listen on any approved address of the direct path.",
            ));
        }
        let bound = listeners
            .iter()
            .filter_map(|l| l.local_addr().ok())
            .collect();
        Ok(DirectRendezvous {
            mode: Mode::Listen {
                listeners: Mutex::new(Some(listeners)),
                bound,
                until: Instant::now() + window,
            },
            brake: brake.clone(),
            accepted: Arc::default(),
        })
    }

    /// Connects to the other device at `addr` (typed by the user).
    pub fn to(addr: SocketAddr) -> Result<DirectRendezvous, &'static str> {
        if !concrete(addr.ip()) || addr.port() == 0 {
            return Err(tr("This is not an address of a single device with a port."));
        }
        Ok(DirectRendezvous {
            mode: Mode::Connect(addr),
            brake: DirectBrake::default(),
            accepted: Arc::default(),
        })
    }
}

struct Channel {
    /// Until a peer connected: the listeners and when they close.
    listeners: Vec<TcpListener>,
    until: Instant,
    stream: Option<TcpStream>,
    /// Bytes of the next frame read so far.
    buf: Vec<u8>,
    accepted: Arc<AtomicBool>,
    /// After the connection came in: when its first frame must be there.
    first_by: Option<Instant>,
}

fn connected(stream: TcpStream) -> io::Result<TcpStream> {
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(WRITE_FOR))?;
    stream.set_nodelay(true)?;
    Ok(stream)
}

impl Channel {
    /// Waits for the one connection until `end`; the listeners close as soon as it came or the
    /// window is over.
    fn accept(&mut self, end: Instant) -> io::Result<bool> {
        loop {
            if Instant::now() >= self.until {
                self.listeners.clear();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "pairing window over",
                ));
            }
            for listener in &self.listeners {
                match listener.accept() {
                    Ok((stream, _)) => {
                        self.listeners.clear();
                        self.accepted.store(true, Ordering::SeqCst);
                        self.first_by = Some(Instant::now() + FIRST_FRAME_FOR);
                        self.stream = Some(connected(stream)?);
                        return Ok(true);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e),
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            std::thread::sleep(left.min(POLL));
        }
    }

    /// A whole frame from the front of `buf`.
    fn take_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let Some(head) = self.buf.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*head) as usize;
        if len > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "frame too large",
            ));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let frame = self.buf[4..4 + len].to_vec();
        self.buf.drain(..4 + len);
        Ok(Some(frame))
    }
}

impl PairingChannel for Channel {
    fn send(&mut self, frame: &[u8]) -> io::Result<()> {
        let stream = self
            .stream
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "nobody connected yet"))?;
        if frame.len() > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "frame too large",
            ));
        }
        let mut out = Vec::with_capacity(4 + frame.len());
        out.extend_from_slice(&(frame.len() as u32).to_be_bytes());
        out.extend_from_slice(frame);
        stream.write_all(&out)
    }

    fn receive(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        let end = Instant::now() + timeout;
        if self.stream.is_none() && !self.accept(end)? {
            return Ok(None);
        }
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if let Some(frame) = self.take_frame()? {
                self.first_by = None;
                return Ok(Some(frame));
            }
            if self.first_by.is_some_and(|by| Instant::now() >= by) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the peer stayed silent",
                ));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let Some(stream) = self.stream.as_mut() else {
                return Ok(None);
            };
            stream.set_read_timeout(Some(left))?;
            match stream.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

impl Rendezvous for DirectRendezvous {
    fn listen(&self, _invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
        let Mode::Listen {
            listeners, until, ..
        } = &self.mode
        else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        // Taken once: one pairing per listener.
        let listeners = listeners
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .ok_or(io::ErrorKind::AddrInUse)?;
        Ok(Box::new(Channel {
            listeners,
            until: *until,
            stream: None,
            buf: Vec::new(),
            first_by: None,
            accepted: Arc::clone(&self.accepted),
        }))
    }

    fn connect(&self, _invite: &PairingInvite) -> io::Result<Box<dyn PairingChannel>> {
        let Mode::Connect(addr) = self.mode else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let stream = connected(TcpStream::connect_timeout(&addr, CONNECT_FOR)?)?;
        Ok(Box::new(Channel {
            listeners: Vec::new(),
            until: Instant::now(),
            stream: Some(stream),
            buf: Vec::new(),
            first_by: None,
            accepted: Arc::clone(&self.accepted),
        }))
    }

    fn relay_hint(&self) -> Option<String> {
        None
    }

    fn listening(&self) -> Vec<SocketAddr> {
        match &self.mode {
            Mode::Listen { bound, .. } => bound.clone(),
            Mode::Connect(_) => Vec::new(),
        }
    }

    fn unreachable(&self) -> &'static str {
        tr("The other device could not be reached on the direct path.")
    }

    fn finished(&self, ok: bool) {
        if !ok && self.accepted.load(Ordering::SeqCst) {
            self.brake.failed(Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::devices::pairing::{Job, Phase};
    use patina_link::DeviceIdentity;

    const LOOPBACK: &str = "127.0.0.1:0";

    fn me(index: usize) -> Arc<DeviceIdentity> {
        let id = &identities()[index];
        Arc::new(DeviceIdentity::from_parts(&id.secret_bytes(), id.public().clone()).unwrap())
    }

    fn settled(job: &Job) -> Phase {
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let phase = job.phase();
            if phase != Phase::Waiting || Instant::now() > until {
                return phase;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A device that shows a code and listens on loopback: the job and its address.
    fn shower(brake: &DirectBrake, window: Duration) -> (Job, SocketAddr) {
        let rendezvous =
            DirectRendezvous::listen_on(&[LOOPBACK.parse().unwrap()], window, brake).unwrap();
        let job = Job::show(me(0), Arc::new(rendezvous), true).unwrap();
        let addr = job.shown.as_ref().unwrap().addresses[0];
        (job, addr)
    }

    fn code(job: &Job) -> String {
        job.shown
            .as_ref()
            .unwrap()
            .typed
            .as_ref()
            .unwrap()
            .to_string()
    }

    /// The listener is gone: a connection is refused (or, while the job thread closes it,
    /// refused soon).
    fn closed(addr: SocketAddr) -> bool {
        let until = Instant::now() + Duration::from_secs(10);
        while Instant::now() < until {
            if TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_err() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn two_devices_pair_on_the_direct_path_and_the_listener_closes() {
        let brake = DirectBrake::default();
        let (shows, addr) = shower(&brake, Duration::from_secs(60));
        assert!(addr.ip().is_loopback() && addr.port() != 0);
        let enters = Job::enter(
            me(1),
            Arc::new(DirectRendezvous::to(addr).unwrap()),
            &code(&shows),
        )
        .unwrap();
        let (a, b) = (settled(&shows), settled(&enters));
        assert!(matches!(a, Phase::Compare(_)), "{a:?}");
        assert_eq!(a, b, "the same digits on both screens");
        let (at_shower, at_enterer) = (shows.confirm().unwrap(), enters.confirm().unwrap());
        assert!(at_shower
            .peer
            .fingerprint()
            .ct_eq(&identities()[1].fingerprint()));
        assert_eq!(at_shower.secret.as_bytes(), at_enterer.secret.as_bytes());
        assert!(closed(addr), "one pairing per listener");
        assert!(!brake.engaged(Instant::now()));
    }

    #[test]
    fn a_wrong_code_is_used_up_and_feeds_the_brake() {
        let brake = DirectBrake::default();
        for _ in 0..BRAKE_AFTER {
            let (shows, addr) = shower(&brake, Duration::from_secs(60));
            let mut wrong: Vec<char> = code(&shows).chars().collect();
            let last = wrong.len() - 1;
            wrong[last] = if wrong[last] == 'A' { 'B' } else { 'A' };
            let wrong: String = wrong.into_iter().collect();
            let enters =
                Job::enter(me(1), Arc::new(DirectRendezvous::to(addr).unwrap()), &wrong).unwrap();
            assert!(matches!(settled(&shows), Phase::Failed(_)));
            assert!(matches!(settled(&enters), Phase::Failed(_)));
            assert!(shows.confirm().is_none() && enters.confirm().is_none());
            // The code is used up: the listener is gone, the right code finds nobody.
            assert!(closed(addr));
            let again = Job::enter(
                me(1),
                Arc::new(DirectRendezvous::to(addr).unwrap()),
                &code(&shows),
            )
            .unwrap();
            assert!(matches!(settled(&again), Phase::Failed(_)));
        }
        let refused = DirectRendezvous::listen_on(
            &[LOOPBACK.parse().unwrap()],
            Duration::from_secs(60),
            &brake,
        );
        assert!(refused.is_err(), "braked after {BRAKE_AFTER} failures");
        // Another device's brake (a fresh one) is not affected; cancelling without a peer
        // never counts.
        let fresh = DirectBrake::default();
        for _ in 0..BRAKE_AFTER + 1 {
            let (shows, addr) = shower(&fresh, Duration::from_secs(60));
            shows.abort();
            assert!(closed(addr));
        }
        assert!(!fresh.engaged(Instant::now()));
    }

    #[test]
    fn a_second_device_is_refused_while_one_pairs() {
        let (shows, addr) = shower(&DirectBrake::default(), Duration::from_secs(60));
        // The first connection takes the listener (it sends nothing yet).
        let first = TcpStream::connect(addr).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        let refused = loop {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
                Err(_) => break true,
                Ok(_) if Instant::now() > until => break false,
                Ok(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        assert!(refused, "a second device is refused");
        // The first connection stays silent: the attempt ends soon, and the code with it.
        assert!(matches!(settled(&shows), Phase::Failed(_)));
        drop(first);
    }

    #[test]
    fn the_listener_closes_when_the_window_is_over() {
        let (shows, addr) = shower(&DirectBrake::default(), Duration::from_millis(300));
        assert!(matches!(settled(&shows), Phase::Failed(_)));
        assert!(closed(addr));
    }

    #[test]
    fn only_concrete_addresses_are_used() {
        let brake = DirectBrake::default();
        for bad in [
            "0.0.0.0:7450",
            "[::]:7450",
            "[::ffff:0.0.0.0]:7450",
            "224.0.0.1:7450",
        ] {
            let addr: SocketAddr = bad.parse().unwrap();
            assert!(
                DirectRendezvous::listen_on(&[addr], Duration::from_secs(1), &brake).is_err(),
                "{bad}"
            );
            assert!(DirectRendezvous::to(addr).is_err(), "{bad}");
        }
        assert!(DirectRendezvous::to("255.255.255.255:7450".parse().unwrap()).is_err());
        assert!(DirectRendezvous::to("192.168.1.20:0".parse().unwrap()).is_err());
        // An address the direct path holds: a free port on the same address.
        let held = TcpListener::bind(LOOPBACK).unwrap();
        let taken = held.local_addr().unwrap();
        let rendezvous =
            DirectRendezvous::listen_on(&[taken], Duration::from_secs(1), &brake).unwrap();
        let bound = rendezvous.listening();
        assert_eq!(bound.len(), 1);
        assert_eq!(bound[0].ip(), taken.ip());
        assert_ne!(bound[0].port(), taken.port());
        // A connecting rendezvous cannot listen, a listening one cannot connect.
        let invite = PairingInvite::new_short().unwrap();
        assert!(rendezvous.connect(&invite).is_err());
        assert!(rendezvous.listen(&invite).is_ok());
        assert!(rendezvous.listen(&invite).is_err(), "taken once");
        assert!(DirectRendezvous::to(taken)
            .unwrap()
            .listen(&invite)
            .is_err());
    }
}
