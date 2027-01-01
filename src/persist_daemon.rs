// SPDX-License-Identifier: GPL-3.0-or-later
//! The session service: `patina --session-daemon` keeps the PTYs and shells of the window's
//! panes, so they survive when the window closes, crashes or restarts (persistent sessions, off
//! unless the user switches them on, see `persist_app.rs`).
//!
//! It listens on `$XDG_RUNTIME_DIR/patina/sessions.sock` (folder 0700, socket 0600) and serves
//! only its own user: the peer credentials of every connection are checked before a byte is
//! read, and nothing is sent to anyone else. Each shell has a pump thread that copies the
//! shell's output into a bounded ring (`persist_ring.rs`) and to the attached pane connection,
//! and the pane's input to the shell. When a window attaches again, the ring is replayed and
//! the live stream follows. Messages: `persist_proto.rs`; socket: `persist_sock.rs`.
//!
//! The service ends when no shell and no connection is left for a while, when its socket or the
//! runtime folder goes away, when the user's login ends (the login session it was started in
//! closes, or without a session id the user has no login left), on SIGTERM, SIGHUP or SIGINT,
//! and when the administrator's policy forbids it (read anew at every connection and every few
//! seconds; a policy file that cannot be used for a moment only refuses new connections). Its
//! shells end with it. Nothing is written to disk but its log (ids, counts and
//! error kinds; never commands, arguments, environment or output).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};
use polling::{Event as PollEvent, Events, PollMode, Poller};

use crate::persist_proto::{
    self as proto, FromDaemon, LayoutAssembler, Refusal, Role, ShellInfo, SpawnRequest, ToDaemon,
    Winsize, MAX_FRAME, PROTOCOL,
};
use crate::persist_ring::{Ring, RING_BYTES};
use crate::persist_sock::SeqSocket;
use crate::policy::SessionsVerdict;

/// The argument that starts the service.
pub const ARG: &str = "--session-daemon";
/// The socket in the socket folder.
pub const SOCKET_NAME: &str = "sessions.sock";
/// The lock file in the socket folder: one service per user.
pub const LOCK_NAME: &str = "sessions.lock";

/// The greeting must come this soon.
const HANDSHAKE: Duration = Duration::from_secs(2);
/// Most connections open at once.
const MAX_CONNECTIONS: usize = 300;
/// Most greetings in progress at once.
const MAX_HANDSHAKES: usize = 16;
/// Bytes queued for a pane connection before the shell's output is no longer read (the
/// shell waits, as for a slow terminal). Room for a whole replay and more.
const OUT_LIMIT: usize = RING_BYTES + (4 << 20);
/// Bytes of input queued for the shell before the pane connection is no longer read.
const IN_LIMIT: usize = 1 << 20;
/// Most bytes read from a PTY in one pass.
const READ_PASS: usize = 1 << 20;
/// A killed shell gets SIGKILL after this long.
pub(crate) const KILL_GRACE: Duration = Duration::from_secs(5);
/// Pumps get this long to end when the service stops.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// A shell gets SIGKILL this long after the SIGHUP of a stopping service (within `STOP_WAIT`).
const END_GRACE: Duration = Duration::from_secs(1);
/// How long a blocking send to a pane may take (the last frames before an exit).
const SEND_WAIT: Duration = Duration::from_secs(1);
/// The policy is read again every this many ticks of the real service (5 s).
const POLICY_TICKS: u32 = 5;
/// The end of the login must be seen this many ticks in a row (logind rewrites its files).
const LOGOUT_TICKS: u32 = 2;
/// Most frames read from a pane connection that hung up while no input fits (its socket
/// queue is bounded; this only guards the loop).
const DRAIN_FRAMES: usize = 4096;

/// Poller keys of a pump: the PTY and its child signal (as `tty::Pty::register` uses them),
/// the pane connection and the wake-up socket.
const KEY_PTY: usize = 0;
const KEY_CHILD: usize = 1;
const KEY_CLIENT: usize = 2;
const KEY_WAKE: usize = 3;

/// How the service runs (tests inject their own values).
pub struct Config {
    /// The socket folder (already checked: private and ours).
    pub dir: PathBuf,
    /// The only user that may connect.
    pub uid: u32,
    /// What the policy says about kept shells now (`policy::fresh_sessions_verdict`).
    pub policy: fn() -> SessionsVerdict,
    /// The policy is read again every this many ticks (and at every connection).
    pub policy_ticks: u32,
    /// What tells that the user's login ended (logind's files).
    pub logind: Option<Login>,
    /// How often the end conditions are checked.
    pub tick: Duration,
    /// No shell and no connection this long: the service ends.
    pub idle_grace: Duration,
    /// Most shells kept at once.
    pub max_shells: usize,
}

impl Config {
    /// The values of the real service for the socket folder `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            uid: crate::shellint::effective_uid(),
            policy: crate::policy::fresh_sessions_verdict,
            policy_ticks: POLICY_TICKS,
            logind: None,
            tick: Duration::from_secs(1),
            idle_grace: Duration::from_secs(10),
            max_shells: proto::MAX_SHELLS,
        }
    }
}

/// `Some(exit code)` when the first argument is [`ARG`]: then the service ran, and nothing else of
/// `main` may run.
pub fn run_from_args(mut args: impl Iterator<Item = OsString>) -> Option<i32> {
    if args.next()? != ARG {
        return None;
    }
    if args.next().is_some() {
        eprintln!("patina: {ARG} takes no other arguments");
        return Some(2);
    }
    Some(run())
}

/// The real service process.
fn run() -> i32 {
    // Descriptors inherited from the window (such as PTY masters of its local shells) would keep
    // those shells' terminals open as long as the service lives: close them all first.
    close_inherited_fds();
    // Started from the AppImage file, the AppImage runtime has set its variables again for the
    // service: its shells must not inherit them, nor the startup-notification ones (as for
    // local shells, `session::clear_startup_env`). No other thread runs yet.
    crate::session::clear_startup_env();
    // SAFETY: plain system call without pointers (it fails only for a group leader).
    // The umask stays the user's: the shells inherit it (the socket, the log and their
    // folders get explicit modes).
    unsafe {
        libc::setsid();
    }
    let _ = std::env::set_current_dir("/");
    // Its log goes to the state folder: that must be the one of 3.0.
    crate::first_start::run();
    let log_dir = crate::logging::state_dir().map(|dir| dir.join("sessions"));
    let log_dir = log_dir.filter(|dir| {
        dir.parent()
            .is_some_and(|parent| crate::logging::make_state_dir(parent).is_ok())
            && crate::logging::make_state_dir(dir).is_ok()
    });
    crate::logging::init(log_dir.as_deref());
    crate::crashlog::install(log_dir.clone());
    // The end signals only note that they came (the loop below acts on them). Not blocked and
    // not ignored: the shells would inherit that (a handler goes back to the default at exec).
    catch_end_signals();
    let dir = match crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR")) {
        Ok(dir) => dir,
        Err(reason) => {
            log::warn!("session service: no socket folder: {reason}");
            return 1;
        }
    };
    let remote_dir = dir.clone();
    let mut config = Config::new(dir);
    config.logind = login_watch(
        Path::new("/run/systemd"),
        std::env::var("XDG_SESSION_ID").ok(),
        crate::shellint::effective_uid(),
    );
    let handle = match serve(config) {
        Ok(handle) => handle,
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            log::info!("session service: another one runs already");
            return 0;
        }
        Err(err) => {
            log::warn!("session service could not start ({:?})", err.kind());
            return 1;
        }
    };
    log::info!("session service started");
    // Remote access to the kept shells while no window is open, if the user switched it on
    // (modules/relay/paths/remote_end.rs): it holds the device key only while it runs.
    let remote_stop = Arc::new(AtomicBool::new(false));
    let socket = remote_dir.join(SOCKET_NAME);
    #[cfg(not(fuzzing))]
    let remote =
        crate::remote::paths::remote_end::supervise(remote_dir, socket, Arc::clone(&remote_stop));
    // The fuzz crate has no remote end (it builds without the relay client).
    #[cfg(fuzzing)]
    let remote: Option<std::thread::JoinHandle<()>> = {
        let _ = (remote_dir, socket);
        None
    };
    let mut ending = false;
    loop {
        let signal = END_SIGNAL.load(Ordering::Acquire);
        if signal != 0 && !ending {
            log::info!("session service: end signal {signal}");
            ending = true;
            handle.shutdown();
        }
        if handle.wait(Duration::from_millis(200)) {
            remote_stop.store(true, Ordering::SeqCst);
            if let Some(remote) = remote {
                let _ = remote.join();
            }
            log::info!("session service ended");
            return 0;
        }
    }
}

/// The end signal that came, 0 for none.
static END_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn note_end_signal(signal: libc::c_int) {
    // An atomic store is async-signal-safe.
    END_SIGNAL.store(signal, Ordering::Release);
}

