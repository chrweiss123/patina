// SPDX-License-Identifier: GPL-3.0-or-later
//! One Patina per user and display. The first Patina listens on a socket in the user's runtime
//! folder; a second start hands its request ("open a window", "show or hide the dropdown") to
//! it and ends.
//!
//! The socket lives in `$XDG_RUNTIME_DIR/patina/` only (no fallback to /tmp): the runtime
//! folder must be a real folder of this user that nobody else may enter, the `patina` folder
//! in it is 0700 and the socket 0600, and both ends check that the other one runs as the same
//! user (`SO_PEERCRED`). A request is a few lines of text that can only name one of the two
//! commands, a start folder and an activation token: never a program, arguments or
//! variables. Whatever does not fit makes Patina run on its own, as before.
//!
//! The format (UTF-8, `\n` only, at most `MAX_LINES` lines, ended by an empty line):
//!
//! ```text
//! patina 1
//! open-window            (or: toggle-dropdown)
//! cwd /an/absolute/path  (optional)
//! token <activation>     (optional)
//!
//! ```
//!
//! The answer is `ok` or `error`, one line.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc::{self, UnboundedReceiver};
use iced::futures::stream::{self, Stream, StreamExt};

/// The longest request read.
pub const MAX_REQUEST_BYTES: usize = 4096;
/// The most lines of a request, without the empty line at its end.
const MAX_LINES: usize = 8;
/// The first line of every request (the version of the format).
const MAGIC: &str = "patina 1";
/// `sun_path` holds 108 bytes, the last one the terminating zero.
const MAX_SOCKET_PATH: usize = 107;
/// A longer display name is replaced by a hash of it.
const MAX_DISPLAY_CHARS: usize = 32;
/// How long a start waits for another start that is deciding at the same time.
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_RETRY: Duration = Duration::from_millis(20);
/// How long a second start waits for the running Patina's answer.
const CLIENT_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the running Patina waits for a request once a start has connected.
const SERVER_TIMEOUT: Duration = Duration::from_secs(1);

/// What a request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// A new window (a second `patina`).
    OpenWindow,
    /// Show or hide the dropdown window (`patina --toggle`).
    ToggleDropdown,
}

impl Command {
    fn id(self) -> &'static str {
        match self {
            Command::OpenWindow => "open-window",
            Command::ToggleDropdown => "toggle-dropdown",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Command::OpenWindow, Command::ToggleDropdown]
            .into_iter()
            .find(|command| command.id() == id)
    }
}

/// A request from a second start of Patina.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub command: Command,
    /// Where the new window's shell starts (the folder the second start ran in).
    pub cwd: Option<PathBuf>,
    /// The launcher's activation token: lets the window take the focus on Wayland.
    pub token: Option<String>,
}

impl Request {
    pub fn new(command: Command) -> Self {
        Self {
            command,
            cwd: None,
            token: None,
        }
    }
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    TooLong,
    NotText,
    /// The empty line at the end is missing, or something follows it.
    Unterminated,
    TooManyLines,
    /// The first line is not `patina 1` (another version of the format).
    Version,
    UnknownCommand,
    UnknownKey,
    Duplicate,
    BadValue,
}

/// Reads a request; anything that is not exactly the format above is refused.
pub fn parse_request(data: &[u8]) -> Result<Request, ParseError> {
    if data.len() > MAX_REQUEST_BYTES {
        return Err(ParseError::TooLong);
    }
    let text = std::str::from_utf8(data).map_err(|_| ParseError::NotText)?;
    let body = text.strip_suffix("\n\n").ok_or(ParseError::Unterminated)?;
    let lines: Vec<&str> = body.split('\n').collect();
    if lines.len() > MAX_LINES {
        return Err(ParseError::TooManyLines);
    }
    // An empty line inside ends the request early: something follows it.
    if lines.iter().any(|line| line.is_empty()) {
        return Err(ParseError::Unterminated);
    }
    if lines[0] != MAGIC {
        return Err(ParseError::Version);
    }
    let command = lines
        .get(1)
        .and_then(|line| Command::from_id(line))
        .ok_or(ParseError::UnknownCommand)?;
    let mut request = Request::new(command);
    for line in &lines[2..] {
        let (key, value) = line.split_once(' ').ok_or(ParseError::BadValue)?;
        match key {
            "cwd" => {
                if request.cwd.is_some() {
                    return Err(ParseError::Duplicate);
                }
                let cwd = crate::session_state::valid_cwd(value.to_owned())
                    .ok_or(ParseError::BadValue)?;
                request.cwd = Some(PathBuf::from(cwd));
            }
            "token" => {
                if request.token.is_some() {
                    return Err(ParseError::Duplicate);
                }
                if !crate::startup::valid_token(value) {
                    return Err(ParseError::BadValue);
                }
                request.token = Some(value.to_owned());
            }
            _ => return Err(ParseError::UnknownKey),
        }
    }
    Ok(request)
}

