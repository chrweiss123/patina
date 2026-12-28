// SPDX-License-Identifier: GPL-3.0-or-later
//! WireGuard in user space between a pane's tunnel device and the normal network.
//!
//! One thread per VPN pane, in Patina, outside the pane's namespace: it reads IP packets from
//! the device (the helper created it inside the namespace, see `ns.rs`, and handed it over),
//! encrypts them with boringtun's protocol code (`Tunn`: Noise IK handshake, sessions, timers,
//! cookies) and sends them over a UDP socket of the normal network to the peer, and the other
//! way round. Packets from a peer are only written to the device when their source lies in that
//! peer's allowed networks (WireGuard's cryptokey routing).
//!
//! The namespace needs no network of its own for this (no pasta or slirp): the UDP sockets live
//! here. When the thread ends (pane closed, Patina gone), the device closes and disappears with
//! its routes.

use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use boringtun::noise::{errors::WireGuardError, Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use zeroize::Zeroize;

use super::{Cidr, Profile, Secrets};

/// How often the protocol timers run (handshake retries, keepalives, rekeying).
const TICK: Duration = Duration::from_millis(100);
/// Without a handshake for this long after the start, the status says the peer does not answer.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// A session older than this is over (WireGuard's REJECT_AFTER_TIME).
const SESSION_LIFE: Duration = Duration::from_secs(180);
/// The largest packet read or written.
const BUFFER: usize = 65_536;

/// One peer as the engine needs it.
#[derive(Clone)]
pub struct PeerConfig {
    pub public_key: [u8; 32],
    pub preshared: Option<[u8; 32]>,
    /// `None`: learned from the first valid packet (only the fake peer of the tests).
    pub endpoint: Option<SocketAddr>,
    pub allowed: Vec<Cidr>,
    pub keepalive: Option<u16>,
}

/// What a tunnel needs. The private key is overwritten when the engine ends.
pub struct Config {
    pub private_key: [u8; 32],
    pub peers: Vec<PeerConfig>,
    /// An already bound UDP socket for the first peer (`None`: any port). A socket, not an
    /// address: an address freed and bound again can be taken by another program meanwhile.
    pub bind: Option<UdpSocket>,
}

impl Drop for Config {
    fn drop(&mut self) {
        self.private_key.zeroize();
        for peer in &mut self.peers {
            if let Some(key) = peer.preshared.as_mut() {
                key.zeroize();
            }
        }
    }
}

/// Why a profile could not become a [`Config`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// A peer's public key is not valid (a damaged profile file).
    BadKey,
    /// An endpoint's name could not be resolved (the normal network's DNS).
    Resolve(String),
}

impl Config {
    /// The engine's view of `profile` with its `secrets`; resolves the endpoints (outside the
    /// namespace, with the system's resolver).
    pub fn of(profile: &Profile, secrets: &Secrets) -> Result<Config, ConfigError> {
        let mut peers = Vec::with_capacity(profile.peers.len());
        for (index, peer) in profile.peers.iter().enumerate() {
            let public_key = super::key_from_base64(&peer.public_key).ok_or(ConfigError::BadKey)?;
            let endpoint = peer
                .endpoint
                .to_socket_addrs()
                .ok()
                .and_then(|mut addrs| addrs.next())
                .ok_or_else(|| ConfigError::Resolve(peer.endpoint.clone()))?;
            peers.push(PeerConfig {
                public_key,
                preshared: secrets.preshared.get(index).copied().flatten(),
                endpoint: Some(endpoint),
                allowed: peer.allowed_ips.clone(),
                keepalive: peer.keepalive,
            });
        }
        Ok(Config {
            private_key: secrets.private_key,
            peers,
            bind: None,
        })
    }
}

/// How the tunnel is doing, for the pane header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// The first handshake is under way.
    Connecting,
    /// A handshake succeeded within the last three minutes.
    Connected,
    /// No handshake for [`ANSWER_TIMEOUT`]: the peer does not answer (or refuses the keys).
    NoAnswer,
    /// The engine stopped with this error (the device is gone).
    Failed(String),
}

