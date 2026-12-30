// SPDX-License-Identifier: GPL-3.0-or-later
//! The secrets socket: `$XDG_RUNTIME_DIR/patina/secrets.sock`.
//!
//! Like the other sockets of Patina (see `instance.rs`) it exists only in a private runtime
//! folder of this user (no fallback to /tmp: without one, scripts get no secrets). The
//! `patina` folder is 0700, the socket 0600, both ours; the client refuses anything else, and
//! both ends check that the other runs as the same user (`SO_PEERCRED`).
//!
//! One request per connection. The server reads it within [`READ_WINDOW`], at most
//! [`MAX_CONNECTIONS`] are open at once (more are answered "busy" at once, without reading),
//! and an answer is written within [`WRITE_TIMEOUT`]. The requester keeps its end open until
//! the answer comes: closing it (or sending more) withdraws the request and takes its card
//! away.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::broker::{decision, Incoming, Reply, MAX_LIFE};
use super::log::{Decision, Record};
use super::peer::{self, Requester};
use super::proto::{self, Answer, ProtoError, Received};
use crate::instance::SocketGuard;
use crate::modules::secrets::sources::SecretRef;
use crate::modules::secrets::vault::Approval;

pub const SOCKET_NAME: &str = "secrets.sock";
const LOCK_NAME: &str = "secrets.lock";
/// Most connections served at once.
pub const MAX_CONNECTIONS: usize = 8;
/// The whole request must arrive within this time.
pub const READ_WINDOW: Duration = Duration::from_secs(2);
/// Writing the answer may take this long.
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the server waits for the app's decision (the app ends every wait before).
pub const SERVER_WAIT: Duration = MAX_LIFE.saturating_add(Duration::from_secs(10));
/// How long the client waits for the answer.
pub const CLIENT_WAIT: Duration = SERVER_WAIT.saturating_add(Duration::from_secs(10));
/// How often a waiting connection looks whether its requester is still there.
const POLL_EVERY: Duration = Duration::from_millis(250);
/// The longest socket path (`sun_path`).
const MAX_SOCKET_PATH: usize = 107;

/// Whether `meta` is a folder of `uid` that nobody else may enter.
pub fn private_dir(meta: &fs::Metadata, uid: u32) -> bool {
    meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0
}

/// Whether `meta` is a socket of `uid` that nobody else may open.
pub fn private_socket(meta: &fs::Metadata, uid: u32) -> bool {
    meta.file_type().is_socket() && meta.uid() == uid && meta.mode() & 0o077 == 0
}

/// Why the running Patina cannot be asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// No Patina serves the socket (or no runtime folder).
    NoPatina(String),
    /// Something is there, but not as it must be (another owner, wrong modes, a link).
    Unsafe(String),
}

/// The socket path for the client: `<runtime>/patina/secrets.sock`, checked but never created.
pub fn client_path(runtime: Option<OsString>, uid: u32) -> Result<PathBuf, ConnectError> {
    let runtime = crate::envpath::absolute(runtime).ok_or_else(|| {
        ConnectError::NoPatina("XDG_RUNTIME_DIR is not set or not absolute".to_owned())
    })?;
    let check = |path: &Path, what: &str| -> Result<(), ConnectError> {
        match fs::symlink_metadata(path) {
            Ok(meta) if private_dir(&meta, uid) => Ok(()),
            Ok(_) => Err(ConnectError::Unsafe(format!(
                "{} is not a private folder of this user",
                path.display()
            ))),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Err(ConnectError::NoPatina(
                format!("{what} {} does not exist", path.display()),
            )),
            Err(err) => Err(ConnectError::Unsafe(format!(
                "{} cannot be read ({:?})",
                path.display(),
                err.kind()
            ))),
        }
    };
    check(&runtime, "the runtime folder")?;
    let dir = runtime.join("patina");
    check(&dir, "the folder")?;
    let socket = dir.join(SOCKET_NAME);
    match fs::symlink_metadata(&socket) {
        Ok(meta) if private_socket(&meta, uid) => Ok(socket),
        Ok(_) => Err(ConnectError::Unsafe(format!(
            "{} is not a private socket of this user",
            socket.display()
        ))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Err(ConnectError::NoPatina(
            "no running Patina serves secrets".to_owned(),
        )),
        Err(err) => Err(ConnectError::Unsafe(format!(
            "{} cannot be read ({:?})",
            socket.display(),
            err.kind()
        ))),
    }
}

/// Connects to the socket at `path` and checks that the server runs as `uid`.
pub fn connect(path: &Path, uid: u32) -> Result<UnixStream, ConnectError> {
    let stream = UnixStream::connect(path).map_err(|err| match err.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            ConnectError::NoPatina("no running Patina serves secrets".to_owned())
        }
        kind => ConnectError::NoPatina(format!("the socket cannot be reached ({kind:?})")),
    })?;
    if peer::admit(peer::peer_cred(&stream), uid).is_err() {
        return Err(ConnectError::Unsafe(
            "the socket is served by another user".to_owned(),
        ));
    }
    Ok(stream)
}