/// The request as it is sent; a folder or token that could not be read back is left out.
pub fn encode(request: &Request) -> Vec<u8> {
    let mut out = format!("{MAGIC}\n{}\n", request.command.id());
    let cwd = request
        .cwd
        .as_deref()
        .and_then(Path::to_str)
        .and_then(|cwd| crate::session_state::valid_cwd(cwd.to_owned()));
    if let Some(cwd) = cwd {
        out.push_str(&format!("cwd {cwd}\n"));
    }
    if let Some(token) = request
        .token
        .as_deref()
        .filter(|token| crate::startup::valid_token(token))
    {
        out.push_str(&format!("token {token}\n"));
    }
    out.push('\n');
    out.into_bytes()
}

// ---------------------------------------------------------------------------
// Command line
// ---------------------------------------------------------------------------

/// What the command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cli {
    Run {
        /// `--toggle`: show or hide the dropdown window.
        toggle: bool,
        /// `--new-instance`: a Patina of its own, not a window of the running one.
        new_instance: bool,
        /// `--no-plugins`: safe mode, no plugin is loaded (also a Patina of its own, so it
        /// takes effect while another one runs).
        no_plugins: bool,
        /// Arguments that mean nothing to Patina (warned about, then left alone).
        unknown: Vec<String>,
    },
    Version,
    Help,
    /// `--check-policy [file]`: check the system policy (or a draft of one) and print what
    /// applies (no window).
    CheckPolicy(Option<std::path::PathBuf>),
    /// `--check-config`: read the user's files as a start does and print the notices (no
    /// window, nothing written).
    CheckConfig,
    /// `--first-start`: rename the folders of an earlier version now, as the first start of 3.0
    /// does (no window).
    FirstStart,
    /// `--plugin-tool <command> ...`: pack, sign, index or verify plugins and repositories
    /// (every argument after it belongs to the tool; no window).
    PluginTool(Vec<OsString>),
}

/// The help of `patina --help`.
pub const USAGE: &str = concat!(
    "Usage: patina [--toggle] [--new-instance] [--no-plugins]\n",
    "       patina --check-policy [file]\n",
    "       patina --check-config\n",
    "       patina --first-start\n",
    "       patina --plugin-tool <keygen|fingerprint|pack|sign|index|verify> ... (see patina --plugin-tool --help)\n",
    "       patina secret get NAME\n",
    "       patina run --env VAR=secret:NAME [--env ...] -- PROGRAM [ARGS...]\n",
    "\n",
    "  (no option)            open a window (in the running Patina, if there is one)\n",
    "  --toggle               show or hide the dropdown window\n",
    "  --new-instance         start a Patina of its own instead\n",
    "  --no-plugins           start a Patina of its own without plugins (safe mode)\n",
    "  --check-policy [file]  check the system policy (or a draft file) and print what applies\n",
    "  --check-config         read your settings, lists and plugins and print any problem\n",
    "  --first-start          rename the folders of an earlier Patina (see the manual, \"Upgrading to 3.0\")\n",
    "  --plugin-tool          make keys, pack and sign plugins, build and check plugin repositories\n",
    "  secret get NAME        print a secret of the running Patina (see patina secret --help)\n",
    "  run ... -- PROGRAM     start PROGRAM with secrets in its environment (see patina run --help)\n",
    "  --version, -V          print the version\n",
    "  --help, -h             print this help\n",
);

pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Cli {
    let mut toggle = false;
    let mut new_instance = false;
    let mut no_plugins = false;
    let mut unknown = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--version" | "-V") => return Cli::Version,
            Some("--help" | "-h") => return Cli::Help,
            Some("--check-policy") => return Cli::CheckPolicy(args.next().map(Into::into)),
            Some("--check-config") => return Cli::CheckConfig,
            Some("--first-start") => return Cli::FirstStart,
            Some("--plugin-tool") => return Cli::PluginTool(args.collect()),
            Some("--toggle") => toggle = true,
            Some("--new-instance") => new_instance = true,
            Some("--no-plugins") => no_plugins = true,
            _ => unknown.push(crate::cleantext::one_line(&arg.to_string_lossy())),
        }
    }
    Cli::Run {
        toggle,
        new_instance,
        no_plugins,
        unknown,
    }
}