/// The engine's state, shared with the GUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub sent: u64,
    pub received: u64,
}

/// The running engine; dropping it stops the thread (within one tick), which closes the device.
pub struct Handle {
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<Status>>,
}

impl Handle {
    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or(Status {
            state: State::Failed(String::new()),
            sent: 0,
            received: 0,
        })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A peer while the engine runs.
struct Live {
    tunn: Tunn,
    socket: UdpSocket,
    endpoint: Option<SocketAddr>,
    allowed: Vec<Cidr>,
}

/// Starts the engine for `device` (the tunnel device) on a thread of its own.
pub fn start(device: OwnedFd, mut config: Config) -> io::Result<Handle> {
    set_nonblocking(device.as_raw_fd())?;
    let secret = StaticSecret::from(config.private_key);
    let mut peers = Vec::with_capacity(config.peers.len());
    for (index, peer) in config.peers.iter().enumerate() {
        let socket = match config.bind.take() {
            Some(socket) => socket,
            None => UdpSocket::bind(match peer.endpoint {
                Some(SocketAddr::V6(_)) => SocketAddr::from(([0u16; 8], 0)),
                _ => SocketAddr::from(([0u8; 4], 0)),
            })?,
        };
        if let Some(endpoint) = peer.endpoint {
            socket.connect(endpoint)?;
        }
        socket.set_nonblocking(true)?;
        let tunn = Tunn::new(
            secret.clone(),
            PublicKey::from(peer.public_key),
            peer.preshared,
            peer.keepalive,
            // The index of the peer, with random bits so a new tunnel does not reuse old ones.
            (index as u32) | (random_u32() & !0xff),
            None,
        );
        peers.push(Live {
            tunn,
            socket,
            endpoint: peer.endpoint,
            allowed: peer.allowed.clone(),
        });
    }
    drop(config);
    let stop = Arc::new(AtomicBool::new(false));
    let status = Arc::new(Mutex::new(Status {
        state: State::Connecting,
        sent: 0,
        received: 0,
    }));
    let (thread_stop, thread_status) = (stop.clone(), status.clone());
    std::thread::Builder::new()
        .name("vpn-engine".to_owned())
        .spawn(move || {
            let result = run(&device, &mut peers, &thread_stop, &thread_status);
            if let Err(error) = result {
                log::warn!("a pane VPN stopped: {:?}", error.kind());
                if let Ok(mut status) = thread_status.lock() {
                    status.state = State::Failed(error.to_string());
                }
            }
        })?;
    // The first handshake right away, not only with the first packet.
    Ok(Handle { stop, status })
}

fn random_u32() -> u32 {
    let mut bytes = [0u8; 4];
    // SAFETY: getrandom writes at most `bytes.len()` bytes into the buffer.
    unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
    u32::from_ne_bytes(bytes)
}

fn set_nonblocking(fd: i32) -> io::Result<()> {
    // SAFETY: plain fcntl calls on a descriptor this process owns.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// The peer for a packet to `dst`: the one with the longest matching allowed network.
fn route(peers: &[Live], dst: IpAddr) -> Option<usize> {
    peers
        .iter()
        .enumerate()
        .flat_map(|(index, peer)| {
            peer.allowed
                .iter()
                .filter(move |net| net.contains(dst))
                .map(move |net| (net.prefix, index))
        })
        .max_by_key(|(prefix, _)| *prefix)
        .map(|(_, index)| index)
}

fn send(peer: &mut Live, bytes: &[u8]) {
    let _ = match peer.endpoint {
        Some(endpoint) if peer.socket.peer_addr().is_err() => peer.socket.send_to(bytes, endpoint),
        Some(_) => peer.socket.send(bytes),
        None => return,
    };
}

fn write_device(device: &OwnedFd, packet: &[u8]) {
    // SAFETY: writes `packet.len()` bytes from a valid buffer to our descriptor.
    unsafe { libc::write(device.as_raw_fd(), packet.as_ptr().cast(), packet.len()) };
}

fn run(
    device: &OwnedFd,
    peers: &mut [Live],
    stop: &AtomicBool,
    status: &Mutex<Status>,
) -> io::Result<()> {
    let started = Instant::now();
    let mut buffer = vec![0u8; BUFFER];
    let mut out = vec![0u8; BUFFER + 256];
    let (mut sent, mut received) = (0u64, 0u64);
    for peer in peers.iter_mut() {
        if let TunnResult::WriteToNetwork(packet) =
            peer.tunn.format_handshake_initiation(&mut out, false)
        {
            let packet = packet.to_vec();
            send(peer, &packet);
        }
    }
    let mut last_tick = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let mut fds: Vec<libc::pollfd> = std::iter::once(device.as_raw_fd())
            .chain(peers.iter().map(|peer| peer.socket.as_raw_fd()))
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: `fds` is a valid array of `fds.len()` pollfd entries.
        let ready = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                TICK.as_millis() as i32,
            )
        };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        if fds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return Err(io::Error::other("the tunnel device was closed"));
        }
        if fds[0].revents & libc::POLLIN != 0 {
            // Packets from the shell's side: into the tunnel.
            loop {
                // SAFETY: reads at most `buffer.len()` bytes into the buffer.
                let n = unsafe {
                    libc::read(device.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len())
                };
                if n <= 0 {
                    break;
                }
                let packet = &buffer[..n as usize];
                let Some(index) = Tunn::dst_address(packet).and_then(|dst| route(peers, dst))
                else {
                    continue;
                };
                let peer = &mut peers[index];
                if let TunnResult::WriteToNetwork(bytes) = peer.tunn.encapsulate(packet, &mut out) {
                    let bytes = bytes.to_vec();
                    send(peer, &bytes);
                    sent += packet.len() as u64;
                }
            }
        }
        for (slot, index) in (1..fds.len()).zip(0..) {
            // POLLERR alone is a pending ICMP error: only a read clears it, else poll spins.
            if fds[slot].revents & (libc::POLLIN | libc::POLLERR) == 0 {
                continue;
            }
            let peer = &mut peers[index];
            // Until nothing more comes, or an ICMP error of an earlier send (port unreachable …).
            while let Ok((n, from)) = peer.socket.recv_from(&mut buffer) {
                let mut result = peer
                    .tunn
                    .decapsulate(Some(from.ip()), &buffer[..n], &mut out);
                let mut valid = false;
                loop {
                    match result {
                        TunnResult::WriteToNetwork(bytes) => {
                            valid = true;
                            let bytes = bytes.to_vec();
                            if peer.endpoint.is_none() {
                                peer.endpoint = Some(from);
                            }
                            send(peer, &bytes);
                            result = peer.tunn.decapsulate(None, &[], &mut out);
                        }
                        TunnResult::WriteToTunnelV4(packet, src) => {
                            valid = true;
                            if peer.allowed.iter().any(|net| net.contains(IpAddr::V4(src))) {
                                received += packet.len() as u64;
                                write_device(device, packet);
                            }
                            break;
                        }
                        TunnResult::WriteToTunnelV6(packet, src) => {
                            valid = true;
                            if peer.allowed.iter().any(|net| net.contains(IpAddr::V6(src))) {
                                received += packet.len() as u64;
                                write_device(device, packet);
                            }
                            break;
                        }
                        TunnResult::Done => {
                            valid = true;
                            break;
                        }
                        TunnResult::Err(_) => break,
                    }
                }
                // A peer without a known endpoint (the tests' fake peer) answers where the
                // first authentic packet came from.
                if valid && peer.endpoint.is_none() {
                    peer.endpoint = Some(from);
                }
            }
        }
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            for peer in peers.iter_mut() {
                match peer.tunn.update_timers(&mut out) {
                    TunnResult::WriteToNetwork(bytes) => {
                        let bytes = bytes.to_vec();
                        send(peer, &bytes);
                    }
                    TunnResult::Err(WireGuardError::ConnectionExpired) => {
                        // boringtun gave up its retries: start again, the user is waiting.
                        if let TunnResult::WriteToNetwork(bytes) =
                            peer.tunn.format_handshake_initiation(&mut out, false)
                        {
                            let bytes = bytes.to_vec();
                            send(peer, &bytes);
                        }
                    }
                    _ => {}
                }
            }
            let connected = peers.iter().any(|peer| {
                peer.tunn
                    .time_since_last_handshake()
                    .is_some_and(|age| age < SESSION_LIFE)
            });
            let state = if connected {
                State::Connected
            } else if started.elapsed() >= ANSWER_TIMEOUT {
                State::NoAnswer
            } else {
                State::Connecting
            };
            if let Ok(mut shared) = status.lock() {
                *shared = Status {
                    state,
                    sent,
                    received,
                };
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Read, Write};
    use std::os::fd::AsFd;

    use super::*;
    use crate::persist_sock::SeqSocket;
    use crate::vpn::ns::{self, Setup};

    fn keypair(seed: u8) -> ([u8; 32], [u8; 32]) {
        let secret = StaticSecret::from([seed; 32]);
        let public = PublicKey::from(&secret);
        ([seed; 32], *public.as_bytes())
    }

    #[test]
    fn packets_go_to_the_peer_of_the_longest_network() {
        let socket = || UdpSocket::bind("127.0.0.1:0").unwrap();
        let peer = |nets: &[&str]| Live {
            tunn: Tunn::new(
                StaticSecret::from([1; 32]),
                PublicKey::from([2; 32]),
                None,
                None,
                0,
                None,
            ),
            socket: socket(),
            endpoint: None,
            allowed: nets.iter().map(|n| Cidr::parse(n).unwrap()).collect(),
        };
        let peers = [peer(&["0.0.0.0/0"]), peer(&["10.1.0.0/16", "fd00::/8"])];
        assert_eq!(route(&peers, "10.1.2.3".parse().unwrap()), Some(1));
        assert_eq!(route(&peers, "8.8.8.8".parse().unwrap()), Some(0));
        assert_eq!(route(&peers, "fd00::1".parse().unwrap()), Some(1));
        assert_eq!(route(&peers, "2001:db8::1".parse().unwrap()), None);
    }

    /// The whole way: a shell side in a namespace of its own (the helper's `enter`), the
    /// engine for it in this process, and a fake peer, the same engine with a device in a second
    /// namespace that runs a TCP listener. The listener is only reachable through the tunnel.
    #[test]
    fn a_handshake_with_a_fake_peer_carries_traffic_through_the_tunnel() {
        if !ns::namespaces_work() {
            eprintln!(
                "skipped: unprivileged user namespaces or /dev/net/tun are not available here"
            );
            return;
        }
        let (client_private, client_public) = keypair(7);
        let (server_private, server_public) = keypair(9);
        let psk = [5u8; 32];
        let server_setup = Setup {
            addresses: vec![Cidr::parse("10.99.0.1/24").unwrap()],
            routes: vec![Cidr::parse("10.99.0.0/24").unwrap()],
            mtu: 1420,
            dns: Vec::new(),
            search: Vec::new(),
        };
        let client_setup = Setup {
            addresses: vec![Cidr::parse("10.99.0.2/24").unwrap()],
            routes: vec![Cidr::parse("0.0.0.0/0").unwrap()],
            mtu: 1420,
            dns: vec!["10.99.0.1".parse().unwrap()],
            search: Vec::new(),
        };
        // The fake peer's side: a child that sets up its namespace, hands over its device,
        // then serves one TCP connection on 10.99.0.1:7000 inside it.
        let (patina_s, helper_s) = SeqSocket::pair().unwrap();
        patina_s.pass_credentials().unwrap();
        let (told, pid_s) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            ns::in_child_told(
                move || {
                    let Ok((device, _)) = ns::enter(&server_setup) else {
                        return 20;
                    };
                    let Ok(listener) = std::net::TcpListener::bind("10.99.0.1:7000") else {
                        return 21;
                    };
                    if helper_s.send_with_fd(b"ok", device.as_fd()).is_err() {
                        return 22;
                    }
                    drop(device);
                    // Bounded: when the other side never comes, the child must still end.
                    if listener.set_nonblocking(true).is_err() {
                        return 23;
                    }
                    let until = Instant::now() + Duration::from_secs(30);
                    let mut stream = loop {
                        match listener.accept() {
                            Ok((stream, _)) => break stream,
                            Err(e)
                                if e.kind() == io::ErrorKind::WouldBlock
                                    && Instant::now() < until =>
                            {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            Err(_) => return 23,
                        }
                    };
                    if stream.set_nonblocking(false).is_err()
                        || stream
                            .set_read_timeout(Some(Duration::from_secs(10)))
                            .is_err()
                    {
                        return 23;
                    }
                    let mut asked = [0u8; 4];
                    if stream.read_exact(&mut asked).is_err() || &asked != b"ping" {
                        return 24;
                    }
                    if stream.write_all(b"pong").is_err() {
                        return 25;
                    }
                    0
                },
                move |pid| {
                    let _ = told.send(pid);
                },
            )
        });
        let (server_device, _) =
            ns::receive_report(&patina_s, pid_s.recv().unwrap()).expect("the fake peer's device");
        // The engine gets the bound socket itself: a port freed and bound again could be taken
        // by another test in between.
        let server_udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server_addr = server_udp.local_addr().unwrap();
        let server_engine = start(
            server_device,
            Config {
                private_key: server_private,
                peers: vec![PeerConfig {
                    public_key: client_public,
                    preshared: Some(psk),
                    endpoint: None,
                    allowed: vec![Cidr::parse("10.99.0.2/32").unwrap()],
                    keepalive: None,
                }],
                bind: Some(server_udp),
            },
        )
        .unwrap();
        // The shell's side.
        let (patina_c, helper_c) = SeqSocket::pair().unwrap();
        patina_c.pass_credentials().unwrap();
        let (told, pid_c) = std::sync::mpsc::channel();
        let client = std::thread::spawn(move || {
            ns::in_child_told(
                move || {
                    let Ok((device, _)) = ns::enter(&client_setup) else {
                        return 30;
                    };
                    if helper_c.send_with_fd(b"ok", device.as_fd()).is_err() {
                        return 31;
                    }
                    drop(device);
                    // The connection waits for the handshake (TCP retries cover it).
                    let target = SocketAddr::from(([10, 99, 0, 1], 7000));
                    let Ok(mut stream) =
                        std::net::TcpStream::connect_timeout(&target, Duration::from_secs(10))
                    else {
                        return 32;
                    };
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                    if stream.write_all(b"ping").is_err() {
                        return 33;
                    }
                    let mut answer = [0u8; 4];
                    if stream.read_exact(&mut answer).is_err() || &answer != b"pong" {
                        return 34;
                    }
                    0
                },
                move |pid| {
                    let _ = told.send(pid);
                },
            )
        });
        let (client_device, _) =
            ns::receive_report(&patina_c, pid_c.recv().unwrap()).expect("the shell side's device");
        let client_engine = start(
            client_device,
            Config {
                private_key: client_private,
                peers: vec![PeerConfig {
                    public_key: server_public,
                    preshared: Some(psk),
                    endpoint: Some(server_addr),
                    allowed: vec![Cidr::parse("0.0.0.0/0").unwrap()],
                    keepalive: Some(25),
                }],
                bind: None,
            },
        )
        .unwrap();
        assert_eq!(client.join().unwrap(), 0, "shell side");
        assert_eq!(server.join().unwrap(), 0, "fake peer");
        let until = Instant::now() + Duration::from_secs(5);
        while client_engine.status().state != State::Connected && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let status = client_engine.status();
        assert_eq!(status.state, State::Connected);
        assert!(status.sent > 0 && status.received > 0, "{status:?}");
        drop(server_engine);
    }

    /// CPU time (clock ticks) of this process's threads named `vpn-engine`.
    fn engine_ticks() -> u64 {
        std::fs::read_dir("/proc/self/task")
            .unwrap()
            .flatten()
            .filter_map(|task| std::fs::read_to_string(task.path().join("stat")).ok())
            .filter(|stat| stat.contains("(vpn-engine)"))
            .map(|stat| {
                let fields: Vec<&str> = stat.rsplit_once(')').unwrap().1.split(' ').collect();
                // utime and stime: fields 14 and 15 of the whole line.
                fields[12].parse::<u64>().unwrap() + fields[13].parse::<u64>().unwrap()
            })
            .sum()
    }

    /// A peer whose port is closed answers with ICMP "port unreachable": the engine reads the
    /// error off the socket instead of spinning on it until the next send.
    #[test]
    fn an_unreachable_peer_does_not_make_the_engine_spin() {
        let closed = UdpSocket::bind("127.0.0.1:0").unwrap();
        let endpoint = closed.local_addr().unwrap();
        drop(closed);
        let (ours, _theirs) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let before = engine_ticks();
        let engine = start(
            ours.into(),
            Config {
                private_key: keypair(7).0,
                peers: vec![PeerConfig {
                    public_key: keypair(9).1,
                    preshared: None,
                    endpoint: Some(endpoint),
                    allowed: vec![Cidr::parse("0.0.0.0/0").unwrap()],
                    keepalive: None,
                }],
                bind: None,
            },
        )
        .unwrap();
        std::thread::sleep(Duration::from_secs(2));
        let used = engine_ticks().saturating_sub(before);
        drop(engine);
        // An idle engine wakes ten times a second; a spinning one uses the whole 2 s (200).
        assert!(used < 50, "the engine used {used} ticks of CPU in 2 s");
    }

    /// With a wrong key the peer never answers: the status says so, and nothing reaches the
    /// listener.
    #[test]
    fn a_peer_with_other_keys_gives_no_handshake() {
        let (_, wrong_public) = keypair(3);
        let (client_private, _) = keypair(7);
        let (server_private, server_public) = keypair(9);
        // A fake peer that expects another client key: it drops our handshakes.
        let server_udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server_addr = server_udp.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut tunn = Tunn::new(
                StaticSecret::from(server_private),
                PublicKey::from(wrong_public),
                None,
                None,
                1,
                None,
            );
            let _ = server_udp.set_read_timeout(Some(Duration::from_millis(200)));
            let mut buffer = [0u8; 2048];
            let mut out = [0u8; 2048];
            let mut answered = false;
            let until = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                if let Ok((n, from)) = server_udp.recv_from(&mut buffer) {
                    if let TunnResult::WriteToNetwork(bytes) =
                        tunn.decapsulate(Some(from.ip()), &buffer[..n], &mut out)
                    {
                        answered = true;
                        let _ = server_udp.send_to(bytes, from);
                    }
                }
            }
            answered
        });
        // A stand-in device (a socket) that never delivers packets; `_theirs` keeps it open.
        let (ours, _theirs) = std::os::unix::net::UnixDatagram::pair().unwrap();
        let engine = start(
            ours.into(),
            Config {
                private_key: client_private,
                peers: vec![PeerConfig {
                    public_key: server_public,
                    preshared: None,
                    endpoint: Some(server_addr),
                    allowed: vec![Cidr::parse("0.0.0.0/0").unwrap()],
                    keepalive: None,
                }],
                bind: None,
            },
        )
        .unwrap();
        assert!(!server.join().unwrap(), "the wrong peer must not answer");
        assert_ne!(engine.status().state, State::Connected);
    }
}
