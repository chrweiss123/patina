// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's side of the session service (`persist_daemon.rs`): the control connection
//! ([`Link`]) and the "PTY" of a held pane ([`HeldPty`]), a pane connection that the terminal's
//! event loop reads and writes like a PTY (wrapped by `tap::TapPty`).
//!
//! The service sends the shell's output as frames; [`HeldReader`] hands their bytes to the loop.
//! Input goes back as frames from [`HeldWriter`]. When the shell ends, the service sends its exit
//! status as the last frame; a lost connection counts as an end without a status. Either way
//! the loop learns of it through a socket pair registered with the child-event key, as for a
//! local PTY.

use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::tty::ChildEvent;
use polling::{Event as PollEvent, PollMode, Poller};

use crate::persist_proto::{
    self as proto, FromDaemon, Refusal, Role, ShellInfo, SpawnRequest, ToDaemon, Winsize,
    MAX_FRAME, PROTOCOL,
};
use crate::persist_sock::SeqSocket;

/// The poller keys of a held pane, the same as alacritty's for a PTY (`tty::PTY_READ_WRITE_TOKEN`
/// and `tty::PTY_CHILD_EVENT_TOKEN`, which are not public; the exit-code test of `session.rs`
/// fails if they change).
const READ_KEY: usize = 0;
const CHILD_KEY: usize = 1;

/// How long a control request or a release may take.
const REQUEST_WAIT: Duration = Duration::from_secs(1);
/// How long starting a shell may take (the service forks it).
const SPAWN_WAIT: Duration = Duration::from_secs(3);
/// How long a freshly started service gets to listen.
const START_WAIT: Duration = Duration::from_secs(2);

/// The service's socket: `$XDG_RUNTIME_DIR/patina/sessions.sock` (`None` without a private
/// runtime folder or with a path that is too long).
#[cfg_attr(test, allow(dead_code, reason = "tests use sockets of their own"))]
pub fn socket_path() -> Option<PathBuf> {
    let dir = crate::instance::socket_dir(std::env::var_os("XDG_RUNTIME_DIR")).ok()?;
    let path = dir.join(crate::persist_daemon::SOCKET_NAME);
    (path.as_os_str().len() <= crate::persist_sock::MAX_SOCKET_PATH).then_some(path)
}

/// Why the service could not be used.
#[derive(Debug)]
pub enum LinkError {
    Io(io::Error),
    Refused(Refusal),
    /// The service speaks another protocol (another Patina version).
    Version,
    /// The service answered nonsense, or belongs to another user.
    Protocol,
}

impl From<io::Error> for LinkError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl LinkError {
    /// For the log: the kind, never a path or text.
    pub fn kind(&self) -> String {
        match self {
            Self::Io(err) => format!("{:?}", err.kind()),
            Self::Refused(why) => format!("refused: {why:?}"),
            Self::Version => "another version".to_owned(),
            Self::Protocol => "protocol".to_owned(),
        }
    }
}

impl From<LinkError> for io::Error {
    fn from(err: LinkError) -> Self {
        match err {
            LinkError::Io(err) => err,
            other => io::Error::other(other.kind()),
        }
    }
}

fn send(sock: &SeqSocket, msg: &ToDaemon) -> io::Result<()> {
    let frame = proto::encode_to_daemon(msg)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "request too large"))?;
    sock.send(&frame, true)
}

fn receive(sock: &SeqSocket, buf: &mut [u8]) -> Result<FromDaemon, LinkError> {
    let len = sock.recv(buf, true)?;
    if len == 0 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    proto::decode_from_daemon(&buf[..len]).map_err(|_| LinkError::Protocol)
}