/// The request of this start: its command, the folder it runs in and the launcher's token.
pub fn request_from_env(command: Command) -> Request {
    Request {
        command,
        cwd: std::env::current_dir().ok().filter(|cwd| cwd.is_absolute()),
        token: std::env::var(crate::startup::TOKEN_ENV)
            .ok()
            .filter(|token| crate::startup::valid_token(token)),
    }
}

// ---------------------------------------------------------------------------
// The socket
// ---------------------------------------------------------------------------

/// Whether this start goes through the instance socket (`start`): it hands its request to a
/// running Patina, or becomes the one that serves the socket. `--new-instance` never does. With
/// "One Patina for all windows" (`single_instance`) every start does; without it only
/// `--toggle`: the dropdown window belongs to one Patina, and the next `--toggle` has to reach
/// that one to hide it (plain starts still get a Patina of their own).
pub fn uses_socket(toggle: bool, new_instance: bool, single_instance: bool) -> bool {
    !new_instance && (toggle || single_instance)
}

/// What this start is.
pub enum Role {
    /// The first Patina: it listens for the requests of later starts.
    Primary(Server),
    /// The running Patina took the request; this start ends.
    Forwarded,
    /// On its own, as without single instance (the reason is logged).
    Standalone(String),
}

/// The name of the socket of this display: one Patina per session, also when X11 and Wayland
/// sessions (or a nested compositor) of the same user run at the same time.
pub fn instance_name(wayland: Option<&OsStr>, x11: Option<&OsStr>) -> String {
    let wayland = wayland.filter(|display| !display.is_empty());
    let x11 = x11.filter(|display| !display.is_empty());
    let (kind, display) = match (wayland, x11) {
        (Some(display), _) => ("wayland", display),
        (None, Some(display)) => ("x11", display),
        (None, None) => return "instance".to_owned(),
    };
    let text = display.to_string_lossy();
    let cleaned: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = if cleaned.chars().count() > MAX_DISPLAY_CHARS {
        format!("{:016x}", fnv1a(display.as_bytes()))
    } else {
        cleaned
    };
    format!("instance-{kind}-{cleaned}")
}

/// FNV-1a: a short, stable name for a long display name (not a security measure).
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The folder of the socket: `patina` in the runtime folder `runtime` (`$XDG_RUNTIME_DIR`),
/// created 0700 if needed. Refused if the runtime folder is not set, not absolute, a link,
/// another user's or open to others, and if `patina` in it is not a folder of ours.
pub fn socket_dir(runtime: Option<OsString>) -> Result<PathBuf, String> {
    let runtime = crate::envpath::absolute(runtime)
        .ok_or_else(|| "XDG_RUNTIME_DIR is not set or not absolute".to_owned())?;
    let uid = crate::shellint::effective_uid();
    let meta = fs::symlink_metadata(&runtime)
        .map_err(|err| format!("the runtime folder cannot be read ({:?})", err.kind()))?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err("the runtime folder is not a private folder of this user".to_owned());
    }
    let dir = runtime.join("patina");
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
        Err(err) => {
            return Err(format!(
                "cannot create {} ({:?})",
                dir.display(),
                err.kind()
            ))
        }
    }
    let meta = fs::symlink_metadata(&dir)
        .map_err(|err| format!("the socket folder cannot be read ({:?})", err.kind()))?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err("the socket folder is not a folder of this user".to_owned());
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
            .map_err(|err| format!("cannot make the socket folder private ({:?})", err.kind()))?;
    }
    Ok(dir)
}

/// Becomes the running Patina of this user and display, or hands the request `command` of
/// this start to the one that runs.
pub fn start(command: Command) -> Role {
    let dir = match socket_dir(std::env::var_os("XDG_RUNTIME_DIR")) {
        Ok(dir) => dir,
        Err(reason) => return Role::Standalone(reason),
    };
    let name = instance_name(
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("DISPLAY").as_deref(),
    );
    claim(&dir, &name, &request_from_env(command))
}

