// SPDX-License-Identifier: GPL-3.0-or-later
//! The remote end: the paths (relays, direct path), the responder endpoint and a service,
//! running on one thread. It runs in exactly one process at a time, so only that process
//! holds the device key and the relay addresses:
//!
//! - while a window is open, in the window (it can ask its user to confirm a trusted device);
//! - while no window is open and the user switched on "also while Patina is closed", in the
//!   session service (`persist_daemon.rs`), with the kept shells as its service; then nobody
//!   is there to confirm, so only own devices get in.
//!
//! What decides is a lock file in the socket folder that the window holds while it runs
//! ([`WindowLock`]): the session service looks every second whether it can take it ([`window_open`])
//! and starts or stops its remote end accordingly. When it stops, the device identity is
//! dropped (wiped) with the endpoint. A relay address that the other process still held for a
//! moment is taken over by the pool's retry.
//!
//! The device identity and who may connect come from the devices part's [`Registry`]: the
//! window passes its own; the session service opens `devices.toml` and reads the keys from
//! the keyring without asking it to unlock (a locked keyring: no remote end).

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;

use super::access::AccessStore;
use super::client::Connector;
use super::direct::Direct;
use super::endpoint::{self, Endpoint, Service};
use super::outgoing::Dialer;
use super::policy::RemoteRules;
use super::pool::{Backoff, Pool, Setup};
use super::relays::Paths;
use crate::remote::devices::access::Registry;

/// How long the session service waits before it tries again to start a remote end that
/// could not start.
const RETRY_START: Duration = Duration::from_secs(30);

/// The lock file the window holds while it is open.
pub const WINDOW_LOCK: &str = "remote-window.lock";

/// Why the remote end did not start.
#[derive(Debug, PartialEq, Eq)]
pub enum NotStarted {
    /// The system policy does not allow remote access.
    Policy,
    /// No device identity yet (not paired, or the keyring is locked).
    NoIdentity,
    /// Neither a relay nor the direct path to listen on.
    NoPath,
    /// Another Patina process holds the window lock.
    OtherWindow,
}

/// The running remote end.
pub struct RemoteEnd {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Addresses the direct path could not listen on, with why.
    pub direct_failed: Vec<(std::net::SocketAddr, String)>,
    dialer: Dialer,
}