/// Sends `msg` on `sock` and hands its first answer to `answer`.
fn ask<T>(
    sock: &SeqSocket,
    msg: &ToDaemon,
    answer: impl FnOnce(&SeqSocket, FromDaemon, &mut [u8]) -> Result<T, LinkError>,
) -> Result<T, LinkError> {
    send(sock, msg)?;
    let mut buf = vec![0u8; MAX_FRAME];
    let first = receive(sock, &mut buf)?;
    answer(sock, first, &mut buf)
}

/// The answer to `List`.
fn shells(_: &SeqSocket, msg: FromDaemon, _: &mut [u8]) -> Result<Vec<ShellInfo>, LinkError> {
    match msg {
        FromDaemon::Shells(shells) => Ok(shells),
        _ => Err(LinkError::Protocol),
    }
}

/// A connection to the service, greeted: the service runs as this user and speaks our protocol.
fn open(path: &Path, role: Role, wait: Duration) -> Result<(SeqSocket, u32), LinkError> {
    let sock = SeqSocket::connect(path)?;
    sock.set_timeouts(Some(wait), Some(wait))?;
    if sock.peer_cred()?.uid != crate::shellint::effective_uid() {
        return Err(LinkError::Protocol);
    }
    send(
        &sock,
        &ToDaemon::Hello {
            version: PROTOCOL,
            role,
        },
    )?;
    let mut buf = [0u8; 64];
    match receive(&sock, &mut buf)? {
        FromDaemon::Welcome { version, pid } if version == PROTOCOL => Ok((sock, pid)),
        FromDaemon::Welcome { .. } | FromDaemon::Refused(Refusal::Version) => {
            Err(LinkError::Version)
        }
        FromDaemon::Refused(why) => Err(LinkError::Refused(why)),
        _ => Err(LinkError::Protocol),
    }
}

/// The window's control connection to the service.
pub struct Link {
    /// `None` after a failed exchange: the next one connects again.
    sock: Mutex<Option<SeqSocket>>,
    path: PathBuf,
}

impl Link {
    /// Connects to a running service (never starts one).
    pub fn connect(path: &Path) -> Result<Link, LinkError> {
        let (sock, _) = open(path, Role::Control, REQUEST_WAIT)?;
        Ok(Link {
            sock: Mutex::new(Some(sock)),
            path: path.to_owned(),
        })
    }

    /// Connects, and starts the service first if none runs.
    pub fn connect_or_start(path: &Path) -> Result<Link, LinkError> {
        match Self::connect(path) {
            Err(LinkError::Io(err))
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            other => return other,
        }
        start_daemon()?;
        let until = Instant::now() + START_WAIT;
        loop {
            match Self::connect(path) {
                Err(LinkError::Io(_)) if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => return other,
            }
        }
    }

    /// Runs `exchange` on the control connection (made again if the last exchange failed). A
    /// failure (a timeout, an answer to something else) drops the connection: an answer that
    /// comes late is never read as the answer to a later request.
    fn talk<T>(&self, exchange: impl FnOnce(&SeqSocket) -> Result<T, LinkError>) -> io::Result<T> {
        let mut slot = self.sock.lock().unwrap_or_else(|p| p.into_inner());
        let sock = match slot.take() {
            Some(sock) => sock,
            None => open(&self.path, Role::Control, REQUEST_WAIT)?.0,
        };
        let result = exchange(&sock);
        if result.is_ok() {
            *slot = Some(sock);
        }
        Ok(result?)
    }

    fn request<T>(
        &self,
        msg: &ToDaemon,
        answer: impl FnOnce(&SeqSocket, FromDaemon, &mut [u8]) -> Result<T, LinkError>,
    ) -> io::Result<T> {
        self.talk(|sock| ask(sock, msg, answer))
    }

    /// The kept shells.
    pub fn list(&self) -> io::Result<Vec<ShellInfo>> {
        self.request(&ToDaemon::List, shells)
    }