/// Sends a request for `names` on `stream` and reads the answer (waiting up to `wait`).
pub fn ask(
    stream: &UnixStream,
    names: &[SecretRef],
    wait: Duration,
) -> Result<Received, ProtoError> {
    use std::io::Write;
    let mut stream = stream;
    stream.set_write_timeout(Some(WRITE_TIMEOUT))?;
    stream.set_read_timeout(Some(wait))?;
    stream.write_all(&proto::encode_request(names))?;
    // The end stays open: closing it would withdraw the request.
    proto::read_answer(&mut stream, names.len())
}

// ---------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------

/// The socket of this Patina, until it serves.
pub struct Server {
    listener: UnixListener,
    guard: SocketGuard,
}

/// Becomes the Patina that serves secrets in `dir` (a private folder, see
/// `instance::socket_dir`). `Err` if another one serves already or the socket cannot be made.
pub fn claim(dir: &Path) -> Result<Server, String> {
    let uid = crate::shellint::effective_uid();
    let meta = fs::symlink_metadata(dir).map_err(|err| format!("{:?}", err.kind()))?;
    if !private_dir(&meta, uid) {
        return Err("the socket folder is not a private folder of this user".to_owned());
    }
    let socket = dir.join(SOCKET_NAME);
    if socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err("the socket path is too long".to_owned());
    }
    let _lock = crate::instance::lock(&dir.join(LOCK_NAME))?;
    match UnixStream::connect(&socket) {
        // Another Patina serves (it sees an empty connection and ignores it).
        Ok(_) => return Err("another Patina serves secrets".to_owned()),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(err) => return Err(format!("the socket cannot be reached ({:?})", err.kind())),
    }
    crate::instance::clear_stale_socket(&socket)?;
    let listener = UnixListener::bind(&socket).map_err(|err| format!("{:?}", err.kind()))?;
    // The folder is private, so nobody else could reach the socket before this.
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
        .map_err(|err| format!("{:?}", err.kind()))?;
    let guard = SocketGuard::new(&socket).map_err(|err| format!("{:?}", err.kind()))?;
    Ok(Server { listener, guard })
}

/// What the server needs from the rest of Patina.
#[derive(Clone)]
pub struct Hooks {
    /// Hands a request to the app; false if nobody takes it.
    pub deliver: Arc<dyn Fn(Incoming) -> bool + Send + Sync>,
    /// Writes a record to the access log.
    pub log: Arc<dyn Fn(Record) + Send + Sync>,
    /// Where `/proc` is (tests: a folder of their own, or `/proc`).
    pub proc_root: PathBuf,
    /// How long a connection waits for the decision.
    pub wait: Duration,
}

impl Server {
    /// Serves on a thread of its own until Patina ends; the guard removes the socket when it
    /// is dropped.
    pub fn serve(self, hooks: Hooks) -> SocketGuard {
        let Server { listener, guard } = self;
        let spawned = std::thread::Builder::new()
            .name("secrets-socket".to_owned())
            .spawn(move || accept_loop(&listener, &hooks));
        if let Err(err) = spawned {
            log::warn!("secrets: no thread for the socket ({:?})", err.kind());
        }
        guard
    }
}