impl RemoteEnd {
    /// Starts the remote end with the user's `paths` under `rules`, letting in whom `registry`
    /// lets in. `attended`: someone can confirm devices (the window). Relays whose TLS has no
    /// post-quantum group are always refused.
    #[allow(
        clippy::too_many_arguments,
        reason = "every part is passed in, so tests can replace each"
    )]
    pub fn start(
        paths: &Paths,
        rules: &RemoteRules,
        registry: Registry,
        service: Box<dyn Service>,
        attended: bool,
        connector: Arc<dyn Connector>,
        store: Arc<dyn AccessStore>,
    ) -> Result<RemoteEnd, NotStarted> {
        if !rules.enabled() {
            return Err(NotStarted::Policy);
        }
        let mut endpoint =
            Endpoint::new(registry.clone(), attended).ok_or(NotStarted::NoIdentity)?;
        // Not reachable: no contact addresses, no listening, no answers; outgoing only.
        endpoint.set_answering(paths.reachable);
        let contacts = if paths.reachable {
            super::contact::of_registry(registry.clone(), paths.clone())
        } else {
            super::contact::none()
        };
        let relays: Vec<_> = rules
            .effective(&paths.relays)
            .into_iter()
            .filter(|r| rules.check_relay(r).is_ok())
            .collect();
        let direct_allowed = rules.check_direct().is_ok();
        let direct_on = paths.direct.enabled && direct_allowed;
        let dials_direct = direct_allowed && paths.devices.iter().any(|d| d.direct.is_some());
        if relays.is_empty() && !direct_on && !dials_direct {
            return Err(NotStarted::NoPath);
        }
        let (sink, inbound) = mpsc::channel();
        let pool = (!relays.is_empty()).then(|| {
            Pool::start(Setup {
                relays,
                connector,
                store,
                sink: sink.clone(),
                backoff: Backoff::default(),
                contacts,
            })
        });
        let mut direct_failed = Vec::new();
        let direct = (direct_on || dials_direct).then(|| {
            // Listening only when reachable and switched on; dialing out needs no listener.
            let listen: &[std::net::SocketAddr] = if direct_on && paths.reachable {
                &paths.direct.listen
            } else {
                &[]
            };
            let (d, failed) = Direct::start(listen, sink.clone());
            direct_failed = failed
                .into_iter()
                .map(|(a, e)| (a, e.kind().to_string()))
                .collect();
            d
        });
        drop(sink);
        let running = Arc::new(endpoint::Paths { pool, direct });
        let dialer = Dialer {
            registry,
            running: Arc::clone(&running),
            waiting: endpoint.outgoing(),
            config: paths.clone(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("remote end".into())
            .spawn(move || {
                let mut service = service;
                endpoint::run(endpoint, running, inbound, service.as_mut(), &flag);
            })
            .ok();
        Ok(RemoteEnd {
            stop,
            thread,
            direct_failed,
            dialer,
        })
    }

    /// Makes connections to paired devices over this remote end's paths.
    pub fn dialer(&self) -> Dialer {
        self.dialer.clone()
    }

    /// Ends every session and every path; the device identity is dropped with the endpoint.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Tells the remote end to stop without waiting for it (the window: a relay that is still
    /// connecting can take its timeout); the thread to look at before the next start, whose
    /// direct path listens on the same addresses.
    pub fn halt(mut self) -> Option<JoinHandle<()>> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take()
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for RemoteEnd {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn open_lock(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

fn try_lock(file: &fs::File) -> bool {
    // SAFETY: `flock` on a file descriptor that `file` owns and keeps open for the call.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// Held by the window while it is open (released when it ends or crashes).
pub struct WindowLock {
    _file: fs::File,
}

impl WindowLock {
    /// Takes the lock in `dir`, waiting up to `wait` for a session service that is looking at
    /// it in that moment.
    pub fn take(dir: &Path, wait: Duration) -> Option<WindowLock> {
        let file = open_lock(&dir.join(WINDOW_LOCK)).ok()?;
        let end = std::time::Instant::now() + wait;
        loop {
            if try_lock(&file) {
                return Some(WindowLock { _file: file });
            }
            if std::time::Instant::now() >= end {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Whether a window holds the lock in `dir` (looked at without keeping it).
pub fn window_open(dir: &Path) -> bool {
    let Ok(file) = open_lock(&dir.join(WINDOW_LOCK)) else {
        // A lock that cannot be opened: assume a window, the safe side (no second remote end).
        return true;
    };
    // Dropping `file` releases the lock again at once.
    !try_lock(&file)
}

/// The session service's part: every second, runs the remote end with the kept shells while
/// no window is open and the user wants it, and stops it when a window opens, the switch goes
/// off or the policy forbids it. Ends when `stop` is set.
pub fn supervise(dir: PathBuf, socket: PathBuf, stop: Arc<AtomicBool>) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("remote supervisor".into())
        .spawn(move || {
            let mut running: Option<(RemoteEnd, Rules)> = None;
            let mut said = None;
            // After a failed start (keyring locked, no path), the next try waits a while: each
            // try asks the keyring over D-Bus.
            let mut next_try = std::time::Instant::now();
            while !stop.load(Ordering::SeqCst) {
                let paths = super::relays::load_user();
                // The service runs for days: a stricter policy applies at once (a changed one
                // restarts the remote end with it).
                let policy = crate::policy::fresh();
                let rules = rules_of(&policy);
                // The module `relay` off in `modules.toml`: no remote end here either (a window
                // with the module off takes no window lock, so this check is what keeps it down).
                let module_off = crate::config::config_path()
                    .map(|c| c.with_file_name(crate::modules::store::FILE))
                    .is_some_and(|file| crate::modules::store::switched_off(&file, "relay"));
                let wanted =
                    paths.reachable && paths.while_closed && !module_off && !window_open(&dir);
                let changed = running.as_ref().is_some_and(|(_, old)| *old != rules);
                if !wanted || changed {
                    next_try = std::time::Instant::now();
                    if let Some((r, _)) = running.take() {
                        log::info!("remote end: stopped in the session service");
                        r.stop();
                    }
                } else if running.is_none() && std::time::Instant::now() >= next_try {
                    next_try = std::time::Instant::now() + RETRY_START;
                    match start_closed(&paths, &socket, &policy) {
                        Ok(r) => {
                            log::info!("remote end: running in the session service");
                            running = Some((r, rules));
                            said = None;
                        }
                        Err(why) if said.as_ref() != Some(&why) => {
                            log::info!("remote end: not started ({why:?})");
                            said = Some(why);
                        }
                        Err(_) => {}
                    }
                }
                for _ in 0..20 {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            if let Some((r, _)) = running {
                r.stop();
            }
        })
        .ok()
}

/// The parts of the policy a running remote end was started with.
type Rules = (RemoteRules, crate::remote::devices::policy::DeviceRules);

fn rules_of(policy: &crate::policy::Policy) -> Rules {
    (
        RemoteRules::of(policy),
        crate::remote::devices::policy::DeviceRules::of(policy),
    )
}

/// The remote end of the session service: the kept shells, nobody to confirm.
fn start_closed(
    paths: &Paths,
    socket: &Path,
    policy: &crate::policy::Policy,
) -> Result<RemoteEnd, NotStarted> {
    let settings = crate::config::config_path().map(|p| crate::config::load_from(&p).settings);
    let mut notices = Vec::new();
    let registry = Registry::open(
        crate::remote::devices::book::default_path(),
        crate::remote::devices::keys::session_vault(),
        crate::remote::devices::policy::DeviceRules::of(policy),
        closed_log_folder(settings.as_ref(), &recording_env()),
        &mut notices,
    );
    for notice in notices {
        log::warn!("remote end: {notice}");
    }
    // Never ask the keyring to unlock: nobody is there to answer.
    registry.unlock(false).map_err(|_| NotStarted::NoIdentity)?;
    RemoteEnd::start(
        paths,
        &RemoteRules::of(policy),
        registry,
        Box::new(super::shells::ShellService::new(socket.to_owned())),
        false,
        Arc::new(super::relay::RelayConnector),
        crate::remote::paths::access::session_store(),
    )
}

/// Where the session service writes the evidence of remote access: the recording folder of
/// the settings, as the window does.
fn closed_log_folder(
    settings: Option<&crate::config::Settings>,
    env: &crate::recorder::Env,
) -> Option<PathBuf> {
    let setting = settings.map_or("", |s| s.recording.folder.as_str());
    crate::recorder::resolve_folder(setting, env).0
}

#[cfg(not(test))]
fn recording_env() -> crate::recorder::Env {
    crate::recorder::Env::from_process()
}

/// Tests never write into the real documents folder.
#[cfg(test)]
fn recording_env() -> crate::recorder::Env {
    crate::recorder::Env::default()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Instant;

    use patina_link::{Control, Incoming, Initiator, PairSecret, Rights, TrustLevel};

    use super::*;
    use crate::remote::devices::book::tests::identities;
    use crate::remote::paths::client::{LinkError, OuterLayer};
    use crate::remote::paths::endpoint::tests::{laptop, target, timestamp};
    use crate::remote::paths::pool::tests::wait_for;
    use crate::remote::paths::relays::Direct as DirectSettings;
    use crate::remote::paths::shells::{ShellMsg, ShellService};
    use crate::test_dir::TempDir;

    #[test]
    fn the_session_service_writes_the_evidence_into_the_recording_folder() {
        let mut settings = crate::config::Settings::default();
        settings.recording.folder = "/srv/evidence".into();
        let env = crate::recorder::Env::default();
        assert_eq!(
            closed_log_folder(Some(&settings), &env),
            Some(PathBuf::from("/srv/evidence"))
        );
        let env = crate::recorder::Env {
            home: Some(PathBuf::from("/home/u")),
            ..crate::recorder::Env::default()
        };
        settings.recording.folder = "~/logs".into();
        assert_eq!(
            closed_log_folder(Some(&settings), &env),
            Some(PathBuf::from("/home/u/logs"))
        );
    }

    #[test]
    fn the_session_services_remote_end_restarts_when_the_policy_changes() {
        let open = crate::policy::Policy::unrestricted();
        assert_eq!(rules_of(&open), rules_of(&open.clone()));
        let mut keyed = open.clone();
        keyed.require_security_key = true;
        assert_ne!(rules_of(&open), rules_of(&keyed));
        let forbidden =
            crate::policy::Policy::rules("never = [\"remote.relay.connect=relay.example\"]");
        assert_ne!(rules_of(&open), rules_of(&forbidden));
        assert_ne!(
            rules_of(&open),
            rules_of(&crate::policy::Policy::strictest())
        );
    }

    #[test]
    fn the_window_lock_decides_who_runs_the_remote_end() {
        let dir = TempDir::new();
        assert!(!window_open(dir.path()));
        let lock = WindowLock::take(dir.path(), Duration::from_secs(1)).unwrap();
        assert!(window_open(dir.path()));
        drop(lock);
        assert!(!window_open(dir.path()));
    }

    #[test]
    fn nothing_starts_without_a_path_or_against_the_policy() {
        let paths = Paths::default();
        let start = |paths: &Paths, rules: &RemoteRules| {
            RemoteEnd::start(
                paths,
                rules,
                target(TrustLevel::Own),
                Box::new(ShellService::new(PathBuf::from("/nonexistent"))),
                false,
                Arc::new(super::super::relay::RelayConnector),
                crate::remote::paths::access::session_store(),
            )
            .err()
        };
        assert_eq!(
            start(&paths, &RemoteRules::unrestricted()),
            Some(NotStarted::NoPath)
        );
        let mut direct = paths.clone();
        direct.direct = DirectSettings {
            enabled: true,
            listen: vec!["127.0.0.1:0".parse().unwrap()],
        };
        assert_eq!(
            start(&direct, &RemoteRules::strictest()),
            Some(NotStarted::Policy)
        );
        let no_direct = RemoteRules::of(&crate::policy::Policy::denying(&["remote.direct"]));
        assert_eq!(start(&direct, &no_direct), Some(NotStarted::NoPath));
        // Without a device identity (the keyring is locked) nothing starts either.
        let none = RemoteEnd::start(
            &direct,
            &RemoteRules::unrestricted(),
            crate::remote::devices::access::tests::registry(),
            Box::new(ShellService::new(PathBuf::from("/nonexistent"))),
            false,
            Arc::new(super::super::relay::RelayConnector),
            crate::remote::paths::access::session_store(),
        );
        assert_eq!(none.err(), Some(NotStarted::NoIdentity));
    }

    /// A relay that takes its time (an unreachable host: connecting waits for its timeout).
    struct SlowRelay(Arc<AtomicBool>);

    impl Connector for SlowRelay {
        fn connect(
            &self,
            _: &crate::remote::paths::relays::Relay,
            _: &str,
        ) -> Result<Box<dyn crate::remote::paths::client::RelayLink>, LinkError> {
            self.0.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_secs(3));
            Err(LinkError::Io("timed out".into()))
        }
        fn redeem(
            &self,
            _: &crate::remote::paths::relays::Relay,
            _: &str,
        ) -> Result<(zeroize::Zeroizing<String>, OuterLayer), LinkError> {
            Err(LinkError::Protocol)
        }
        fn probe(
            &self,
            _: &crate::remote::paths::relays::Relay,
        ) -> Result<(crate::remote::paths::relays::RelayFingerprint, OuterLayer), LinkError>
        {
            Err(LinkError::Protocol)
        }
    }

    #[test]
    fn stopping_the_windows_remote_end_does_not_wait_for_a_relay_still_connecting() {
        let (relays, store) = crate::remote::paths::pool::tests::relays_with_keys(&["home"]);
        let paths = Paths {
            relays,
            ..Paths::default()
        };
        let entered = Arc::new(AtomicBool::new(false));
        let end = RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            target(TrustLevel::Own),
            Box::new(ShellService::new(PathBuf::from("/nonexistent"))),
            true,
            Arc::new(SlowRelay(Arc::clone(&entered))),
            store,
        )
        .unwrap();
        wait_for("connecting", || entered.load(Ordering::SeqCst));
        let started = Instant::now();
        let stopping = end.halt();
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "the window waited {:?}",
            started.elapsed()
        );
        wait_for("stopped", || {
            stopping.as_ref().is_none_or(|h| h.is_finished())
        });
    }

    /// One framed message on the direct path.
    fn write_frame(s: &mut TcpStream, f: &[u8]) {
        s.write_all(&(f.len() as u32).to_be_bytes()).unwrap();
        s.write_all(f).unwrap();
    }

    fn read_frame(s: &mut TcpStream) -> Vec<u8> {
        let mut len = [0u8; 4];
        s.read_exact(&mut len).unwrap();
        let mut f = vec![0u8; u32::from_be_bytes(len) as usize];
        s.read_exact(&mut f).unwrap();
        f
    }

    #[test]
    fn a_kept_shell_is_reached_over_the_direct_path_while_the_window_is_closed() {
        let (_tmp, handle, socket) = crate::persist_daemon::serve_for_test();
        let target_public = identities()[0].public().clone();
        // Find a free port for the approved address.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let paths = Paths {
            reachable: true,
            while_closed: true,
            direct: DirectSettings {
                enabled: true,
                listen: vec![format!("127.0.0.1:{port}").parse().unwrap()],
            },
            ..Paths::default()
        };
        let end = RemoteEnd::start(
            &paths,
            &RemoteRules::unrestricted(),
            target(TrustLevel::Own),
            Box::new(ShellService::new(socket)),
            false,
            Arc::new(super::super::relay::RelayConnector),
            crate::remote::paths::access::session_store(),
        )
        .unwrap();
        assert!(end.direct_failed.is_empty());
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let now = Instant::now();
        let secret = PairSecret::from_bytes(&[1; 32]);
        let (init, m1) = Initiator::start(laptop(), &target_public, &secret, timestamp()).unwrap();
        write_frame(&mut tcp, &m1);
        let done = init.read_response(&read_frame(&mut tcp), now).unwrap();
        write_frame(&mut tcp, &done.finish);
        let mut session = done.session;
        let request = Control::AccessRequest {
            rights: Rights::ALL,
        }
        .encode();
        write_frame(&mut tcp, &session.encrypt(&request, now).unwrap());
        let decision = session.decrypt(&read_frame(&mut tcp), now).unwrap();
        assert!(
            matches!(&decision, Incoming::Data(d) if matches!(Control::decode(d), Ok(Some(Control::AccessDecision { rights: Rights::ALL, .. })))),
            "{decision:?}"
        );
        let mut ask = |session: &mut patina_link::Session, msg: ShellMsg| {
            write_frame(
                &mut tcp,
                &session.encrypt(&msg.encode(), Instant::now()).unwrap(),
            );
        };
        ask(&mut session, ShellMsg::Spawn { cols: 80, rows: 24 });
        ask(
            &mut session,
            ShellMsg::Input(b"echo remote''-end\n".to_vec()),
        );
        let mut seen = Vec::new();
        let mut attached = false;
        wait_for("output", || {
            let f = read_frame(&mut tcp);
            if let Incoming::Data(d) = session.decrypt(&f, Instant::now()).unwrap() {
                match ShellMsg::decode(&d) {
                    Some(ShellMsg::Attached { .. }) => attached = true,
                    Some(ShellMsg::Output(o)) => seen.extend_from_slice(&o),
                    other => panic!("{other:?}"),
                }
            }
            seen.windows(10).any(|w| w == b"remote-end")
        });
        assert!(attached);
        // Stopping the remote end tells the peer.
        end.stop();
        wait_for("closed", || {
            let f = read_frame(&mut tcp);
            session.decrypt(&f, Instant::now()).unwrap() == Incoming::Closed
        });
        handle.shutdown();
    }
}