    /// Keeps `json` as the layout (in the service's memory only). Returns once the service has
    /// taken it: a request on another connection (the next window's, a moment later) could
    /// otherwise be answered before the service has read this one.
    pub fn set_layout(&self, json: &[u8]) -> io::Result<()> {
        if json.len() > proto::MAX_LAYOUT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "layout too large",
            ));
        }
        self.talk(|sock| {
            for (more, chunk) in proto::layout_chunks(json) {
                send(
                    sock,
                    &ToDaemon::SetLayout {
                        more,
                        chunk: chunk.to_vec(),
                    },
                )?;
            }
            // The service answers the requests of one connection in order: when this one is
            // answered, the layout is in place.
            ask(sock, &ToDaemon::List, shells).map(drop)
        })
    }

    /// The layout kept last (`None`: none).
    pub fn layout(&self) -> io::Result<Option<Vec<u8>>> {
        self.request(&ToDaemon::GetLayout, |sock, mut msg, buf| {
            let mut assembler = proto::LayoutAssembler::default();
            loop {
                let FromDaemon::Layout { more, chunk } = msg else {
                    return Err(LinkError::Protocol);
                };
                if let Some(layout) = assembler
                    .push(more, &chunk)
                    .map_err(|_| LinkError::Protocol)?
                {
                    return Ok((!layout.is_empty()).then_some(layout));
                }
                msg = receive(sock, buf)?;
            }
        })
    }

    /// Ends the kept shell `id` (one that ended already is no error).
    pub fn kill_shell(&self, id: u64) -> io::Result<()> {
        self.talk(|sock| Ok(send(sock, &ToDaemon::KillShell { id })?))
    }

    /// Starts a program in a new PTY of the service.
    pub fn spawn(&self, req: &SpawnRequest) -> Result<HeldConn, LinkError> {
        let (sock, _) = open(&self.path, Role::Pane, SPAWN_WAIT)?;
        send(&sock, &ToDaemon::Spawn(req.clone()))?;
        ready(sock, &self.path, false)
    }

    /// Attaches to a kept shell; its kept output comes first.
    pub fn attach(&self, id: u64, size: Winsize) -> Result<HeldConn, LinkError> {
        let (sock, _) = open(&self.path, Role::Pane, SPAWN_WAIT)?;
        send(&sock, &ToDaemon::Attach { id, size })?;
        ready(sock, &self.path, true)
    }
}

/// Ends the shell `id` through a control connection of its own: for a pane whose connection
/// could not take its `Kill` (full, as with a program that reads no input).
fn kill_through_control(path: &Path, id: u64) {
    let sent = open(path, Role::Control, REQUEST_WAIT)
        .map_err(io::Error::from)
        .and_then(|(sock, _)| send(&sock, &ToDaemon::KillShell { id }));
    if let Err(err) = sent {
        log::warn!(
            "session service: a shell could not be ended ({:?})",
            err.kind()
        );
    }
}

/// Sends a pane's last word; a `Kill` that does not fit goes through a control connection.
fn release_through(sock: &SeqSocket, path: &Path, id: u64, how: Release) {
    let msg = match how {
        Release::Detach => ToDaemon::Detach,
        Release::Kill => ToDaemon::Kill,
    };
    let full = send(sock, &msg).is_err_and(|err| {
        matches!(
            err.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        )
    });
    if full && how == Release::Kill {
        kill_through_control(path, id);
    }
}

fn ready(sock: SeqSocket, path: &Path, replay: bool) -> Result<HeldConn, LinkError> {
    let mut buf = [0u8; 64];
    let (len, fd) = sock.recv_with_fd(&mut buf, true)?;
    if len == 0 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    match proto::decode_from_daemon(&buf[..len]) {
        Ok(FromDaemon::Ready { id, pid }) => {
            // From now on the event loop reads without waiting; releases wait a little.
            sock.set_timeouts(None, Some(REQUEST_WAIT))?;
            Ok(HeldConn {
                id,
                pid,
                master: fd.map(std::fs::File::from),
                sock,
                path: path.to_owned(),
                replay,
            })
        }
        Ok(FromDaemon::Refused(why)) => Err(LinkError::Refused(why)),
        _ => Err(LinkError::Protocol),
    }
}