/// Becomes the running Patina of `name` in `dir` (see `socket_dir`), or hands `request` to
/// the one that runs.
pub fn claim(dir: &Path, name: &str, request: &Request) -> Role {
    let socket = dir.join(format!("{name}.sock"));
    if socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Role::Standalone("the socket path is too long".to_owned());
    }
    // Two starts at the same time: the second one waits until the first one listens.
    let _lock = match lock(&dir.join(format!("{name}.lock"))) {
        Ok(lock) => lock,
        Err(reason) => return Role::Standalone(reason),
    };
    match UnixStream::connect(&socket) {
        Ok(stream) => {
            return match forward(stream, request) {
                Ok(()) => Role::Forwarded,
                Err(reason) => Role::Standalone(reason),
            };
        }
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        Err(err) => {
            return Role::Standalone(format!(
                "the running Patina cannot be reached ({:?})",
                err.kind()
            ))
        }
    }
    // Nobody listens: a socket left behind (a crash) is ours to remove; anything else is not.
    if let Err(reason) = clear_stale_socket(&socket) {
        return Role::Standalone(reason);
    }
    match listen(&socket) {
        Ok(server) => Role::Primary(server),
        Err(err) => Role::Standalone(format!("cannot listen on the socket ({:?})", err.kind())),
    }
}

/// Removes a socket left behind at `socket` (by a crash) if it is a socket of this user; nothing
/// there is fine too. Anything else at the path is refused and left alone. Call it only while
/// holding the lock and after a connection attempt found nobody listening.
pub(crate) fn clear_stale_socket(socket: &Path) -> Result<(), String> {
    match fs::symlink_metadata(socket) {
        Ok(meta)
            if meta.file_type().is_socket() && meta.uid() == crate::shellint::effective_uid() =>
        {
            if let Err(err) = fs::remove_file(socket) {
                return Err(format!(
                    "the old socket cannot be removed ({:?})",
                    err.kind()
                ));
            }
        }
        Ok(_) => return Err("something else is at the socket path".to_owned()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("the socket path cannot be read ({:?})", err.kind())),
    }
    Ok(())
}

/// An exclusive lock on `path` (a file of ours, never through a link), waiting a little for
/// another start that holds it.
pub(crate) fn lock(path: &Path) -> Result<fs::File, String> {
    use std::os::fd::AsRawFd;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|err| format!("the lock file cannot be opened ({:?})", err.kind()))?;
    let until = Instant::now() + LOCK_WAIT;
    loop {
        // SAFETY: `flock` on a file descriptor that `file` owns and keeps open for the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EWOULDBLOCK) || Instant::now() >= until {
            return Err(format!("the lock file cannot be locked ({:?})", err.kind()));
        }
        std::thread::sleep(LOCK_RETRY);
    }
}

fn listen(socket: &Path) -> io::Result<Server> {
    let listener = UnixListener::bind(socket)?;
    fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
    Ok(Server {
        listener,
        guard: SocketGuard::new(socket)?,
    })
}

/// Sends `request` to the running Patina and waits for its answer.
fn forward(mut stream: UnixStream, request: &Request) -> Result<(), String> {
    let failed = |what: &str, err: io::Error| format!("{what} ({:?})", err.kind());
    stream
        .set_read_timeout(Some(CLIENT_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(CLIENT_TIMEOUT)))
        .map_err(|err| failed("socket timeout", err))?;
    if peer_uid(&stream) != Some(crate::shellint::effective_uid()) {
        return Err("the socket belongs to another user".to_owned());
    }
    stream
        .write_all(&encode(request))
        .map_err(|err| failed("the request cannot be sent", err))?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut answer = Vec::new();
    stream
        .take(16)
        .read_to_end(&mut answer)
        .map_err(|err| failed("no answer from the running Patina", err))?;
    if answer == b"ok\n" {
        Ok(())
    } else {
        Err("the running Patina refused the request".to_owned())
    }
}

/// The user id of the process at the other end of `stream`.
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for writes of the sizes given; the descriptor is
    // owned by `stream` for the call.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &raw mut len,
        )
    };
    (result == 0 && len as usize == std::mem::size_of::<libc::ucred>()).then_some(cred.uid)
}

/// The socket of the running Patina, until it serves.
pub struct Server {
    listener: UnixListener,
    guard: SocketGuard,
}

/// Removes the socket at the end, unless another Patina has put its own there meanwhile.
pub struct SocketGuard {
    path: PathBuf,
    id: (u64, u64),
}

impl SocketGuard {
    /// A guard for the socket that is at `path` now.
    pub(crate) fn new(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        Ok(Self {
            path: path.to_owned(),
            id: (meta.dev(), meta.ino()),
        })
    }