fn catch_end_signals() {
    for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        // SAFETY: the handler only stores into an atomic, which is async-signal-safe; the
        // action is fully initialised (empty mask, no flags but SA_RESTART).
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = note_end_signal as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Closes every descriptor above stderr.
fn close_inherited_fds() {
    let Ok(entries) = std::fs::read_dir("/proc/self/fd") else {
        return;
    };
    let fds: Vec<i32> = entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .filter(|&fd| fd > 2)
        .collect();
    for fd in fds {
        // SAFETY: closing a descriptor number; the directory handle used to list them is gone
        // (closing it again fails harmlessly with EBADF), nothing else is open yet.
        unsafe { libc::close(fd) };
    }
}

/// What tells the service that the user's login ended: logind's files, only ever read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Login {
    /// The file of the login session the service was started in.
    Session(PathBuf),
    /// Without a session id (a launcher that does not pass `XDG_SESSION_ID` on, as the user
    /// manager of a desktop): the user's file, and the folder of the session files it names.
    User { file: PathBuf, sessions: PathBuf },
}

impl Login {
    /// The login has ended (or its file is gone).
    fn ended(&self) -> bool {
        match self {
            Self::Session(file) => session_closed(file),
            Self::User { file, sessions } => user_logged_out(file, sessions),
        }
    }
}

/// A logind id: letters and digits, not too long (never a path).
fn valid_login_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// What to watch under logind's folder `run` (`/run/systemd`; tests use their own): the session
/// `session` (`XDG_SESSION_ID`) while it is open, else the user `uid` while it is logged in.
/// `None` without logind.
fn login_watch(run: &Path, session: Option<String>, uid: u32) -> Option<Login> {
    let sessions = run.join("sessions");
    if !sessions.is_dir() {
        return None;
    }
    if let Some(id) = session.filter(|id| valid_login_id(id)) {
        let file = sessions.join(id);
        // A session id left over from an earlier login (a shell in a tmux server that outlived
        // it) names a session that is gone or closing: the user's login is watched instead.
        if !session_closed(&file) {
            return Some(Login::Session(file));
        }
    }
    let file = run.join("users").join(uid.to_string());
    // Only a login that is there now is watched (else the service would end at once).
    (!user_logged_out(&file, &sessions)).then_some(Login::User { file, sessions })
}

/// A small file of logind (no link followed, at most 4 KiB); `None` when it cannot be opened.
fn read_login_file(file: &Path) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
        .ok()?;
    let mut text = String::new();
    // Unreadable text counts as empty.
    let _ = file.take(4096).read_to_string(&mut text);
    Some(text)
}

/// The value of `KEY=` in a logind file.
fn login_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
}

/// A connection may be served: its peer is the one allowed user.
pub(crate) fn authorize(cred: Option<libc::ucred>, uid: u32) -> bool {
    cred.is_some_and(|cred| cred.uid == uid)
}

/// The running service. Dropping it stops the service and its shells.
pub struct Handle {
    shared: Arc<Shared>,
}

impl Handle {
    /// Ends every shell and stops the service.
    pub fn shutdown(&self) {
        self.shared.request_stop();
    }

    /// Waits up to `limit` for the service to end; `true` when it has.
    pub fn wait(&self, limit: Duration) -> bool {
        let finished = self
            .shared
            .finished
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (finished, _) = self
            .shared
            .finished
            .1
            .wait_timeout_while(finished, limit, |done| !*done)
            .unwrap_or_else(|p| p.into_inner());
        *finished
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.shutdown();
        self.wait(STOP_WAIT + Duration::from_secs(1));
    }
}

/// What every thread of the service shares.
struct Shared {
    uid: u32,
    policy: fn() -> SessionsVerdict,
    max_shells: usize,
    registry: Mutex<Registry>,
    stop: AtomicBool,
    /// Set (with a notification) when a stop is requested.
    stopping: (Mutex<bool>, Condvar),
    /// Set when the service has ended.
    finished: (Mutex<bool>, Condvar),
    connections: AtomicUsize,
    handshakes: AtomicUsize,
}

impl Shared {
    fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
        let mut stopping = self.stopping.0.lock().unwrap_or_else(|p| p.into_inner());
        *stopping = true;
        self.stopping.1.notify_all();
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn registry(&self) -> std::sync::MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[derive(Default)]
struct Registry {
    shells: HashMap<u64, ShellEntry>,
    layout: Option<Vec<u8>>,
    /// Control connections, to be woken when the service stops.
    controls: Vec<Weak<Conn>>,
    /// Pump threads, joined when the service stops.
    pumps: Vec<std::thread::JoinHandle<()>>,
}

struct ShellEntry {
    pid: u32,
    size: Winsize,
    created: u64,
    attached: bool,
    commands: mpsc::Sender<PumpCmd>,
    wake: UnixStream,
}

impl ShellEntry {
    fn send(&self, command: PumpCmd) -> bool {
        if self.commands.send(command).is_err() {
            return false;
        }
        let _ = (&self.wake).write(&[1]);
        true
    }
}

enum PumpCmd {
    Attach(Conn, Winsize),
    /// The shell is to end (asked on a control connection).
    Kill,
    Shutdown,
}

/// A served connection; counted while it exists.
struct Conn {
    sock: SeqSocket,
    shared: Arc<Shared>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.shared.connections.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Binds `<dir>/sessions.sock` and serves on threads of its own. `ErrorKind::AddrInUse`: another
/// service runs. Never touches the signal mask, the umask or the working folder (tests run it
/// in their own process).
pub fn serve(config: Config) -> io::Result<Handle> {
    let lock = crate::instance::lock(&config.dir.join(LOCK_NAME))
        .map_err(|reason| io::Error::new(io::ErrorKind::AddrInUse, reason))?;
    let path = config.dir.join(SOCKET_NAME);
    if SeqSocket::connect(&path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "a service listens",
        ));
    }
    crate::instance::clear_stale_socket(&path).map_err(io::Error::other)?;
    let listener = SeqSocket::listen(&path)?;
    let guard = crate::instance::SocketGuard::new(&path)?;
    let shared = Arc::new(Shared {
        uid: config.uid,
        policy: config.policy,
        max_shells: config.max_shells,
        registry: Mutex::new(Registry::default()),
        stop: AtomicBool::new(false),
        stopping: (Mutex::new(false), Condvar::new()),
        finished: (Mutex::new(false), Condvar::new()),
        connections: AtomicUsize::new(0),
        handshakes: AtomicUsize::new(0),
    });
    let accept = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("sessions-accept".to_owned())
            .spawn(move || accept_loop(&shared, &listener))?
    };
    let supervisor = shared.clone();
    std::thread::Builder::new()
        .name("sessions-tick".to_owned())
        .spawn(move || {
            supervise(&supervisor, &config, &guard);
            stop_all(&supervisor);
            let _ = accept.join();
            drop(guard);
            drop(lock);
            let mut finished = supervisor
                .finished
                .0
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            *finished = true;
            supervisor.finished.1.notify_all();
        })?;
    Ok(Handle { shared })
}

/// Waits until the service must end (see the module description).
fn supervise(shared: &Shared, config: &Config, guard: &crate::instance::SocketGuard) {
    let mut idle_since: Option<Instant> = None;
    let mut logout_seen = 0;
    let mut ticks: u32 = 0;
    let mut unusable_seen = false;
    loop {
        {
            let stopping = shared.stopping.0.lock().unwrap_or_else(|p| p.into_inner());
            let (stopping, _) = shared
                .stopping
                .1
                .wait_timeout_while(stopping, config.tick, |stop| !*stop)
                .unwrap_or_else(|p| p.into_inner());
            if *stopping {
                return;
            }
        }
        let idle =
            shared.registry().shells.is_empty() && shared.connections.load(Ordering::Acquire) == 0;
        if idle {
            let since = *idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= config.idle_grace {
                log::info!("session service: nothing left to keep");
                return;
            }
        } else {
            idle_since = None;
        }
        if !config.dir.is_dir() || !guard.still_ours() {
            log::info!("session service: the socket went away");
            return;
        }
        if let Some(login) = &config.logind {
            logout_seen = if login.ended() { logout_seen + 1 } else { 0 };
            if logout_seen >= LOGOUT_TICKS {
                log::info!("session service: the login ended");
                return;
            }
        }
        ticks = ticks.wrapping_add(1);
        if ticks.is_multiple_of(config.policy_ticks.max(1)) {
            match (config.policy)() {
                SessionsVerdict::Forbidden => {
                    log::warn!("session service: the policy forbids kept shells now; ending them");
                    return;
                }
                // A typo being fixed, a file written in place: only a policy in effect that
                // forbids them ends the shells (new connections are refused meanwhile).
                SessionsVerdict::Unusable if !unusable_seen => {
                    log::warn!("session service: the policy cannot be used now; no new shells, the running ones stay");
                    unusable_seen = true;
                }
                SessionsVerdict::Unusable => {}
                SessionsVerdict::Allowed => unusable_seen = false,
            }
        }
    }
}

/// logind's session file is gone or says the session is closing.
fn session_closed(file: &Path) -> bool {
    read_login_file(file).is_none_or(|text| login_value(&text, "STATE") == Some("closing"))
}