/// Starts the service: this very program (the AppImage file when running as an AppImage, whose
/// mount goes away with the window), in a session of its own, without input or output.
#[cfg(any(test, fuzzing))]
fn start_daemon() -> io::Result<()> {
    // Tests run an in-process service; the test binary is no Patina to start.
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(not(any(test, fuzzing)))]
fn start_daemon() -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let program =
        crate::updater::running_appimage().unwrap_or_else(|| PathBuf::from("/proc/self/exe"));
    let mut command = std::process::Command::new(program);
    command
        .arg(crate::persist_daemon::ARG)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Its shells never inherit the ICED_BACKEND this start set for itself (see `render_mode`).
    if let Some(name) = crate::render_mode::service_unset() {
        command.env_remove(name);
    }
    // SAFETY: `setsid` is async-signal-safe and touches no memory of this process.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = crate::subprocess::retry_busy(|| command.spawn())?;
    // The service runs on after the window; this only collects its exit status.
    std::thread::Builder::new()
        .name("sessions-reaper".to_owned())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(())
}

/// A pane connection with its shell running.
pub struct HeldConn {
    pub id: u64,
    pub pid: u32,
    /// A copy of the PTY's master side, only to read its modes (`Session::echo_hidden`).
    pub master: Option<std::fs::File>,
    sock: SeqSocket,
    /// The service's socket (for a `Kill` the connection cannot take).
    path: PathBuf,
    /// The kept output is replayed first (an attach).
    pub replay: bool,
}

/// How a held shell is let go when the window ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    /// It keeps running in the service.
    Detach,
    /// It ends.
    Kill,
}

/// Lets go of a held shell; only the first release (or drop of the pane) counts.
pub struct HeldHandle {
    id: u64,
    sock: Arc<SeqSocket>,
    path: PathBuf,
    done: Arc<AtomicBool>,
}

impl HeldHandle {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn release(&self, how: Release) {
        if self.done.swap(true, Ordering::AcqRel) {
            return;
        }
        release_through(&self.sock, &self.path, self.id, how);
    }
}

/// What the reader, the writer and the loop's child events share.
struct HeldState {
    /// How the shell ended (`Some(None)`: unknown, the connection was lost).
    exit: Mutex<Option<Option<ExitStatus>>>,
    /// One byte here makes the child-event key readable.
    child_tx: UnixStream,
    /// A release was sent, or the shell ended: dropping sends nothing more.
    done: Arc<AtomicBool>,
    /// The replay of kept output is being parsed (see `session::Listener`).
    replaying: Arc<AtomicBool>,
    replay_end_seen: AtomicBool,
}

impl HeldState {
    fn ended(&self, status: Option<ExitStatus>) {
        let mut exit = self.exit.lock().unwrap_or_else(|p| p.into_inner());
        if exit.is_none() {
            *exit = Some(status);
            self.done.store(true, Ordering::Release);
            let _ = (&self.child_tx).write(&[1]);
        }
    }

    fn has_ended(&self) -> bool {
        self.exit
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
    }
}

/// The "PTY" of a held pane for the terminal's event loop.
pub struct HeldPty {
    sock: Arc<SeqSocket>,
    /// The shell's id and the service's socket (see [`release_through`]).
    id: u64,
    path: PathBuf,
    /// A second descriptor of `sock`, polled for its hang-up only (as the child event): the loop
    /// does not read a socket that hung up, so a service that went away is noticed here.
    hup: OwnedFd,
    child_rx: UnixStream,
    state: Arc<HeldState>,
    reader: Option<HeldReader>,
}