/// Counts a connection while it is served.
struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn accept_loop(listener: &UnixListener, hooks: &Hooks) {
    let uid = crate::shellint::effective_uid();
    let active = Arc::new(AtomicUsize::new(0));
    let mut refused_logged = false;
    let mut busy_logged: Option<Instant> = None;
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // Out of descriptors or the like: no busy loop while it lasts.
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let pid = match peer::admit(peer::peer_cred(&stream), uid) {
            Ok(pid) => pid,
            Err(reason) => {
                if !refused_logged {
                    refused_logged = true;
                    log::warn!("secrets: a connection was refused ({reason:?})");
                }
                continue;
            }
        };
        if active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            let _slot = Slot(active.clone());
            refuse_busy(stream, pid, hooks, &mut busy_logged);
            continue;
        }
        let slot = Slot(active.clone());
        let thread_hooks = hooks.clone();
        let spawned = std::thread::Builder::new()
            .name("secrets-request".to_owned())
            .spawn(move || {
                let _slot = slot;
                serve_one(&stream, pid, &thread_hooks);
            });
        if let Err(err) = spawned {
            log::warn!("secrets: no thread for a request ({:?})", err.kind());
        }
    }
}

/// Too many at once: "busy" without reading the request; logged at most once a second.
fn refuse_busy(stream: UnixStream, pid: u32, hooks: &Hooks, logged: &mut Option<Instant>) {
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    let _ = proto::write_answer(&mut &stream, &Answer::Busy);
    if logged.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
        *logged = Some(Instant::now());
        (hooks.log)(record(Decision::Busy, None, "", pid, &Requester::default()));
    }
}

fn record(
    decision: Decision,
    level: Option<Approval>,
    names: &str,
    pid: u32,
    requester: &Requester,
) -> Record {
    Record {
        time: crate::clock::now_secs(),
        decision,
        level,
        names: names.to_owned(),
        pid,
        exe: requester.exe_label(),
        parent: requester
            .parent
            .as_ref()
            .and_then(|parent| parent.exe.clone())
            .unwrap_or_else(|| "?".to_owned()),
    }
}

/// One connection: read the request, hand it to the app, wait, answer, log.
fn serve_one(stream: &UnixStream, pid: u32, hooks: &Hooks) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let request = match proto::read_request(stream, Instant::now() + READ_WINDOW) {
        Ok(request) => request,
        // A probe (another Patina looking whether this one serves): nothing to log.
        Err(ProtoError::Empty) => return,
        Err(err) => {
            let requester = Requester::read(&hooks.proc_root, pid);
            if !matches!(err, ProtoError::Timeout | ProtoError::Io(_)) {
                let _ = proto::write_answer(&mut &*stream, &Answer::Bad);
            }
            (hooks.log)(record(Decision::Bad, None, "", pid, &requester));
            return;
        }
    };
    let requester = Requester::read(&hooks.proc_root, pid);
    let names = request
        .names
        .iter()
        .map(SecretRef::as_str)
        .collect::<Vec<_>>()
        .join(",");
    let (reply_tx, reply_rx) = mpsc::sync_channel::<Reply>(1);
    let gone = Arc::new(AtomicBool::new(false));
    let delivered = (hooks.deliver)(Incoming {
        names: request.names,
        requester: requester.clone(),
        reply: reply_tx,
        gone: gone.clone(),
    });
    let until = Instant::now() + hooks.wait;
    let reply = loop {
        if !delivered {
            break Reply {
                answer: Answer::Timeout,
                level: None,
            };
        }
        match reply_rx.recv_timeout(POLL_EVERY) {
            Ok(reply) => break reply,
            Err(RecvTimeoutError::Disconnected) => {
                break Reply {
                    answer: Answer::Timeout,
                    level: None,
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        if hung_up(stream) {
            gone.store(true, Ordering::Relaxed);
            (hooks.log)(record(Decision::Cancelled, None, &names, pid, &requester));
            return;
        }
        if Instant::now() >= until {
            gone.store(true, Ordering::Relaxed);
            break Reply {
                answer: Answer::Timeout,
                level: None,
            };
        }
    };
    let sent = proto::write_answer(&mut &*stream, &reply.answer).is_ok();
    let decision = decision(&reply.answer, sent);
    // The values (if any) are wiped when `reply` goes out of scope here.
    drop(reply.answer);
    (hooks.log)(record(decision, reply.level, &names, pid, &requester));
}

/// Whether the requester closed its end or sent more than its request.
fn hung_up(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one valid `pollfd` for the duration of the call; the descriptor is owned by
    // `stream`; a timeout of 0 never blocks.
    let ready = unsafe { libc::poll(&raw mut fd, 1, 0) };
    ready > 0 && fd.revents != 0
}