/// The user has no login left: logind's user file is gone or says so (lingering, closing,
/// offline), or none of its sessions is a login of the user's own (a session of a `user*` class
/// that is not closing; the user manager's own session and background sessions do not count).
fn user_logged_out(file: &Path, sessions: &Path) -> bool {
    let Some(text) = read_login_file(file) else {
        return true;
    };
    if matches!(
        login_value(&text, "STATE"),
        Some("closing" | "lingering" | "offline")
    ) {
        return true;
    }
    let ids = login_value(&text, "SESSIONS").unwrap_or_default();
    !ids.split_whitespace()
        .filter(|id| valid_login_id(id))
        .take(64)
        .any(|id| {
            read_login_file(&sessions.join(id)).is_some_and(|session| {
                login_value(&session, "CLASS").is_some_and(|class| class.starts_with("user"))
                    && login_value(&session, "STATE") != Some("closing")
            })
        })
}

/// Ends every shell and connection and waits a little for the pumps.
fn stop_all(shared: &Shared) {
    shared.stop.store(true, Ordering::Release);
    let (pumps, controls) = {
        let mut registry = shared.registry();
        for entry in registry.shells.values() {
            entry.send(PumpCmd::Shutdown);
        }
        (
            std::mem::take(&mut registry.pumps),
            std::mem::take(&mut registry.controls),
        )
    };
    for control in controls.iter().filter_map(Weak::upgrade) {
        control.sock.shutdown();
    }
    let until = Instant::now() + STOP_WAIT;
    for pump in pumps {
        while !pump.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        if pump.is_finished() {
            let _ = pump.join();
        }
    }
}