impl HeldPty {
    /// The pane connection as a PTY; `replaying` is set while the kept output is replayed.
    pub fn new(conn: HeldConn, replaying: Arc<AtomicBool>) -> io::Result<(HeldPty, HeldHandle)> {
        let (child_tx, child_rx) = UnixStream::pair()?;
        child_tx.set_nonblocking(true)?;
        child_rx.set_nonblocking(true)?;
        replaying.store(conn.replay, Ordering::Release);
        let done = Arc::new(AtomicBool::new(false));
        let state = Arc::new(HeldState {
            exit: Mutex::new(None),
            child_tx,
            done: done.clone(),
            replaying,
            replay_end_seen: AtomicBool::new(false),
        });
        let sock = Arc::new(conn.sock);
        let hup = sock.as_fd().try_clone_to_owned()?;
        let pty = HeldPty {
            sock: sock.clone(),
            id: conn.id,
            path: conn.path.clone(),
            hup,
            child_rx,
            state: state.clone(),
            reader: Some(HeldReader {
                sock: sock.clone(),
                buf: vec![0u8; MAX_FRAME].into_boxed_slice(),
                pending: 0..0,
                full: 0,
                state,
            }),
        };
        let handle = HeldHandle {
            id: conn.id,
            sock,
            path: conn.path,
            done,
        };
        Ok((pty, handle))
    }

    /// The reader, once (`TapPty` keeps it in its `TapReader`).
    pub fn take_reader(&mut self) -> Option<HeldReader> {
        self.reader.take()
    }

    /// A writer for the pane's input.
    pub fn writer(&self) -> HeldWriter {
        HeldWriter {
            sock: self.sock.clone(),
            state: self.state.clone(),
        }
    }