    /// The socket at the path is still the one this guard was made for.
    pub(crate) fn still_ours(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok_and(|meta| (meta.dev(), meta.ino()) == self.id)
    }
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if self.still_ours() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Server {
    /// Answers requests on a thread of its own and hands each accepted one to `sink`; the
    /// guard removes the socket when it is dropped (at the end of Patina).
    pub fn serve(self, mut sink: impl FnMut(Request) + Send + 'static) -> SocketGuard {
        let Server { listener, guard } = self;
        let uid = crate::shellint::effective_uid();
        let spawned = std::thread::Builder::new()
            .name("instance".to_owned())
            .spawn(move || {
                let mut refused_logged = false;
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    match answer(stream, uid) {
                        // The folder it ran in, if it is still one (it may have gone
                        // meanwhile). Looked at here, not in the app: a `stat` on a dead
                        // network mount can hang, and the app's thread draws every window.
                        Ok(mut request) => {
                            request.cwd = request.cwd.filter(|cwd| cwd.is_dir());
                            sink(request)
                        }
                        Err(reason) if !refused_logged => {
                            refused_logged = true;
                            log::warn!("single instance: a request was refused ({reason})");
                        }
                        Err(_) => {}
                    }
                }
            });
        if let Err(err) = spawned {
            log::warn!(
                "single instance: no thread for the socket ({:?})",
                err.kind()
            );
        }
        guard
    }
}