fn accept_loop(shared: &Arc<Shared>, listener: &SeqSocket) {
    let mut refused_logged: Option<Instant> = None;
    while !shared.stopped() {
        let mut poll = libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid `pollfd` for the call.
        let ready = unsafe { libc::poll(&mut poll, 1, 100) };
        if ready <= 0 || shared.stopped() {
            continue;
        }
        let Ok(sock) = listener.accept() else {
            continue;
        };
        if !authorize(sock.peer_cred().ok(), shared.uid) {
            if refused_logged.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
                log::warn!("session service: a connection of another user was refused");
                refused_logged = Some(Instant::now());
            }
            continue;
        }
        if shared.connections.load(Ordering::Acquire) >= MAX_CONNECTIONS
            || shared.handshakes.load(Ordering::Acquire) >= MAX_HANDSHAKES
        {
            continue;
        }
        shared.connections.fetch_add(1, Ordering::AcqRel);
        let conn = Conn {
            sock,
            shared: shared.clone(),
        };
        shared.handshakes.fetch_add(1, Ordering::AcqRel);
        let thread_shared = shared.clone();
        let spawned = std::thread::Builder::new()
            .name("sessions-conn".to_owned())
            .spawn(move || serve_connection(&thread_shared, conn));
        if spawned.is_err() {
            shared.handshakes.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

fn send(conn: &Conn, msg: &FromDaemon) -> io::Result<()> {
    let frame = proto::encode_from_daemon(msg).map_err(|_| io::Error::other("encode"))?;
    conn.sock.send(&frame, true)
}

/// Reads one frame (blocking, up to the socket's timeout); `None` at the end, on errors and for
/// malformed frames.
fn receive(conn: &Conn, buf: &mut [u8]) -> Option<ToDaemon> {
    let len = conn.sock.recv(buf, true).ok().filter(|&len| len > 0)?;
    proto::decode_to_daemon(&buf[..len]).ok()
}

fn serve_connection(shared: &Arc<Shared>, conn: Conn) {
    let mut buf = vec![0u8; MAX_FRAME];
    let greeted = greet(shared, &conn, &mut buf);
    shared.handshakes.fetch_sub(1, Ordering::AcqRel);
    match greeted {
        Some(Role::Control) => control_loop(shared, conn, &mut buf),
        Some(Role::Pane) => pane_start(shared, conn, &mut buf),
        None => {}
    }
}

fn greet(shared: &Shared, conn: &Conn, buf: &mut [u8]) -> Option<Role> {
    conn.sock
        .set_timeouts(Some(HANDSHAKE), Some(HANDSHAKE))
        .ok()?;
    let Some(ToDaemon::Hello { version, role }) = receive(conn, buf) else {
        return None;
    };
    if version != PROTOCOL {
        let _ = send(conn, &FromDaemon::Refused(Refusal::Version));
        return None;
    }
    match (shared.policy)() {
        SessionsVerdict::Allowed => {}
        SessionsVerdict::Forbidden => {
            log::warn!("session service: the policy forbids kept shells; ending them");
            let _ = send(conn, &FromDaemon::Refused(Refusal::Policy));
            shared.request_stop();
            return None;
        }
        SessionsVerdict::Unusable => {
            log::warn!("session service: the policy cannot be used now; connection refused, the running shells stay");
            let _ = send(conn, &FromDaemon::Refused(Refusal::Policy));
            return None;
        }
    }
    if shared.stopped() {
        return None;
    }
    send(
        conn,
        &FromDaemon::Welcome {
            version: PROTOCOL,
            pid: std::process::id(),
        },
    )
    .ok()?;
    Some(role)
}

fn control_loop(shared: &Arc<Shared>, conn: Conn, buf: &mut [u8]) {
    let conn = Arc::new(conn);
    {
        // Those of connections that ended are let go here, or the list grows for as long as
        // the service lives.
        let mut registry = shared.registry();
        registry
            .controls
            .retain(|control| control.strong_count() > 0);
        registry.controls.push(Arc::downgrade(&conn));
    }
    if conn.sock.set_timeouts(None, Some(SEND_WAIT * 5)).is_err() {
        return;
    }
    let mut assembler = LayoutAssembler::default();
    while !shared.stopped() {
        let Some(msg) = receive(&conn, buf) else {
            break;
        };
        let ok = match msg {
            ToDaemon::List => {
                let mut shells: Vec<ShellInfo> = shared
                    .registry()
                    .shells
                    .iter()
                    .map(|(&id, entry)| ShellInfo {
                        id,
                        pid: entry.pid,
                        size: entry.size,
                        created: entry.created,
                        attached: entry.attached,
                    })
                    .collect();
                shells.sort_by_key(|shell| (shell.created, shell.id));
                send(&conn, &FromDaemon::Shells(shells)).is_ok()
            }
            ToDaemon::SetLayout { more, chunk } => match assembler.push(more, &chunk) {
                Ok(Some(layout)) => {
                    shared.registry().layout = (!layout.is_empty()).then_some(layout);
                    true
                }
                Ok(None) => true,
                Err(_) => false,
            },
            ToDaemon::GetLayout => {
                let layout = shared.registry().layout.clone().unwrap_or_default();
                let sent = proto::layout_chunks(&layout).all(|(more, chunk)| {
                    let piece = FromDaemon::Layout {
                        more,
                        chunk: chunk.to_vec(),
                    };
                    send(&conn, &piece).is_ok()
                });
                sent
            }
            ToDaemon::Shutdown => {
                log::info!("session service: asked to end");
                shared.request_stop();
                false
            }
            // A pane whose own connection is full or gone ends its shell this way; a shell
            // that ended already is no error.
            ToDaemon::KillShell { id } => {
                if let Some(entry) = shared.registry().shells.get(&id) {
                    entry.send(PumpCmd::Kill);
                }
                true
            }
            _ => false,
        };
        if !ok {
            break;
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// A random shell id: not zero, not in use.
fn random_id(registry: &Registry) -> u64 {
    loop {
        let mut bytes = [0u8; 8];
        // SAFETY: `bytes` is valid for writes of its length.
        let got = unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
        let id = if got == 8 {
            u64::from_ne_bytes(bytes)
        } else {
            // Not expected on Linux ≥ 3.17; still unique enough with the time and a counter.
            static NEXT: AtomicUsize = AtomicUsize::new(1);
            now_secs() << 20 ^ NEXT.fetch_add(1, Ordering::Relaxed) as u64
        };
        if id != 0 && !registry.shells.contains_key(&id) {
            return id;
        }
    }
}

fn window_size(size: Winsize) -> WindowSize {
    WindowSize {
        num_lines: size.rows,
        num_cols: size.cols,
        cell_width: size.cell_w,
        cell_height: size.cell_h,
    }
}

fn pane_start(shared: &Arc<Shared>, conn: Conn, buf: &mut [u8]) {
    match receive(&conn, buf) {
        Some(ToDaemon::Spawn(req)) => spawn_shell(shared, conn, req),
        Some(ToDaemon::Attach { id, size }) => {
            let registry = shared.registry();
            match registry.shells.get(&id) {
                Some(entry) => {
                    // The pump answers (`Ready`, the replay); if it has just ended, the
                    // connection closes with the command.
                    entry.send(PumpCmd::Attach(conn, size));
                }
                None => {
                    drop(registry);
                    let _ = send(&conn, &FromDaemon::Refused(Refusal::Unknown));
                }
            }
        }
        _ => {}
    }
}

fn spawn_shell(shared: &Arc<Shared>, conn: Conn, req: SpawnRequest) {
    let mut registry = shared.registry();
    if registry.shells.len() >= shared.max_shells || shared.stopped() {
        drop(registry);
        let _ = send(&conn, &FromDaemon::Refused(Refusal::Full));
        return;
    }
    let id = random_id(&registry);
    let options = tty::Options {
        shell: req
            .program
            .map(|program| tty::Shell::new(program, req.args)),
        working_directory: req.cwd.map(PathBuf::from).filter(|dir| dir.is_dir()),
        drain_on_exit: false,
        env: req.env.into_iter().collect(),
    };
    let pty = match crate::subprocess::retry_busy(|| tty::new(&options, window_size(req.size), 0)) {
        Ok(pty) => pty,
        Err(err) => {
            drop(registry);
            log::warn!(
                "session service: a shell could not start ({:?})",
                err.kind()
            );
            let _ = send(&conn, &FromDaemon::Refused(Refusal::Invalid));
            return;
        }
    };
    let Ok((wake_tx, wake_rx)) = UnixStream::pair() else {
        drop(registry);
        let _ = send(&conn, &FromDaemon::Refused(Refusal::Invalid));
        return;
    };
    let _ = wake_tx.set_nonblocking(true);
    let _ = wake_rx.set_nonblocking(true);
    let (commands, receiver) = mpsc::channel();
    let pid = pty.child().id();
    registry.shells.insert(
        id,
        ShellEntry {
            pid,
            size: req.size,
            created: now_secs(),
            attached: true,
            commands,
            wake: wake_tx,
        },
    );
    let pump_shared = shared.clone();
    let spawned = std::thread::Builder::new()
        .name("sessions-pump".to_owned())
        .spawn(move || {
            let entry = EntryGuard {
                shared: pump_shared.clone(),
                id,
            };
            let stop = pump_shared.clone();
            let ended = match Pump::new(id, pty, wake_rx, receiver, pump_shared, req.size) {
                Ok(mut pump) => {
                    pump.attach(conn, req.size, false);
                    pump.run();
                    pump.ended.take()
                }
                Err(err) => {
                    log::warn!(
                        "session service: a shell could not be served ({:?})",
                        err.kind()
                    );
                    None
                }
            };
            // The shell is gone from the list now; its pane may still be reading the end.
            drop(entry);
            if let Some(conn) = ended {
                linger(&conn.sock, &stop);
            }
        });
    match spawned {
        Ok(thread) => {
            registry.pumps.retain(|pump| !pump.is_finished());
            registry.pumps.push(thread);
            log::info!(
                "session service: shell started ({} kept)",
                registry.shells.len()
            );
        }
        Err(_) => {
            registry.shells.remove(&id);
        }
    }
}

/// How long the connection of a shell that ended stays open for its pane to read the last frames.
const LINGER: Duration = Duration::from_secs(10);

/// Keeps the connection of an ended shell open until the pane closes it (at most [`LINGER`]):
/// a pane's event loop does not read a socket that hung up, so closing first could cost it the
/// last output and the exit.
fn linger(sock: &SeqSocket, shared: &Shared) {
    let _ = sock.set_timeouts(Some(Duration::from_millis(200)), None);
    let until = Instant::now() + LINGER;
    let mut buf = [0u8; 256];
    while Instant::now() < until && !shared.stopped() {
        match sock.recv(&mut buf, true) {
            // Closed by the pane, or nothing to wait for any more.
            Ok(0) => return,
            Err(err)
                if !matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                        | io::ErrorKind::InvalidData
                ) =>
            {
                return
            }
            // Late input of the pane, or still waiting.
            _ => {}
        }
    }
}

/// Removes a shell's entry when its pump ends (also when it panics).
struct EntryGuard {
    shared: Arc<Shared>,
    id: u64,
}

impl Drop for EntryGuard {
    fn drop(&mut self) {
        self.shared.registry().shells.remove(&self.id);
    }
}

/// One shell: its PTY, its ring and the pane connection attached to it.
struct Pump {
    id: u64,
    pty: tty::Pty,
    poller: Arc<Poller>,
    wake: UnixStream,
    commands: mpsc::Receiver<PumpCmd>,
    shared: Arc<Shared>,
    ring: Ring,
    client: Option<Conn>,
    /// The pane connection after the shell ended (see [`linger`]).
    ended: Option<Conn>,
    /// Frames waiting for the pane connection, and their bytes.
    out: VecDeque<Vec<u8>>,
    out_bytes: usize,
    /// Input waiting for the shell.
    input: VecDeque<u8>,
    /// The PTY hung up (EIO): only the child's end is awaited.
    hung_up: bool,
    size: Winsize,
    /// When a killed shell gets SIGKILL.
    kill_at: Option<Instant>,
    buf: Vec<u8>,
}

impl Pump {
    fn new(
        id: u64,
        mut pty: tty::Pty,
        wake: UnixStream,
        commands: mpsc::Receiver<PumpCmd>,
        shared: Arc<Shared>,
        size: Winsize,
    ) -> io::Result<Self> {
        let poller = Arc::new(Poller::new()?);
        // SAFETY: the PTY, its signal socket and the wake socket are owned by the pump, which
        // deregisters them (`Drop`) before they are dropped.
        unsafe {
            pty.register(&poller, PollEvent::readable(KEY_PTY), PollMode::Level)?;
            poller.add_with_mode(&wake, PollEvent::readable(KEY_WAKE), PollMode::Level)?;
        }
        Ok(Self {
            id,
            pty,
            poller,
            wake,
            commands,
            shared,
            ring: Ring::new(RING_BYTES),
            client: None,
            ended: None,
            out: VecDeque::new(),
            out_bytes: 0,
            input: VecDeque::new(),
            hung_up: false,
            size,
            kill_at: None,
            buf: vec![0u8; MAX_FRAME],
        })
    }

    fn pid(&self) -> libc::pid_t {
        self.pty.child().id() as libc::pid_t
    }

    /// Signals the shell's process group (the shell leads its own session).
    fn signal_group(&self, signal: libc::c_int) {
        let pid = self.pid();
        if pid > 1 {
            // SAFETY: kill only sends a signal; a negative id names the shell's own group.
            unsafe { libc::kill(-pid, signal) };
        }
    }

    fn set_attached(&self, attached: bool) {
        if let Some(entry) = self.shared.registry().shells.get_mut(&self.id) {
            entry.attached = attached;
        }
    }

    fn queue(&mut self, frame: Vec<u8>) {
        self.out_bytes += frame.len();
        self.out.push_back(frame);
    }

    fn drop_client(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = self.poller.delete(&client.sock);
            self.out.clear();
            self.out_bytes = 0;
            self.set_attached(false);
        }
    }

    /// A pane connection attaches: the one before is told and closed; the new one gets
    /// `Ready` with a copy of the PTY master and, for a re-attach, the replay.
    fn attach(&mut self, conn: Conn, size: Winsize, replay: bool) {
        if let Some(old) = &self.client {
            if let Ok(frame) = proto::encode_from_daemon(&FromDaemon::Taken) {
                let _ = old.sock.send(&frame, false);
            }
        }
        self.drop_client();
        if conn.sock.set_timeouts(None, Some(SEND_WAIT)).is_err() {
            return;
        }
        let ready = FromDaemon::Ready {
            id: self.id,
            pid: self.pid() as u32,
        };
        let Ok(frame) = proto::encode_from_daemon(&ready) else {
            return;
        };
        if conn
            .sock
            .send_with_fd(&frame, self.pty.file().as_fd())
            .is_err()
        {
            return;
        }
        if replay {
            if size != self.size {
                self.resize(size);
            } else {
                // The same size: the program in front redraws anyway.
                self.signal_foreground(libc::SIGWINCH);
            }
            let (front, back) = self.ring.as_slices();
            let mut frames = Vec::new();
            proto::push_output_frames(&self.ring.restore_modes(), &mut |frame| frames.push(frame));
            proto::push_output_frames(front, &mut |frame| frames.push(frame));
            proto::push_output_frames(back, &mut |frame| frames.push(frame));
            for frame in frames {
                self.queue(frame);
            }
            if let Ok(frame) = proto::encode_from_daemon(&FromDaemon::ReplayEnd) {
                self.queue(frame);
            }
        }
        // SAFETY: the connection is owned by the pump (in `client`) and deleted from the poller
        // before it is dropped (`drop_client`).
        let added = unsafe {
            self.poller
                .add_with_mode(&conn.sock, PollEvent::readable(KEY_CLIENT), PollMode::Level)
        };
        if added.is_err() {
            return;
        }
        self.client = Some(conn);
        self.set_attached(true);
    }

    fn signal_foreground(&self, signal: libc::c_int) {
        // SAFETY: plain query on the PTY master the pump owns.
        let group = unsafe { libc::tcgetpgrp(self.pty.file().as_raw_fd()) };
        if group > 1 {
            // SAFETY: kill only sends a signal to the terminal's foreground group.
            unsafe { libc::kill(-group, signal) };
        }
    }

    fn resize(&mut self, size: Winsize) {
        let win = libc::winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: size.cols.saturating_mul(size.cell_w),
            ws_ypixel: size.rows.saturating_mul(size.cell_h),
        };
        // SAFETY: TIOCSWINSZ reads one `winsize`, valid for the call, on the PTY the pump owns.
        // (Never alacritty's `on_resize`: it ends the process when the call fails.)
        if unsafe { libc::ioctl(self.pty.file().as_raw_fd(), libc::TIOCSWINSZ, &win) } == 0 {
            self.size = size;
            if let Some(entry) = self.shared.registry().shells.get_mut(&self.id) {
                entry.size = size;
            }
        }
    }

    /// Reads what the shell wrote (up to a pass), into the ring and the queue.
    fn read_pty(&mut self) {
        let mut total = 0;
        while total < READ_PASS && self.out_bytes <= OUT_LIMIT {
            match self.pty.reader().read(&mut self.buf[..proto::MAX_PAYLOAD]) {
                Ok(0) => {
                    self.hung_up = true;
                    break;
                }
                Ok(len) => {
                    total += len;
                    self.ring.push(&self.buf[..len]);
                    if self.client.is_some() {
                        let mut frames = Vec::new();
                        proto::push_output_frames(&self.buf[..len], &mut |f| frames.push(f));
                        for frame in frames {
                            self.queue(frame);
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    // EIO: every program closed the terminal; the child's end follows.
                    self.hung_up = true;
                    break;
                }
            }
        }
    }

    fn write_pty(&mut self) {
        while !self.input.is_empty() {
            let (front, _) = self.input.as_slices();
            match self.pty.writer().write(front) {
                Ok(0) => break,
                Ok(len) => {
                    self.input.drain(..len);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.input.clear();
                    break;
                }
            }
        }
    }

    /// Sends queued frames until the socket is full.
    fn flush(&mut self) {
        let Some(client) = &self.client else {
            return;
        };
        let mut lost = false;
        while let Some(frame) = self.out.front() {
            match client.sock.send(frame, false) {
                Ok(()) => {
                    self.out_bytes -= frame.len();
                    self.out.pop_front();
                }
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    lost = true;
                    break;
                }
            }
        }
        if lost {
            self.drop_client();
        }
    }

    /// Ends the shell: SIGHUP now, SIGKILL after the grace time.
    fn kill(&mut self) {
        self.signal_group(libc::SIGHUP);
        self.kill_at.get_or_insert(Instant::now() + KILL_GRACE);
    }

    /// Ends the shell at once (the service stops): SIGHUP, then SIGKILL to its group if it is
    /// still there after [`END_GRACE`]. Dropping the PTY waits for the shell, so one that
    /// ignores SIGHUP would otherwise outlive the service and keep this thread forever.
    fn end_now(&mut self) {
        self.signal_group(libc::SIGHUP);
        let until = Instant::now() + END_GRACE;
        while Instant::now() < until {
            if matches!(self.pty.next_child_event(), Some(ChildEvent::Exited(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.signal_group(libc::SIGKILL);
    }

    /// Takes what the pane sent.
    fn read_client(&mut self) {
        for _ in 0..64 {
            let Some(client) = &self.client else {
                return;
            };
            if self.input.len() >= IN_LIMIT {
                // No room for more input. A connection that hung up is read to its end all
                // the same (its last frames may say `Kill`): its hang-up would wake the loop
                // again and again.
                if client.sock.hung_up() {
                    self.drain_hung_up();
                }
                return;
            }
            let len = match client.sock.recv(&mut self.buf, false) {
                Ok(0) => {
                    self.drop_client();
                    return;
                }
                Ok(len) => len,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                // The window closed its end with output unread: the kernel reports that first,
                // but the frames it sent before (such as `Kill`) are still to be read.
                Err(err) if err.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(_) => {
                    self.drop_client();
                    return;
                }
            };
            match proto::decode_to_daemon(&self.buf[..len]) {
                Ok(ToDaemon::Input(data)) => self.input.extend(data),
                Ok(ToDaemon::Resize(size)) => self.resize(size),
                Ok(ToDaemon::Kill) => self.kill(),
                // Detach, anything else and malformed frames: the connection ends, the shell
                // stays.
                _ => {
                    self.drop_client();
                    return;
                }
            }
        }
    }

    /// The frames left on a pane connection that hung up while no input fit: input that has no
    /// room is dropped, a `Kill` still ends the shell; then the connection is let go.
    fn drain_hung_up(&mut self) {
        for _ in 0..DRAIN_FRAMES {
            let Some(client) = &self.client else {
                return;
            };
            match client.sock.recv(&mut self.buf, false) {
                Ok(len) if len > 0 => {
                    if matches!(
                        proto::decode_to_daemon(&self.buf[..len]),
                        Ok(ToDaemon::Kill)
                    ) {
                        self.kill();
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::ConnectionReset
                    ) => {}
                _ => break,
            }
        }
        self.drop_client();
    }

    fn commands(&mut self) -> bool {
        let mut sink = [0u8; 64];
        while matches!((&self.wake).read(&mut sink), Ok(len) if len > 0) {}
        while let Ok(command) = self.commands.try_recv() {
            match command {
                PumpCmd::Attach(conn, size) => self.attach(conn, size, true),
                PumpCmd::Kill => self.kill(),
                PumpCmd::Shutdown => return false,
            }
        }
        true
    }

    fn interests(&mut self) {
        let pty = PollEvent::new(
            KEY_PTY,
            !self.hung_up && self.out_bytes <= OUT_LIMIT,
            !self.input.is_empty(),
        );
        let _ = self.pty.reregister(&self.poller, pty, PollMode::Level);
        if let Some(client) = &self.client {
            let event = PollEvent::new(
                KEY_CLIENT,
                self.input.len() < IN_LIMIT,
                !self.out.is_empty(),
            );
            let _ = self
                .poller
                .modify_with_mode(&client.sock, event, PollMode::Level);
        }
    }

    fn run(&mut self) {
        let mut events = Events::new();
        loop {
            self.interests();
            events.clear();
            let timeout = self
                .kill_at
                .map(|at| at.saturating_duration_since(Instant::now()))
                .unwrap_or(Duration::from_secs(1));
            if let Err(err) = self.poller.wait(&mut events, Some(timeout)) {
                if err.kind() != io::ErrorKind::Interrupted {
                    log::warn!("session service: polling failed ({:?})", err.kind());
                    self.end_now();
                    return;
                }
            }
            if self.shared.stopped() {
                self.end_now();
                return;
            }
            let mut child = false;
            for event in events.iter() {
                match event.key {
                    KEY_PTY => {
                        if event.readable {
                            self.read_pty();
                        }
                        if event.writable {
                            self.write_pty();
                        }
                    }
                    KEY_CHILD => child = true,
                    KEY_CLIENT => {
                        if event.readable {
                            self.read_client();
                        }
                        if event.writable {
                            self.flush();
                        }
                    }
                    KEY_WAKE => {
                        if !self.commands() {
                            self.end_now();
                            return;
                        }
                    }
                    _ => {}
                }
            }
            if !self.out.is_empty() {
                self.flush();
            }
            if child {
                if let Some(ChildEvent::Exited(status)) = self.pty.next_child_event() {
                    self.finish(status);
                    return;
                }
            }
            if self.kill_at.is_some_and(|at| Instant::now() >= at) {
                self.signal_group(libc::SIGKILL);
                self.kill_at = None;
            }
        }
    }

    /// The shell ended: its last output and the exit go to the pane, then the pump ends.
    fn finish(&mut self, status: Option<std::process::ExitStatus>) {
        if !self.hung_up {
            self.read_pty();
        }
        let raw = status.map(std::os::unix::process::ExitStatusExt::into_raw);
        if let Ok(frame) = proto::encode_from_daemon(&FromDaemon::Exit { status: raw }) {
            self.queue(frame);
        }
        if let Some(client) = self.client.take() {
            let _ = self.poller.delete(&client.sock);
            let sent = self
                .out
                .iter()
                .all(|frame| client.sock.send(frame, true).is_ok());
            if sent {
                client.sock.shutdown_write();
                self.ended = Some(client);
            }
        }
        log::info!("session service: a shell ended");
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = self.poller.delete(&client.sock);
        }
        let _ = self.poller.delete(&self.wake);
        let _ = self.pty.deregister(&self.poller);
    }
}

/// Tests elsewhere: a service in this process on a fresh private socket folder (with the
/// policy of the calling thread); the socket path is the third value.
#[cfg(test)]
pub(crate) fn serve_for_test() -> (crate::test_dir::TempDir, Handle, PathBuf) {
    serve_for_test_with(|| SessionsVerdict::Allowed, POLICY_TICKS)
}

/// [`serve_for_test`] with the policy `policy`, read again every `policy_ticks` ticks (50 ms).
#[cfg(test)]
pub(crate) fn serve_for_test_with(
    policy: fn() -> SessionsVerdict,
    policy_ticks: u32,
) -> (crate::test_dir::TempDir, Handle, PathBuf) {
    use std::os::unix::fs::DirBuilderExt;
    let tmp = crate::test_dir::TempDir::new();
    let dir = tmp.0.join("patina");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("the socket folder");
    let mut config = Config::new(dir.clone());
    config.tick = Duration::from_millis(50);
    // Not the 10 s of a real service: a test on a busy machine can take longer than that to
    // its first shell, and the service would end and take its socket along. Dropping the
    // handle ends it.
    config.idle_grace = Duration::from_secs(600);
    config.policy = policy;
    config.policy_ticks = policy_ticks;
    let handle = serve(config).expect("the session service");
    (tmp, handle, dir.join(SOCKET_NAME))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist_proto::MAX_PAYLOAD;
    use crate::test_dir::TempDir;

    const SIZE: Winsize = Winsize {
        cols: 80,
        rows: 24,
        cell_w: 8,
        cell_h: 16,
    };

    fn allowed() -> SessionsVerdict {
        SessionsVerdict::Allowed
    }

    fn forbidden() -> SessionsVerdict {
        SessionsVerdict::Forbidden
    }

    fn config(dir: &Path) -> Config {
        Config {
            dir: dir.to_owned(),
            uid: crate::shellint::effective_uid(),
            policy: allowed,
            policy_ticks: POLICY_TICKS,
            logind: None,
            tick: Duration::from_millis(50),
            idle_grace: Duration::from_secs(30),
            max_shells: 8,
        }
    }

    /// A private socket folder in a fresh temporary folder (the runtime folder of the test).
    fn runtime() -> (TempDir, PathBuf) {
        let tmp = TempDir::new();
        let dir = tmp.0.join("patina");
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        (tmp, dir)
    }

    use std::os::unix::fs::DirBuilderExt;

    struct Client {
        sock: SeqSocket,
        buf: Vec<u8>,
    }

    impl Client {
        fn connect(dir: &Path, role: Role) -> Self {
            let sock = SeqSocket::connect(&dir.join(SOCKET_NAME)).unwrap();
            sock.set_timeouts(Some(Duration::from_secs(5)), Some(Duration::from_secs(5)))
                .unwrap();
            let client = Self {
                sock,
                buf: vec![0; MAX_FRAME],
            };
            client.send(&ToDaemon::Hello {
                version: PROTOCOL,
                role,
            });
            client
        }

        fn greeted(dir: &Path, role: Role) -> Self {
            let mut client = Self::connect(dir, role);
            assert!(matches!(client.recv(), Some(FromDaemon::Welcome { .. })));
            client
        }

        /// Sends `msg`; a connection the service closed is seen at the next receive.
        fn send(&self, msg: &ToDaemon) {
            let _ = self.sock.send(&proto::encode_to_daemon(msg).unwrap(), true);
        }

        fn recv(&mut self) -> Option<FromDaemon> {
            let len = self.sock.recv(&mut self.buf, true).ok()?;
            if len == 0 {
                return None;
            }
            Some(proto::decode_from_daemon(&self.buf[..len]).unwrap())
        }

        fn list(&mut self) -> Vec<ShellInfo> {
            self.send(&ToDaemon::List);
            match self.recv() {
                Some(FromDaemon::Shells(shells)) => shells,
                other => panic!("{other:?}"),
            }
        }

        /// Collects output until `needle` shows up (or 5 s pass).
        fn output_until(&mut self, needle: &str) -> String {
            let until = Instant::now() + Duration::from_secs(5);
            let mut text = String::new();
            while Instant::now() < until && !text.contains(needle) {
                match self.recv() {
                    Some(FromDaemon::Output(data)) => text += &String::from_utf8_lossy(&data),
                    Some(FromDaemon::ReplayEnd) => text += "<END>",
                    Some(other) => text += &format!("<{other:?}>"),
                    None => break,
                }
            }
            text
        }
    }

    fn spawn(dir: &Path, script: &str) -> (Client, u64, u32) {
        let mut client = Client::greeted(dir, Role::Pane);
        client.send(&ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), script.to_owned()],
            cwd: Some("/".to_owned()),
            env: vec![("LC_ALL".to_owned(), "C".to_owned())],
            size: SIZE,
        }));
        match client.recv() {
            Some(FromDaemon::Ready { id, pid }) => (client, id, pid),
            other => panic!("{other:?}"),
        }
    }

    fn alive(pid: u32) -> bool {
        // A zombie still answers kill(0): look at its state too.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next());
        !stat.is_empty() && state != Some("Z")
    }

    fn wait_until(limit: Duration, mut check: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + limit;
        while Instant::now() < until {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        check()
    }

    #[test]
    fn a_foreign_user_is_refused() {
        assert!(!authorize(None, 1000));
        let cred = |uid| {
            Some(libc::ucred {
                pid: 1,
                uid,
                gid: 0,
            })
        };
        assert!(!authorize(cred(1001), 1000));
        assert!(!authorize(cred(0), 1000));
        assert!(authorize(cred(1000), 1000));

        // A service for another user (the injected uid): this process is a stranger to it.
        let (_tmp, dir) = runtime();
        let mut foreign = config(&dir);
        foreign.uid = crate::shellint::effective_uid().wrapping_add(1);
        let handle = serve(foreign).unwrap();
        let mut client = Client::connect(&dir, Role::Pane);
        client.send(&ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: vec!["-c".to_owned(), "exec sleep 600".to_owned()],
            cwd: None,
            env: Vec::new(),
            size: SIZE,
        }));
        // Not a single frame: the connection just ends.
        assert_eq!(client.recv(), None);
        assert!(handle.shared.registry().shells.is_empty());
        let mut control = Client::connect(&dir, Role::Control);
        assert_eq!(control.recv(), None);
        handle.shutdown();
        assert!(handle.wait(Duration::from_secs(5)));
    }

    #[test]
    fn socket_and_folder_are_private_and_strangers_are_left_alone() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let (_tmp, dir) = runtime();
        // A socket left behind by a crash is replaced.
        let stale = std::os::unix::net::UnixListener::bind(dir.join(SOCKET_NAME)).unwrap();
        drop(stale);
        let handle = serve(config(&dir)).unwrap();
        let meta = std::fs::metadata(dir.join(SOCKET_NAME)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(meta.uid(), crate::shellint::effective_uid());
        let folder = std::fs::metadata(&dir).unwrap();
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
        // A second service does not start while one runs.
        let err = serve(config(&dir)).err().expect("a second service");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        handle.shutdown();
        assert!(handle.wait(Duration::from_secs(5)));
        assert!(!dir.join(SOCKET_NAME).exists(), "the socket is removed");
        drop(handle);

        // A regular file at the path is never touched.
        std::fs::write(dir.join(SOCKET_NAME), "mine").unwrap();
        assert!(serve(config(&dir)).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(SOCKET_NAME)).unwrap(),
            "mine"
        );
    }

    #[test]
    fn client_eof_keeps_the_shell() {
        let (_tmp, dir) = runtime();
        let handle = serve(config(&dir)).unwrap();
        let (mut client, id, pid) = spawn(&dir, "echo started; exec sleep 600");
        assert!(client.output_until("started").contains("started"));
        // The window dies: no Detach, the socket just closes.
        drop(client);
        let mut control = Client::greeted(&dir, Role::Control);
        assert!(wait_until(Duration::from_secs(5), || {
            control
                .list()
                .iter()
                .any(|shell| shell.id == id && !shell.attached)
        }));
        assert!(alive(pid));
        let mut pane = Client::greeted(&dir, Role::Pane);
        pane.send(&ToDaemon::Attach { id, size: SIZE });
        assert!(matches!(pane.recv(), Some(FromDaemon::Ready { id: got, .. }) if got == id));
        let replay = pane.output_until("<END>");
        assert!(replay.contains("started"), "{replay}");
        pane.send(&ToDaemon::Kill);
        let rest = pane.output_until("Exit");
        assert!(rest.contains("Exit"), "{rest}");
        assert!(wait_until(Duration::from_secs(5), || control
            .list()
            .is_empty()));
        assert!(wait_until(Duration::from_secs(5), || !alive(pid)));
        drop(handle);
    }

    #[test]
    fn output_while_detached_is_replayed_in_order() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let (client, id, _) = spawn(&dir, "echo aaa; sleep 0.3; echo bbb; exec sleep 600");
        client.send(&ToDaemon::Detach);
        drop(client);
        std::thread::sleep(Duration::from_millis(600));
        let mut pane = Client::greeted(&dir, Role::Pane);
        pane.send(&ToDaemon::Attach { id, size: SIZE });
        assert!(matches!(pane.recv(), Some(FromDaemon::Ready { .. })));
        let replay = pane.output_until("<END>");
        let (a, b) = (replay.find("aaa"), replay.find("bbb"));
        assert!(a.is_some() && b.is_some() && a < b, "{replay}");
        pane.send(&ToDaemon::Kill);
    }

    #[test]
    fn modes_a_program_set_before_the_ring_wrapped_come_back_with_the_replay() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        // A full-screen program: alternate screen, mouse, bracketed paste, then more output
        // than the ring keeps.
        let script = "printf '\\033[?1049h\\033[?1000h\\033[?1006h\\033[?2004h\\033[?25l'; \
            yes 0123456789012345678901234567890123456789012345678901234567890123456789 | head -c 5300000; \
            echo done-writing; exec sleep 600";
        let (client, id, _) = spawn(&dir, script);
        client.send(&ToDaemon::Detach);
        drop(client);
        std::thread::sleep(Duration::from_secs(2));
        let mut pane = Client::greeted(&dir, Role::Pane);
        pane.send(&ToDaemon::Attach { id, size: SIZE });
        assert!(matches!(pane.recv(), Some(FromDaemon::Ready { .. })));
        let mut replay = String::new();
        let until = Instant::now() + Duration::from_secs(20);
        while Instant::now() < until {
            match pane.recv() {
                Some(FromDaemon::Output(data)) => replay += &String::from_utf8_lossy(&data),
                Some(FromDaemon::ReplayEnd) | None => break,
                Some(_) => {}
            }
        }
        assert!(
            replay.len() > 3_000_000,
            "the ring was full: {}",
            replay.len()
        );
        assert!(
            replay.ends_with("done-writing\r\n"),
            "the end of the output"
        );
        let head: String = replay.chars().take(200).collect();
        for mode in [
            "\x1b[?1049h",
            "\x1b[?1000h",
            "\x1b[?1006h",
            "\x1b[?2004h",
            "\x1b[?25l",
        ] {
            assert!(head.contains(mode), "{mode:?} is not restored: {head:?}");
        }
        pane.send(&ToDaemon::Kill);
    }

    #[test]
    fn the_list_of_control_connections_does_not_grow_with_every_connection() {
        let (_tmp, dir) = runtime();
        let handle = serve(config(&dir)).unwrap();
        for _ in 0..40 {
            let mut control = Client::greeted(&dir, Role::Control);
            assert!(control.list().is_empty());
        }
        let mut last = Client::greeted(&dir, Role::Control);
        assert!(last.list().is_empty());
        // The ended ones are let go when the next connection comes (its thread may still be
        // on its way out for a moment: wait for the count to settle).
        assert!(wait_until(Duration::from_secs(5), || {
            let mut again = Client::greeted(&dir, Role::Control);
            again.list();
            handle.shared.registry().controls.len() <= 4
        }));
    }

    #[test]
    fn exit_status_reaches_the_client() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let (mut client, id, _) = spawn(&dir, "sleep 0.2; exit 3");
        let mut status = None;
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            match client.recv() {
                Some(FromDaemon::Exit { status: got }) => {
                    status = got;
                    break;
                }
                Some(_) => {}
                None => break,
            }
        }
        let raw = status.expect("an exit status");
        assert!(libc::WIFEXITED(raw));
        assert_eq!(libc::WEXITSTATUS(raw), 3);
        assert_eq!(client.recv(), None, "Exit is the last frame");
        let mut control = Client::greeted(&dir, Role::Control);
        assert!(wait_until(Duration::from_secs(5), || {
            !control.list().iter().any(|shell| shell.id == id)
        }));
    }

    #[test]
    fn kill_ends_the_process_group() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let (mut client, _, pid) = spawn(&dir, "sleep 600 & echo bg=$!; exec sleep 600");
        let text = client.output_until("\n");
        let background: u32 = text
            .split("bg=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|pid| pid.parse().ok())
            .unwrap_or_else(|| panic!("{text}"));
        assert!(alive(background));
        client.send(&ToDaemon::Kill);
        assert!(wait_until(Duration::from_secs(3), || !alive(pid) && !alive(background)));
    }

    #[test]
    fn a_second_attach_takes_over() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let (mut first, id, _) = spawn(&dir, "exec cat");
        let mut second = Client::greeted(&dir, Role::Pane);
        second.send(&ToDaemon::Attach { id, size: SIZE });
        assert!(matches!(second.recv(), Some(FromDaemon::Ready { .. })));
        assert!(first.output_until("Taken").contains("Taken"));
        assert_eq!(first.recv(), None);
        second.send(&ToDaemon::Input(b"ping\n".to_vec()));
        assert!(second.output_until("ping").contains("ping"));
        second.send(&ToDaemon::Kill);
    }

    /// The policy of `a_policy_that_forbids_ends_the_service_and_its_shells` (only that test
    /// changes it).
    static FORBID: AtomicBool = AtomicBool::new(false);

    fn changing() -> SessionsVerdict {
        if FORBID.load(Ordering::SeqCst) {
            SessionsVerdict::Forbidden
        } else {
            SessionsVerdict::Allowed
        }
    }

    #[test]
    fn a_policy_that_forbids_ends_the_service_and_its_shells() {
        let (_tmp, dir) = runtime();
        let mut cfg = config(&dir);
        cfg.policy = changing;
        let handle = serve(cfg).unwrap();
        let (_client, _, pid) = spawn(&dir, "exec sleep 600");
        // The administrator forbids kept shells while the service runs: the next connection
        // finds out, and the service ends with its shells.
        FORBID.store(true, Ordering::SeqCst);
        let mut client = Client::connect(&dir, Role::Control);
        assert_eq!(client.recv(), Some(FromDaemon::Refused(Refusal::Policy)));
        assert!(handle.wait(Duration::from_secs(5)), "the service ended");
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));

        let (_tmp, dir) = runtime();
        let mut strict = config(&dir);
        strict.policy = forbidden;
        let handle = serve(strict).unwrap();
        let mut client = Client::connect(&dir, Role::Pane);
        assert_eq!(client.recv(), Some(FromDaemon::Refused(Refusal::Policy)));
        assert!(handle.wait(Duration::from_secs(5)), "the service ended");
    }

    #[test]
    fn a_shell_that_ignores_the_hang_up_still_ends_with_the_service() {
        let (_tmp, dir) = runtime();
        let handle = serve(config(&dir)).unwrap();
        let (mut client, _, pid) = spawn(&dir, "trap '' HUP; echo ready; sleep 600; :");
        assert!(client.output_until("ready").contains("ready"));
        handle.shutdown();
        assert!(handle.wait(Duration::from_secs(5)), "the service ended");
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));
    }

    #[test]
    fn the_end_of_the_login_session_ends_the_service() {
        let (tmp, dir) = runtime();
        let sessions = tmp.0.join("sessions");
        std::fs::create_dir(&sessions).unwrap();
        std::fs::write(sessions.join("7"), "UID=1000\nSTATE=active\n").unwrap();
        let mut cfg = config(&dir);
        cfg.logind = Some(Login::Session(sessions.join("7")));
        let handle = serve(cfg).unwrap();
        let (_client, _, pid) = spawn(&dir, "exec sleep 600");
        assert!(!handle.wait(Duration::from_millis(200)));
        std::fs::write(sessions.join("7"), "UID=1000\nSTATE=closing\n").unwrap();
        assert!(handle.wait(Duration::from_secs(5)));
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));

        // Without a session id: the user's login. A login (class "user") keeps the service;
        // the user manager's own session ("manager") alone does not.
        let (tmp, dir) = runtime();
        let run = tmp.0.join("systemd");
        let sessions = run.join("sessions");
        let users = run.join("users");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&users).unwrap();
        std::fs::write(sessions.join("1"), "STATE=active\nCLASS=manager\n").unwrap();
        std::fs::write(
            sessions.join("3"),
            "STATE=active\nCLASS=user\nTYPE=wayland\n",
        )
        .unwrap();
        let user = users.join("1000");
        std::fs::write(&user, "NAME=me\nSTATE=active\nSESSIONS=1 3\n").unwrap();
        let login = login_watch(&run, None, 1000).expect("the user's login is watched");
        assert_eq!(
            login,
            Login::User {
                file: user.clone(),
                sessions: sessions.clone()
            }
        );
        let mut cfg = config(&dir);
        cfg.logind = Some(login);
        let handle = serve(cfg).unwrap();
        let (_client, _, pid) = spawn(&dir, "exec sleep 600");
        assert!(!handle.wait(Duration::from_millis(400)), "logged in");
        // Logged out with lingering on: only the user manager's session is left.
        std::fs::write(&user, "NAME=me\nSTATE=lingering\nSESSIONS=1\n").unwrap();
        assert!(handle.wait(Duration::from_secs(5)), "the login ended");
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));

        // The socket removed (the runtime folder is cleaned up): the same.
        let (_tmp, dir) = runtime();
        let handle = serve(config(&dir)).unwrap();
        std::fs::remove_file(dir.join(SOCKET_NAME)).unwrap();
        assert!(handle.wait(Duration::from_secs(5)));
    }

    #[test]
    fn the_users_login_without_a_session_id() {
        let tmp = TempDir::new();
        let run = tmp.0.join("systemd");
        // No logind: nothing to watch.
        assert_eq!(login_watch(&run, None, 1000), None);
        let sessions = run.join("sessions");
        let users = run.join("users");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&users).unwrap();
        // A session id of an open session wins.
        std::fs::write(sessions.join("c2"), "STATE=active\nCLASS=user\n").unwrap();
        assert_eq!(
            login_watch(&run, Some("c2".to_owned()), 1000),
            Some(Login::Session(sessions.join("c2")))
        );
        // A malformed one is never a path: the user is watched instead, but only while logged
        // in (here no user file: else the service would end at once).
        assert_eq!(login_watch(&run, Some("../x".to_owned()), 1000), None);
        let user = users.join("1000");
        std::fs::write(sessions.join("4"), "STATE=online\nCLASS=user\nTYPE=tty\n").unwrap();
        std::fs::write(sessions.join("5"), "STATE=active\nCLASS=background\n").unwrap();
        std::fs::write(sessions.join("6"), "STATE=closing\nCLASS=user\n").unwrap();
        // A session id left over from an earlier login (gone, or closing): the same as none.
        assert_eq!(login_watch(&run, Some("7".to_owned()), 1000), None);
        assert_eq!(login_watch(&run, Some("6".to_owned()), 1000), None);
        std::fs::write(&user, "STATE=active\nSESSIONS=4 6\n").unwrap();
        let watched = Some(Login::User {
            file: user.clone(),
            sessions: sessions.clone(),
        });
        assert_eq!(login_watch(&run, Some("7".to_owned()), 1000), watched);
        assert_eq!(login_watch(&run, Some("6".to_owned()), 1000), watched);
        assert_eq!(
            login_watch(&run, Some("4".to_owned()), 1000),
            Some(Login::Session(sessions.join("4")))
        );
        let out = |text: &str| {
            std::fs::write(&user, text).unwrap();
            user_logged_out(&user, &sessions)
        };
        assert!(!out("STATE=online\nSESSIONS=4\n"));
        assert!(!out("STATE=active\nSESSIONS=5 4 1\n"));
        assert!(out("STATE=lingering\nSESSIONS=4\n"));
        assert!(out("STATE=closing\nSESSIONS=4\n"));
        assert!(out("STATE=offline\n"));
        assert!(out("STATE=active\nSESSIONS=\n"));
        assert!(
            out("STATE=active\nSESSIONS=5 6 404\n"),
            "no login of the user's own"
        );
        assert!(out("STATE=active\nSESSIONS=../4\n"), "never a path");
        std::fs::remove_file(&user).unwrap();
        assert!(user_logged_out(&user, &sessions), "the file is gone");
        // A link is never followed.
        std::fs::write(tmp.0.join("elsewhere"), "STATE=active\nSESSIONS=4\n").unwrap();
        std::os::unix::fs::symlink(tmp.0.join("elsewhere"), &user).unwrap();
        assert!(user_logged_out(&user, &sessions));
    }

    /// The policy of `a_policy_that_forbids_later_ends_the_service_without_a_connection` (only
    /// that test changes it).
    static FORBID_LATER: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

    fn changing_later() -> SessionsVerdict {
        match FORBID_LATER.load(Ordering::SeqCst) {
            0 => SessionsVerdict::Allowed,
            1 => SessionsVerdict::Unusable,
            _ => SessionsVerdict::Forbidden,
        }
    }

    #[test]
    fn a_policy_that_forbids_later_ends_the_service_without_a_connection() {
        let (_tmp, dir) = runtime();
        let mut cfg = config(&dir);
        cfg.policy = changing_later;
        let handle = serve(cfg).unwrap();
        let (client, _, pid) = spawn(&dir, "exec sleep 600");
        client.send(&ToDaemon::Detach);
        drop(client);
        assert!(!handle.wait(Duration::from_millis(400)));
        // The file cannot be used for a while (a typo, written in place): new connections are
        // refused, the service and its shells stay.
        FORBID_LATER.store(1, Ordering::SeqCst);
        let mut refused = Client::connect(&dir, Role::Control);
        assert_eq!(refused.recv(), Some(FromDaemon::Refused(Refusal::Policy)));
        assert!(!handle.wait(Duration::from_millis(600)), "still there");
        assert!(alive(pid));
        // Forbidden while no window is connected (none may ever come): the service reads the
        // policy again on its own and ends with its shells.
        FORBID_LATER.store(2, Ordering::SeqCst);
        assert!(handle.wait(Duration::from_secs(3)), "the service ended");
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));
    }

    #[test]
    fn a_full_pane_connection_that_hangs_up_is_let_go() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        // A program that reads no input (a stalled ssh): what the pane sends piles up in the
        // service until it takes no more.
        let (mut client, id, pid) = spawn(&dir, "stty raw -echo; echo ready; exec sleep 600");
        assert!(client.output_until("ready").contains("ready"));
        let input = proto::encode_to_daemon(&ToDaemon::Input(vec![b'x'; MAX_PAYLOAD])).unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        let mut full_since: Option<Instant> = None;
        loop {
            match client.sock.send(&input, false) {
                Ok(()) => full_since = None,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    let since = *full_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_millis(500) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("{err}"),
            }
            assert!(Instant::now() < until, "the connection never filled");
        }
        // Its `Kill` does not fit either; then the window's end closes the connection.
        let kill = proto::encode_to_daemon(&ToDaemon::Kill).unwrap();
        assert!(client.sock.send(&kill, false).is_err());
        drop(client);
        let mut control = Client::greeted(&dir, Role::Control);
        assert!(
            wait_until(Duration::from_secs(3), || {
                control
                    .list()
                    .iter()
                    .any(|shell| shell.id == id && !shell.attached)
            }),
            "the connection is let go (the pump does not spin on its hang-up)"
        );
        assert!(alive(pid), "its Kill was lost");
        // A control connection can still end it.
        control.send(&ToDaemon::KillShell { id });
        assert!(wait_until(Duration::from_secs(3), || !alive(pid)));
        assert!(wait_until(Duration::from_secs(3), || control
            .list()
            .is_empty()));
        // An unknown or ended shell is no error: the connection stays.
        control.send(&ToDaemon::KillShell { id });
        assert!(control.list().is_empty());
    }

    #[test]
    fn an_idle_service_ends_unless_a_window_is_connected() {
        let (_tmp, dir) = runtime();
        let mut cfg = config(&dir);
        cfg.idle_grace = Duration::from_millis(200);
        let handle = serve(cfg).unwrap();
        let control = Client::greeted(&dir, Role::Control);
        assert!(
            !handle.wait(Duration::from_millis(600)),
            "a window is connected"
        );
        drop(control);
        assert!(handle.wait(Duration::from_secs(5)));
    }

    #[test]
    fn the_layout_round_trips_and_too_large_is_refused() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let mut control = Client::greeted(&dir, Role::Control);
        control.send(&ToDaemon::GetLayout);
        assert_eq!(
            control.recv(),
            Some(FromDaemon::Layout {
                more: false,
                chunk: Vec::new()
            })
        );
        let layout: Vec<u8> = (0..300 * 1024).map(|i| b'a' + (i % 26) as u8).collect();
        for (more, chunk) in proto::layout_chunks(&layout) {
            control.send(&ToDaemon::SetLayout {
                more,
                chunk: chunk.to_vec(),
            });
        }
        let fetch = |control: &mut Client| {
            control.send(&ToDaemon::GetLayout);
            let mut got = Vec::new();
            loop {
                match control.recv() {
                    Some(FromDaemon::Layout { more, chunk }) => {
                        got.extend_from_slice(&chunk);
                        if !more {
                            return got;
                        }
                    }
                    other => panic!("{other:?}"),
                }
            }
        };
        assert_eq!(fetch(&mut control), layout);
        // Over 1 MiB: the connection closes, the layout stays.
        for _ in 0..=proto::MAX_LAYOUT / MAX_PAYLOAD {
            control.send(&ToDaemon::SetLayout {
                more: true,
                chunk: vec![b'x'; MAX_PAYLOAD],
            });
        }
        assert_eq!(control.recv(), None);
        let mut control = Client::greeted(&dir, Role::Control);
        assert_eq!(fetch(&mut control), layout);
    }

    #[test]
    fn too_many_shells_are_refused() {
        let (_tmp, dir) = runtime();
        let mut cfg = config(&dir);
        cfg.max_shells = 2;
        let _handle = serve(cfg).unwrap();
        let (a, _, _) = spawn(&dir, "exec sleep 600");
        let (b, _, _) = spawn(&dir, "exec sleep 600");
        let mut third = Client::greeted(&dir, Role::Pane);
        third.send(&ToDaemon::Spawn(SpawnRequest {
            program: Some("/bin/sh".to_owned()),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            size: SIZE,
        }));
        assert_eq!(third.recv(), Some(FromDaemon::Refused(Refusal::Full)));
        a.send(&ToDaemon::Kill);
        b.send(&ToDaemon::Kill);
    }

    #[test]
    fn bad_frames_close_only_that_connection() {
        let (_tmp, dir) = runtime();
        let _handle = serve(config(&dir)).unwrap();
        let (client, id, pid) = spawn(&dir, "exec sleep 600");
        client.sock.send(&[0x30, 0, 0, 1, b'x'], true).unwrap();
        let mut client = client;
        assert_eq!(client.recv(), None);
        let mut control = Client::greeted(&dir, Role::Control);
        assert!(wait_until(Duration::from_secs(3), || {
            control
                .list()
                .iter()
                .any(|shell| shell.id == id && !shell.attached)
        }));
        assert!(alive(pid));
        // A wrong version is refused with a reason.
        let sock = SeqSocket::connect(&dir.join(SOCKET_NAME)).unwrap();
        sock.send(
            &proto::encode_to_daemon(&ToDaemon::Hello {
                version: PROTOCOL + 1,
                role: Role::Control,
            })
            .unwrap(),
            true,
        )
        .unwrap();
        let mut version = Client {
            sock,
            buf: vec![0; MAX_FRAME],
        };
        assert_eq!(version.recv(), Some(FromDaemon::Refused(Refusal::Version)));
        // An unknown shell.
        let mut pane = Client::greeted(&dir, Role::Pane);
        pane.send(&ToDaemon::Attach { id: 1, size: SIZE });
        assert_eq!(pane.recv(), Some(FromDaemon::Refused(Refusal::Unknown)));
    }
}