    /// The socket the loop polls for output.
    pub fn read_fd(&self) -> BorrowedFd<'_> {
        self.sock.as_fd()
    }

    /// # Safety
    ///
    /// The sources must outlive their registration (see `EventedReadWrite::register`).
    pub unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        mut interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        interest.key = READ_KEY;
        // SAFETY: the caller keeps the sources registered only while they live.
        unsafe {
            poll.add_with_mode(&*self.sock, interest, mode)?;
            poll.add_with_mode(
                &self.child_rx,
                PollEvent::readable(CHILD_KEY),
                PollMode::Level,
            )?;
            // No interest: only the hang-up (always reported) wakes the loop.
            poll.add_with_mode(&self.hup, PollEvent::none(CHILD_KEY), PollMode::Level)
        }
    }

    pub fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        mut interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        interest.key = READ_KEY;
        poll.modify_with_mode(&*self.sock, interest, mode)
    }

    pub fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        let _ = poll.delete(&self.child_rx);
        let _ = poll.delete(&self.hup);
        poll.delete(&*self.sock)
    }

    /// The shell's end, once it is known.
    pub fn next_child_event(&mut self) -> Option<ChildEvent> {
        let mut byte = [0u8; 1];
        if !matches!((&self.child_rx).read(&mut byte), Ok(1)) {
            if self.state.has_ended() || !self.sock.hung_up() {
                return None;
            }
            // The service closed the connection: what is left is read for the exit only.
            let status = self.exit_after_hang_up();
            self.state.ended(status);
            let _ = (&self.child_rx).read(&mut byte);
            return Some(ChildEvent::Exited(status));
        }
        let exit = *self.state.exit.lock().unwrap_or_else(|p| p.into_inner());
        exit.map(ChildEvent::Exited)
    }

    /// The exit status among the frames left on a connection that hung up, if it is there.
    fn exit_after_hang_up(&self) -> Option<ExitStatus> {
        let mut buf = vec![0u8; MAX_FRAME];
        for _ in 0..1024 {
            match self.sock.recv(&mut buf, false) {
                Ok(len) if len > 0 => {
                    if let Ok(FromDaemon::Exit { status }) = proto::decode_from_daemon(&buf[..len])
                    {
                        return status.map(ExitStatus::from_raw);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::ConnectionReset => {}
                _ => return None,
            }
        }
        None
    }

    /// Tells the service the new size.
    pub fn resize(&mut self, size: WindowSize) {
        if self.state.has_ended() {
            return;
        }
        let size = Winsize {
            cols: size.num_cols.max(1),
            rows: size.num_lines.max(1),
            cell_w: size.cell_width,
            cell_h: size.cell_height,
        };
        let _ = send(&self.sock, &ToDaemon::Resize(size));
    }
}

impl Drop for HeldPty {
    fn drop(&mut self) {
        // A pane that closes ends its shell, unless it was let go before.
        if !self.state.done.swap(true, Ordering::AcqRel) {
            release_through(&self.sock, &self.path, self.id, Release::Kill);
        }
    }
}

/// The shell's output for the event loop.
pub struct HeldReader {
    sock: Arc<SeqSocket>,
    buf: Box<[u8]>,
    /// Bytes of the last frame not handed out yet.
    pending: std::ops::Range<usize>,
    /// The largest buffer the loop offered: a buffer this large means it parsed everything.
    full: usize,
    state: Arc<HeldState>,
}

impl HeldReader {
    fn lost(&self) -> io::Error {
        self.state.ended(None);
        // The loop goes on after EIO and then sees the child event.
        io::Error::from_raw_os_error(libc::EIO)
    }
}

impl Read for HeldReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.full = self.full.max(out.len());
        if self.state.replay_end_seen.load(Ordering::Acquire)
            && self.state.replaying.load(Ordering::Acquire)
        {
            if out.len() < self.full {
                // The replay's last bytes are not parsed yet: nothing live before they are.
                std::thread::yield_now();
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.state.replaying.store(false, Ordering::Release);
        }
        loop {
            if !self.pending.is_empty() {
                let len = self.pending.len().min(out.len());
                let start = self.pending.start;
                out[..len].copy_from_slice(&self.buf[start..start + len]);
                self.pending.start += len;
                return Ok(len);
            }
            if self.state.has_ended() {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let len = match self.sock.recv(&mut self.buf, false) {
                Ok(0) => return Err(self.lost()),
                Ok(len) => len,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Err(err),
                // The service closed its end with input unread: the kernel reports that first,
                // the frames before it (the last output, the exit) are still to be read.
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    continue
                }
                Err(_) => return Err(self.lost()),
            };
            if proto::output_payload(&self.buf[..len]).is_some() {
                self.pending = proto::HEADER..len;
                continue;
            }
            match proto::decode_from_daemon(&self.buf[..len]) {
                Ok(FromDaemon::ReplayEnd) => {
                    self.state.replay_end_seen.store(true, Ordering::Release);
                    // The pass ends here, so the replay is parsed before anything live is read.
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(FromDaemon::Exit { status }) => {
                    self.state.ended(status.map(ExitStatus::from_raw));
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                // Taken by another window, or nonsense: the pane ends.
                _ => return Err(self.lost()),
            }
        }
    }
}

/// The pane's input for the event loop.
pub struct HeldWriter {
    sock: Arc<SeqSocket>,
    state: Arc<HeldState>,
}

impl Write for HeldWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let chunk = &buf[..buf.len().min(proto::MAX_PAYLOAD)];
        if self.state.has_ended() {
            return Ok(chunk.len());
        }
        let frame = proto::encode_to_daemon(&ToDaemon::Input(chunk.to_vec()))
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        match self.sock.send(&frame, false) {
            Ok(()) => Ok(chunk.len()),
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Err(err)
            }
            Err(_) => {
                // The connection is gone; the reader reports the end.
                self.state.ended(None);
                Ok(chunk.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn alive(pid: u32) -> bool {
        // A zombie still answers kill(0): look at its state too.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next());
        !stat.is_empty() && state != Some("Z")
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(Instant::now() < end, "timed out: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// A reply that comes after the request gave up is never read as the answer to a later
    /// request: the link is dropped on the timeout and the next request connects again.
    #[test]
    fn a_late_reply_is_never_the_answer_to_the_next_request() {
        let tmp = crate::test_dir::TempDir::new();
        let path = tmp.0.join("s");
        let listener = SeqSocket::listen(&path).unwrap();
        // A service that answers the first list late; each list says its number as the id.
        std::thread::spawn(move || {
            let mut asked = 0u64;
            while let Ok(conn) = listener.accept() {
                let mut buf = vec![0u8; MAX_FRAME];
                let welcome = FromDaemon::Welcome {
                    version: PROTOCOL,
                    pid: 1,
                };
                while let Ok(len) = conn.recv(&mut buf, true) {
                    if len == 0 {
                        break;
                    }
                    let answer = match proto::decode_to_daemon(&buf[..len]) {
                        Ok(ToDaemon::Hello { .. }) => welcome.clone(),
                        Ok(ToDaemon::List) => {
                            asked += 1;
                            if asked == 1 {
                                std::thread::sleep(REQUEST_WAIT + Duration::from_millis(500));
                            }
                            FromDaemon::Shells(vec![ShellInfo {
                                id: asked,
                                pid: 1,
                                size: Winsize {
                                    cols: 80,
                                    rows: 24,
                                    cell_w: 8,
                                    cell_h: 16,
                                },
                                created: 0,
                                attached: false,
                            }])
                        }
                        _ => continue,
                    };
                    let frame = proto::encode_from_daemon(&answer).unwrap();
                    if conn.send(&frame, true).is_err() {
                        break;
                    }
                }
            }
        });
        let link = Link::connect(&path).unwrap();
        assert!(link.list().is_err(), "the first answer is late");
        // The late answer has arrived by now.
        std::thread::sleep(Duration::from_millis(800));
        let ids: Vec<u64> = link.list().unwrap().iter().map(|shell| shell.id).collect();
        assert_eq!(ids, [2], "the answer to this request, not the late one");
    }

    #[test]
    fn a_kill_that_does_not_fit_goes_through_a_control_connection() {
        let (_tmp, _service, socket) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&socket).unwrap();
        // A program that reads no input (a stalled ssh).
        let conn = link
            .spawn(&SpawnRequest {
                program: Some(crate::test_env::sh()),
                args: vec![
                    "-c".to_owned(),
                    "stty raw -echo; echo ready; exec sleep 600".to_owned(),
                ],
                cwd: Some("/".to_owned()),
                env: Vec::new(),
                size: Winsize {
                    cols: 80,
                    rows: 24,
                    cell_w: 8,
                    cell_h: 16,
                },
            })
            .unwrap();
        let (id, pid) = (conn.id, conn.pid);
        let (mut pty, _handle) = HeldPty::new(conn, Arc::new(AtomicBool::new(false))).unwrap();
        let mut reader = pty.take_reader().unwrap();
        let mut text = String::new();
        let mut buf = [0u8; 4096];
        eventually("the program is ready", || {
            if let Ok(len) = reader.read(&mut buf) {
                text += &String::from_utf8_lossy(&buf[..len]);
            }
            text.contains("ready")
        });
        // Pasted text piles up until the connection takes no more.
        let mut writer = pty.writer();
        let chunk = vec![b'x'; proto::MAX_PAYLOAD];
        let until = Instant::now() + Duration::from_secs(30);
        let mut full_since: Option<Instant> = None;
        loop {
            match writer.write(&chunk) {
                Ok(_) => full_since = None,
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
        // The pane closes: its `Kill` does not fit, the shell ends all the same.
        drop(writer);
        drop(reader);
        drop(pty);
        eventually("the shell ends", || !alive(pid));
        eventually("the service lets it go", || {
            !link.list().unwrap().iter().any(|shell| shell.id == id)
        });
    }
}