/// Reads one request from `stream` (bounded in size and time) and answers it.
fn answer(mut stream: UnixStream, uid: u32) -> Result<Request, String> {
    let _ = stream.set_read_timeout(Some(SERVER_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SERVER_TIMEOUT));
    if peer_uid(&stream) != Some(uid) {
        return Err("another user".to_owned());
    }
    let until = Instant::now() + SERVER_TIMEOUT;
    let mut data = Vec::new();
    let mut chunk = [0u8; 512];
    // Up to the empty line that ends a request, the end of the stream, the size limit or the
    // time limit, whichever comes first.
    while !data.ends_with(b"\n\n") && data.len() <= MAX_REQUEST_BYTES && Instant::now() < until {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => data.extend_from_slice(&chunk[..read]),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let request = parse_request(&data);
    let _ = stream.write_all(if request.is_ok() { b"ok\n" } else { b"error\n" });
    request.map_err(|err| format!("{err:?}"))
}

/// The requests the socket thread accepted, until the app takes them (once).
static INBOX: Mutex<Option<UnboundedReceiver<Request>>> = Mutex::new(None);

/// Serves `server` and keeps its requests for `requests`.
pub fn serve_app(server: Server) -> SocketGuard {
    let (tx, rx) = mpsc::unbounded();
    *INBOX.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
    server.serve(move |request| {
        let _ = tx.unbounded_send(request);
    })
}

/// The requests of later starts (nothing without a socket).
pub fn requests() -> impl Stream<Item = Request> {
    match INBOX.lock().unwrap_or_else(|e| e.into_inner()).take() {
        Some(rx) => rx.left_stream(),
        None => stream::pending().right_stream(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dropdown_toggle_uses_the_socket_also_without_single_instance() {
        // (toggle, new_instance, single_instance)
        assert!(uses_socket(false, false, true));
        assert!(uses_socket(true, false, true));
        assert!(
            uses_socket(true, false, false),
            "--toggle reaches the dropdown's Patina"
        );
        assert!(
            !uses_socket(false, false, false),
            "a plain start runs on its own"
        );
        assert!(!uses_socket(true, true, true));
        assert!(!uses_socket(true, true, false));
        assert!(!uses_socket(false, true, true));
    }
    use crate::test_dir::TempDir;

    fn request(text: &str) -> Result<Request, ParseError> {
        parse_request(text.as_bytes())
    }

    #[test]
    fn requests_are_read_strictly() {
        let open = request("patina 1\nopen-window\n\n").unwrap();
        assert_eq!(open, Request::new(Command::OpenWindow));
        let full = request("patina 1\ntoggle-dropdown\ncwd /home/a b\ntoken t-1\n\n").unwrap();
        assert_eq!(full.command, Command::ToggleDropdown);
        assert_eq!(full.cwd.as_deref(), Some(Path::new("/home/a b")));
        assert_eq!(full.token.as_deref(), Some("t-1"));
        for (text, error) in [
            ("patina 1\nopen-window\n", ParseError::Unterminated),
            ("patina 1\nopen-window\n\nmore", ParseError::Unterminated),
            ("patina 1\n\nopen-window\n\n", ParseError::Unterminated),
            ("patina 2\nopen-window\n\n", ParseError::Version),
            ("patina 1\nrun-program\n\n", ParseError::UnknownCommand),
            ("patina 1\n\n", ParseError::UnknownCommand),
            (
                "patina 1\nopen-window\nexec /bin/sh\n\n",
                ParseError::UnknownKey,
            ),
            (
                "patina 1\nopen-window\ncwd relative\n\n",
                ParseError::BadValue,
            ),
            ("patina 1\nopen-window\ncwd\n\n", ParseError::BadValue),
            (
                "patina 1\nopen-window\ncwd /a\ncwd /b\n\n",
                ParseError::Duplicate,
            ),
            (
                "patina 1\nopen-window\ntoken a\rb\n\n",
                ParseError::BadValue,
            ),
            (
                "patina 1\nopen-window\ntoken a\ntoken b\n\n",
                ParseError::Duplicate,
            ),
            ("patina 1\r\nopen-window\r\n\r\n", ParseError::Unterminated),
        ] {
            assert_eq!(request(text), Err(error), "{text:?}");
        }
        let many = format!("patina 1\nopen-window\n{}\n", "cwd /a\n".repeat(7));
        assert_eq!(request(&many), Err(ParseError::TooManyLines));
        assert_eq!(
            parse_request(&vec![b'a'; MAX_REQUEST_BYTES + 1]),
            Err(ParseError::TooLong)
        );
        assert_eq!(
            parse_request(b"patina 1\n\xff\n\n"),
            Err(ParseError::NotText)
        );
    }

    #[test]
    fn an_encoded_request_reads_back_and_bad_values_are_left_out() {
        let full = Request {
            command: Command::ToggleDropdown,
            cwd: Some(PathBuf::from("/tmp/a folder")),
            token: Some("gnome-shell/Patina/1_TIME2".to_owned()),
        };
        assert_eq!(parse_request(&encode(&full)), Ok(full));
        let bad = Request {
            command: Command::OpenWindow,
            cwd: Some(PathBuf::from("/tmp/a\nb")),
            token: Some("x\ny".to_owned()),
        };
        assert_eq!(
            parse_request(&encode(&bad)),
            Ok(Request::new(Command::OpenWindow))
        );
    }

    /// The man page names every option of `patina --help`.
    #[test]
    fn the_man_page_covers_the_help() {
        let man = include_str!("../packaging/patina.1").replace("\\-", "-");
        for option in [
            "--toggle",
            "--new-instance",
            "--no-plugins",
            "--check-policy",
            "--check-config",
            "--first-start",
            "--plugin-tool",
            "secret get",
            "run --env",
            "--version",
            "--help",
        ] {
            assert!(USAGE.contains(option), "{option}: not in the help");
            assert!(man.contains(option), "{option}: not in the man page");
        }
    }

    /// Every subcommand has its man page, and the three completion files know the options and
    /// subcommands of the help (and nothing the help does not have).
    #[test]
    fn the_man_pages_and_completions_follow_the_help() {
        let page = |text: &str| text.replace("\\-", "-");
        let secret = page(include_str!("../packaging/patina-secret.1"));
        let run = page(include_str!("../packaging/patina-run.1"));
        let tool = page(include_str!("../packaging/patina-plugin-tool.1"));
        assert!(secret.contains("patina secret get") && secret.contains("patina-run"));
        assert!(
            run.contains("patina run") && run.contains("--env") && run.contains("patina-secret")
        );
        for command in ["keygen", "fingerprint", "pack", "sign", "index", "verify"] {
            assert!(
                crate::plugin::tool::USAGE.contains(command),
                "{command}: not in the help"
            );
            assert!(tool.contains(command), "{command}: not in its man page");
        }
        // The pages name the exit codes the help names.
        for code in ["64", "126", "127"] {
            assert!(
                crate::modules::secrets::access::cli::USAGE.contains(code),
                "{code}"
            );
            assert!(run.contains(code), "{code}: not in patina-run(1)");
        }
        let all_help = format!("{USAGE}{}", crate::modules::secrets::access::cli::USAGE);
        let all_help = format!("{all_help}{}", crate::plugin::tool::USAGE);
        let words = |text: &str, dashes: &str| -> std::collections::BTreeSet<String> {
            text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .filter(|word| word.starts_with(dashes) && word.len() > dashes.len() + 1)
                .map(str::to_owned)
                .collect()
        };
        let options = words(&all_help, "--");
        let (bash, zsh, fish) = (
            include_str!("../packaging/completions/patina.bash"),
            include_str!("../packaging/completions/_patina"),
            include_str!("../packaging/completions/patina.fish"),
        );
        // fish writes `-l name` for `--name`.
        let fish_long: std::collections::BTreeSet<String> = fish
            .split_whitespace()
            .zip(fish.split_whitespace().skip(1))
            .filter(|(flag, _)| *flag == "-l")
            .map(|(_, name)| format!("--{name}"))
            .collect();
        for (name, file, found) in [
            ("bash", bash, words(bash, "--")),
            ("zsh", zsh, words(zsh, "--")),
            ("fish", fish, fish_long),
        ] {
            for option in &found {
                assert!(
                    options.contains(option),
                    "{name}: {option} is not in the help"
                );
            }
            for option in words(USAGE, "--") {
                if option != "--env" {
                    assert!(
                        found.contains(&option),
                        "{name}: no completion for {option}"
                    );
                }
            }
            for word in [
                "secret",
                "run",
                "get",
                "keygen",
                "fingerprint",
                "pack",
                "sign",
                "index",
                "verify",
            ] {
                assert!(file.contains(word), "{name}: no completion for {word}");
            }
        }
    }

    #[test]
    fn the_help_keeps_its_indentation() {
        let lines: Vec<&str> = USAGE.lines().collect();
        assert!(lines[0].starts_with("Usage: patina"));
        for line in &lines[1..7] {
            assert!(line.starts_with("       patina "), "{line}");
        }
        for line in &lines[8..] {
            assert!(line.starts_with("  "), "{line}");
        }
    }

    #[test]
    fn the_command_line() {
        let args = |list: &[&str]| parse_args(list.iter().map(OsString::from));
        let run = |toggle, new_instance| Cli::Run {
            toggle,
            new_instance,
            no_plugins: false,
            unknown: Vec::new(),
        };
        assert_eq!(args(&[]), run(false, false));
        assert_eq!(args(&["--toggle"]), run(true, false));
        assert_eq!(args(&["--new-instance", "--toggle"]), run(true, true));
        assert_eq!(args(&["--toggle", "-V"]), Cli::Version);
        assert_eq!(args(&["--version"]), Cli::Version);
        assert_eq!(args(&["-h"]), Cli::Help);
        assert_eq!(
            args(&["-e", "top\x1b"]),
            Cli::Run {
                toggle: false,
                new_instance: false,
                no_plugins: false,
                unknown: vec!["-e".to_owned(), "top".to_owned()],
            }
        );
        assert_eq!(
            args(&["--no-plugins"]),
            Cli::Run {
                toggle: false,
                new_instance: false,
                no_plugins: true,
                unknown: Vec::new(),
            }
        );
        // The check of a plugin file moved into the plugin tool (`verify`).
        assert_eq!(
            args(&["--check-plugin"]),
            Cli::Run {
                toggle: false,
                new_instance: false,
                no_plugins: false,
                unknown: vec!["--check-plugin".into()],
            }
        );
        assert_eq!(args(&["--check-policy"]), Cli::CheckPolicy(None));
        assert_eq!(args(&["--toggle", "--check-config", "x"]), Cli::CheckConfig);
        assert_eq!(args(&["--first-start"]), Cli::FirstStart);
        assert_eq!(
            args(&["--toggle", "--check-policy", "draft.toml", "--version"]),
            Cli::CheckPolicy(Some("draft.toml".into()))
        );
        assert_eq!(
            args(&["--plugin-tool", "verify", "repo", "--version"]),
            Cli::PluginTool(vec!["verify".into(), "repo".into(), "--version".into()])
        );
        assert_eq!(args(&["--plugin-tool"]), Cli::PluginTool(Vec::new()));
    }

    #[test]
    fn every_display_has_its_own_name() {
        let name =
            |w: Option<&str>, x: Option<&str>| instance_name(w.map(OsStr::new), x.map(OsStr::new));
        assert_eq!(
            name(Some("wayland-0"), Some(":0")),
            "instance-wayland-wayland-0"
        );
        assert_eq!(name(None, Some(":1")), "instance-x11-_1");
        assert_eq!(name(Some(""), Some(":1")), "instance-x11-_1");
        assert_eq!(name(None, None), "instance");
        assert_eq!(
            name(Some("/run/user/1000/wayland-1"), None),
            "instance-wayland-_run_user_1000_wayland-1"
        );
        let long = name(Some(&"w".repeat(100)), None);
        assert!(long.len() <= "instance-wayland-".len() + 16, "{long}");
        assert_ne!(long, name(Some(&"v".repeat(100)), None));
    }

    #[test]
    fn the_socket_folder_must_be_private_and_ours() {
        use std::os::unix::fs::symlink;
        assert!(socket_dir(None).is_err());
        assert!(socket_dir(Some("relative".into())).is_err());
        let runtime = TempDir::new();
        let dir = socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
        assert_eq!(dir, runtime.join("patina"));
        let mode = fs::symlink_metadata(&dir).unwrap().mode() & 0o777;
        assert_eq!(mode, 0o700);
        // Opened up meanwhile: made private again.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
        assert_eq!(fs::symlink_metadata(&dir).unwrap().mode() & 0o777, 0o700);
        // A runtime folder others may enter, a link as runtime folder, a link as `patina`.
        let open = TempDir::new();
        fs::set_permissions(open.path(), fs::Permissions::from_mode(0o711)).unwrap();
        assert!(socket_dir(Some(open.as_os_str().to_owned())).is_err());
        let links = TempDir::new();
        let link = links.join("runtime");
        symlink(runtime.path(), &link).unwrap();
        assert!(socket_dir(Some(link.into_os_string())).is_err());
        let other = TempDir::new();
        let elsewhere = TempDir::new();
        symlink(elsewhere.path(), other.join("patina")).unwrap();
        assert!(socket_dir(Some(other.as_os_str().to_owned())).is_err());
    }

    #[test]
    fn a_second_start_hands_its_request_to_the_first() {
        let runtime = TempDir::new();
        let dir = socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
        let first = claim(&dir, "test", &Request::new(Command::OpenWindow));
        let Role::Primary(server) = first else {
            panic!("the first start listens");
        };
        let socket = dir.join("test.sock");
        assert_eq!(fs::symlink_metadata(&socket).unwrap().mode() & 0o777, 0o600);
        let (tx, rx) = std::sync::mpsc::channel();
        let guard = server.serve(move |request| {
            let _ = tx.send(request);
        });
        let sent = Request {
            command: Command::ToggleDropdown,
            cwd: Some(PathBuf::from("/")),
            token: None,
        };
        assert!(matches!(claim(&dir, "test", &sent), Role::Forwarded));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(sent));
        // A folder that is gone reaches the app as none (checked on the socket's thread).
        let gone = Request {
            command: Command::OpenWindow,
            cwd: Some(runtime.join("gone")),
            token: None,
        };
        assert!(matches!(claim(&dir, "test", &gone), Role::Forwarded));
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((got.command, got.cwd), (Command::OpenWindow, None));
        // A broken request is answered with an error and never reaches the app.
        let mut raw = UnixStream::connect(&socket).unwrap();
        raw.write_all(b"patina 1\nexec sh\n\n").unwrap();
        let mut reply = String::new();
        raw.read_to_string(&mut reply).unwrap();
        assert_eq!(reply, "error\n");
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
        // At the end the socket goes.
        drop(guard);
        assert!(fs::symlink_metadata(&socket).is_err());
    }

    #[test]
    fn a_socket_left_behind_is_replaced_but_nothing_else_is_touched() {
        let runtime = TempDir::new();
        let dir = socket_dir(Some(runtime.as_os_str().to_owned())).unwrap();
        // A socket nobody listens on (a crashed Patina).
        let socket = dir.join("stale.sock");
        drop(UnixListener::bind(&socket).unwrap());
        let Role::Primary(server) = claim(&dir, "stale", &Request::new(Command::OpenWindow)) else {
            panic!("the stale socket is replaced");
        };
        drop(server);
        // A regular file in its place is never removed.
        let file = dir.join("file.sock");
        fs::write(&file, "keep").unwrap();
        let role = claim(&dir, "file", &Request::new(Command::OpenWindow));
        assert!(matches!(role, Role::Standalone(_)));
        assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
        // The guard leaves a socket alone that is no longer its own.
        let Role::Primary(server) = claim(&dir, "again", &Request::new(Command::OpenWindow)) else {
            panic!("listens");
        };
        let path = dir.join("again.sock");
        let guard = server.serve(|_| {});
        fs::remove_file(&path).unwrap();
        fs::write(&path, "another").unwrap();
        drop(guard);
        assert_eq!(fs::read_to_string(&path).unwrap(), "another");
    }

    #[test]
    fn a_too_long_socket_path_runs_on_its_own() {
        let dir = PathBuf::from(format!("/{}", "d".repeat(MAX_SOCKET_PATH)));
        let role = claim(&dir, "x", &Request::new(Command::OpenWindow));
        assert!(matches!(role, Role::Standalone(_)));
    }

    #[test]
    fn the_peer_of_a_socket_pair_is_this_user() {
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(peer_uid(&a), Some(crate::shellint::effective_uid()));
    }
}
