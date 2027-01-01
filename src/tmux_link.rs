// SPDX-License-Identifier: GPL-3.0-or-later
//! The link to tmux on a host: one ssh process running tmux in control mode, and the
//! threads around it.
//!
//! `Link::start` runs `ssh -T -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15
//! -o ServerAliveCountMax=3 [-l user] -- host REMOTE_COMMAND` (no local shell; the remote
//! command is fixed text without any host data, it only runs a tmux that is already
//! installed). Threads: "tmux-write" sends the queued command lines to ssh's stdin,
//! "tmux-read" parses its stdout (`tmux_cm::Parser`), writes pane output into the panes'
//! sockets and sends `LinkEvent`s to the GUI, "tmux-stderr" keeps the end of ssh's error
//! output for the notice, "tmux-wait" ends a link whose tmux does not answer in time, and
//! "tmux-detach" ends a link whose tmux does not answer a detach in time.
//!
//! A tmux pane is a Patina pane whose PTY is one end of a socket pair (see
//! `Session::virtual_pane`); `PanePort` holds the other end: output is written into it,
//! and what the session's input writes there leaves as `send-keys -H` through the link.
//!
//! The log only names kinds of events ("tmux link ended: lost"), never a host, user,
//! typed bytes or output.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc as futures_mpsc;

use crate::connection::Launch;
use crate::i18n::tr;
use crate::tmux_cm::{self, Command as TmuxCommand, Event, PaneLine};
use crate::tmux_layout;

/// What ssh runs on the host: tmux in control mode, attached to (or creating) the session
/// `patina`; exit code 120 when tmux is not installed. Fixed text: no host data, nothing
/// installed or configured.
pub const REMOTE_COMMAND: &str =
    "sh -c 'command -v tmux >/dev/null 2>&1 || exit 120; exec tmux -u -C new-session -A -s patina'";
/// The exit code of `REMOTE_COMMAND` when the host has no tmux.
pub const EXIT_NO_TMUX: i32 = 120;
/// The tmux session Patina attaches to.
pub const SESSION_NAME: &str = "patina";
/// Most tmux windows shown as tabs.
pub const MAX_WINDOWS: usize = 50;
/// Typed bytes waiting for ssh at most: a pane's input waits while this much is waiting
/// (nothing is ever left out).
pub const MAX_QUEUED_INPUT: usize = 1 << 20;
/// ssh's options for the link, before the host: no PTY, never ask (no password, no host key
/// question), give up connecting after 15 seconds, and end a dead connection within about
/// 45 seconds (as tunnels do). Fixed text, no host data.
const LINK_OPTIONS: [&str; 9] = [
    "-T",
    "-o",
    "BatchMode=yes",
    "-o",
    "ConnectTimeout=15",
    "-o",
    "ServerAliveInterval=15",
    "-o",
    "ServerAliveCountMax=3",
];
/// How long tmux has to answer the version question.
const ANSWER_DEADLINE: Duration = if cfg!(test) {
    // The fakes are shell scripts: on a busy test machine their start alone took over 800 ms.
    Duration::from_secs(5)
} else {
    Duration::from_secs(30)
};
/// How long tmux has to answer a detach before the link is ended (a connection that broke
/// without ssh noticing yet).
const DETACH_DEADLINE: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    Duration::from_secs(5)
};
/// How long the end of a link waits for ssh's error output to close after ssh ended (a
/// process ssh left behind, such as an older OpenSSH's ControlPersist master, may keep it
/// open much longer).
const STDERR_GRACE: Duration = Duration::from_millis(200);
/// Bytes of ssh's error output kept.
const STDERR_KEEP: usize = 4096;
/// Characters of the error line shown in a notice.
const MESSAGE_CHARS: usize = 200;

/// Program and arguments of the link: `hosts::command` (which checks host and user again)
/// with the link's options in front and `REMOTE_COMMAND` after the host. `sharing` are
/// options for a shared ssh connection (see `tmux_app::sharing_options`), put first; never
/// ControlMaster options of the link's own.
pub fn argv(launch: &Launch, sharing: &[String]) -> Result<(String, Vec<String>), String> {
    if !launch.connect.is_ssh() {
        return Err(tr("The tmux integration works with ssh hosts only.").to_string());
    }
    let (program, rest) = launch.command()?;
    let mut args: Vec<String> = sharing.to_vec();
    args.extend(LINK_OPTIONS.iter().map(|option| option.to_string()));
    args.extend(rest);
    args.push(REMOTE_COMMAND.to_string());
    Ok((program, args))
}

/// A tmux window as the link reports it.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    pub id: u32,
    pub active: bool,
    pub layout: tmux_layout::Cell,
    pub name: String,
}

/// What the link tells the GUI.
#[derive(Clone, Debug)]
pub enum LinkEvent {
    /// tmux answered and is new enough; the window list is on its way.
    Ready {
        version: String,
    },
    /// The windows of the session (at most `MAX_WINDOWS`; `more`: tmux has more).
    Windows {
        windows: Vec<WindowInfo>,
        more: bool,
    },
    /// The panes of the session (for their capture).
    Panes(Vec<PaneLine>),
    Layout {
        window: u32,
        layout: tmux_layout::Cell,
    },
    WindowClosed(u32),
    WindowRenamed {
        window: u32,
        name: String,
    },
    /// The link is over (the last event).
    Ended(End),
}

/// Why a link ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// The host has no tmux.
    NoTmux,
    /// tmux is older than 3.2 (its version as shown).
    TooOld(String),
    /// tmux did not answer in time.
    NoAnswer,
    /// ssh ended before tmux answered (exit code, last line of its error output).
    Failed {
        code: Option<i32>,
        message: Option<String>,
    },
    /// tmux left control mode (`requested`: Patina asked it to detach).
    Exited {
        reason: Option<String>,
        requested: bool,
    },
    /// The connection broke.
    Lost,
    /// tmux sent something Patina cannot read.
    Protocol,
}

impl End {
    /// A short name for the log.
    pub fn kind(&self) -> &'static str {
        match self {
            End::NoTmux => "no tmux",
            End::TooOld(_) => "too old",
            End::NoAnswer => "no answer",
            End::Failed { .. } => "failed",
            End::Exited { .. } => "exited",
            End::Lost => "lost",
            End::Protocol => "protocol",
        }
    }
}

/// What the reply to a command is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    Version,
    Windows,
    Panes,
    Capture(u32),
    Ignore(&'static str),
}

/// A line for ssh's stdin and the typed bytes in it.
struct Line {
    bytes: Vec<u8>,
    keys: usize,
}

/// The typed bytes on their way to ssh: how many wait, and whether "tmux-write" ended.
#[derive(Default)]
struct Flow {
    state: Mutex<FlowState>,
    /// Signalled when typed bytes were written or the writer ended.
    room: Condvar,
}

#[derive(Default)]
struct FlowState {
    /// Typed bytes queued and not written yet.
    queued: usize,
    /// "tmux-write" ended: nothing queued from now on reaches tmux.
    closed: bool,
}

impl Flow {
    fn written(&self, keys: usize) {
        let mut state = lock(&self.state);
        state.queued = state.queued.saturating_sub(keys);
        self.room.notify_all();
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.room.notify_all();
    }
}

/// Queues commands for tmux. Cheap to clone; only typed keys may wait (see `send`).
#[derive(Clone)]
pub struct Sender {
    lines: mpsc::Sender<Line>,
    /// The replies still due, in the order of the commands (pushed under the same lock as
    /// the line is queued, so they stay in step).
    pending: Arc<Mutex<VecDeque<Pending>>>,
    flow: Arc<Flow>,
}

impl Sender {
    fn new(lines: mpsc::Sender<Line>) -> Self {
        Self {
            lines,
            pending: Arc::new(Mutex::new(VecDeque::new())),
            flow: Arc::new(Flow::default()),
        }
    }

    /// Queues a command; never blocks, except for keys. Keys are cut into commands of at
    /// most `KEYS_PER_COMMAND` bytes, and wait while `MAX_QUEUED_INPUT` typed bytes are
    /// waiting for ssh: back-pressure, as a slow PTY gives (the pane's input thread stops
    /// reading, its socket fills and the terminal keeps the rest queued). Nothing is left
    /// out of the middle of typed or pasted text; once the link's writer has ended, keys
    /// are no longer queued (the link is over). Only the panes' input threads send keys.
    pub fn send(&self, command: TmuxCommand) {
        if let TmuxCommand::Keys { pane, bytes } = command {
            self.send_keys(pane, &bytes);
            return;
        }
        self.queue(command, 0);
    }

    /// Typed bytes for `pane`, after waiting for room (none once the link's writer ended).
    fn send_keys(&self, pane: u32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        {
            let mut state = lock(&self.flow.state);
            while !state.closed && state.queued > 0 && state.queued + bytes.len() > MAX_QUEUED_INPUT
            {
                state = self
                    .flow
                    .room
                    .wait(state)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if state.closed {
                return;
            }
        }
        for chunk in bytes.chunks(tmux_cm::KEYS_PER_COMMAND) {
            self.queue(
                TmuxCommand::Keys {
                    pane,
                    bytes: chunk.to_vec(),
                },
                chunk.len(),
            );
        }
    }

    fn queue(&self, command: TmuxCommand, keys: usize) {
        let pending = match &command {
            TmuxCommand::Version => Pending::Version,
            TmuxCommand::ListWindows => Pending::Windows,
            TmuxCommand::ListPanes => Pending::Panes,
            TmuxCommand::Capture { pane, .. } => Pending::Capture(*pane),
            other => Pending::Ignore(other.kind()),
        };
        let mut queue = lock(&self.pending);
        lock(&self.flow.state).queued += keys;
        if self
            .lines
            .send(Line {
                bytes: command.line().into_bytes(),
                keys,
            })
            .is_ok()
        {
            queue.push_back(pending);
        } else {
            self.flow.written(keys);
        }
    }
}

/// A mutex lock that survives a panicked holder (the data stays usable).
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Where a pane's output goes.
struct Feed {
    stream: Arc<UnixStream>,
    /// The captured screen adds its length here before it is written (see `PaneFeed`).
    restored: Arc<AtomicUsize>,
    /// Its capture arrived: output is written from now on (earlier output is in the capture).
    live: bool,
    info: tmux_cm::CaptureInfo,
}

type Feeds = Arc<Mutex<HashMap<u32, Feed>>>;

/// The ssh process, shared by the link (to end it) and the reader (to reap it).
type Process = Arc<Mutex<Option<Child>>>;

/// One running link.
pub struct Link {
    sender: Sender,
    feeds: Feeds,
    process: Process,
    detaching: Arc<AtomicBool>,
}

impl Link {
    /// Starts `program args` (no shell; stdin, stdout and stderr piped; its own process
    /// group) and the threads; asks for tmux's version at once.
    pub fn start(
        program: &str,
        args: &[String],
    ) -> io::Result<(Link, futures_mpsc::UnboundedReceiver<LinkEvent>)> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let mut child = crate::subprocess::retry_busy(|| command.spawn())?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("no pipes to ssh"));
        };
        let (lines_tx, lines_rx) = mpsc::channel::<Line>();
        let sender = Sender::new(lines_tx);
        let feeds: Feeds = Arc::new(Mutex::new(HashMap::new()));
        let process: Process = Arc::new(Mutex::new(Some(child)));
        let detaching = Arc::new(AtomicBool::new(false));
        let (events_tx, events_rx) = futures_mpsc::unbounded();

        let flow = sender.flow.clone();
        thread::Builder::new()
            .name("tmux-write".into())
            .spawn(move || write_lines(stdin, lines_rx, &flow))?;
        // The version question is due before the reader can see any reply.
        sender.send(TmuxCommand::Version);

        let tail: Arc<Mutex<Vec<u8>>> = Arc::default();
        let errors = {
            let kept = tail.clone();
            let thread = thread::Builder::new()
                .name("tmux-stderr".into())
                .spawn(move || keep_tail(stderr, &kept))?;
            ErrorTail { thread, tail }
        };

        let answered = Arc::new((Mutex::new(false), Condvar::new()));
        let decided: Arc<Mutex<Option<End>>> = Arc::new(Mutex::new(None));
        {
            let answered = answered.clone();
            let decided = decided.clone();
            let process = process.clone();
            thread::Builder::new()
                .name("tmux-wait".into())
                .spawn(move || {
                    let (flag, signal) = &*answered;
                    let started = lock(flag);
                    let (done, _) = signal
                        .wait_timeout_while(started, ANSWER_DEADLINE, |done| !*done)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if !*done {
                        drop(done);
                        lock(&decided).get_or_insert(End::NoAnswer);
                        terminate(&process);
                    }
                })?;
        }

        let reader = Reader {
            sender: sender.clone(),
            feeds: feeds.clone(),
            events: events_tx,
            ready: false,
            version: String::new(),
            exit: None,
            answered,
            decided,
            process: process.clone(),
        };
        let detach_flag = detaching.clone();
        thread::Builder::new()
            .name("tmux-read".into())
            .spawn(move || reader.run(stdout, errors, &detach_flag))?;

        let link = Link {
            sender,
            feeds,
            process,
            detaching,
        };
        Ok((link, events_rx))
    }

    pub fn sender(&self) -> &Sender {
        &self.sender
    }

    /// Output of `pane` goes into `feed` once its capture has arrived (see `capture`).
    pub fn add_feed(&self, pane: u32, feed: PaneFeed) {
        lock(&self.feeds).insert(
            pane,
            Feed {
                stream: feed.stream,
                restored: feed.restored,
                live: false,
                info: tmux_cm::CaptureInfo::default(),
            },
        );
    }

    pub fn remove_feed(&self, pane: u32) {
        lock(&self.feeds).remove(&pane);
    }

    /// Asks for the pane's content; it is written to its feed with `info` (cursor, modes)
    /// and the pane's output follows from then on.
    pub fn capture(&self, pane: u32, info: tmux_cm::CaptureInfo) {
        if let Some(feed) = lock(&self.feeds).get_mut(&pane) {
            feed.info = info;
            feed.live = false;
        }
        self.sender.send(TmuxCommand::Capture {
            pane,
            alternate: info.alternate,
        });
    }

    /// Tells tmux how large the client is.
    pub fn size(&self, columns: u16, lines: u16) {
        self.sender.send(TmuxCommand::Size { columns, lines });
    }

    /// Detaches from tmux (the session keeps running); the link ends with
    /// `End::Exited { requested: true }`. A tmux that does not answer within
    /// `DETACH_DEADLINE` (a broken connection ssh has not noticed yet) ends with the link
    /// killed (`End::Lost`); a second detach while the first is unanswered kills it at once.
    pub fn detach(&self) {
        if self.detaching.swap(true, Ordering::Relaxed) {
            self.kill();
            return;
        }
        detach_within_deadline(&self.sender, &self.process);
    }

    /// Ends ssh (SIGTERM to its process group) unless it has ended already.
    pub fn kill(&self) {
        terminate(&self.process);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.kill();
    }
}

/// SIGTERM to the process group of the ssh process while it is not reaped (the lock keeps
/// the reader from reaping it meanwhile, so the id is still ours).
fn terminate(process: &Process) {
    let mut guard = lock(process);
    let Some(child) = guard.as_mut() else {
        return;
    };
    if let Ok(None) = child.try_wait() {
        if let Ok(pid) = i32::try_from(child.id()) {
            // SAFETY: `kill` has no memory effects; `pid` is our unreaped child (a process
            // group leader, see `process_group(0)`), so the group id cannot have been reused.
            unsafe {
                libc::kill(-pid, libc::SIGTERM);
            }
        }
    }
}

/// Sends `detach-client` and starts "tmux-detach": the link is ended if ssh still runs after
/// `DETACH_DEADLINE`.
fn detach_within_deadline(sender: &Sender, process: &Process) {
    sender.send(TmuxCommand::Detach);
    let process = process.clone();
    let started = thread::Builder::new()
        .name("tmux-detach".into())
        .spawn(move || {
            thread::sleep(DETACH_DEADLINE);
            terminate(&process);
        });
    if started.is_err() {
        log::warn!("tmux link: no thread for the detach deadline");
    }
}

/// "tmux-write": the queued lines to ssh's stdin, until the queue or the pipe closes
/// (then stdin closes and tmux's client ends); then keys stop waiting for room.
fn write_lines(mut stdin: impl Write, lines: mpsc::Receiver<Line>, flow: &Flow) {
    for line in lines {
        let result = stdin.write_all(&line.bytes).and_then(|()| stdin.flush());
        flow.written(line.keys);
        if result.is_err() {
            break;
        }
    }
    flow.close();
}

/// "tmux-stderr" and the end of ssh's error output it keeps.
struct ErrorTail {
    thread: thread::JoinHandle<()>,
    tail: Arc<Mutex<Vec<u8>>>,
}

impl ErrorTail {
    /// The kept bytes once the error output closed, or what is there after `STDERR_GRACE`
    /// (the thread then ends on its own whenever the output closes).
    fn take(self) -> Vec<u8> {
        let deadline = Instant::now() + STDERR_GRACE;
        while !self.thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        std::mem::take(&mut *lock(&self.tail))
    }
}

/// "tmux-stderr": reads ssh's error output to its end, keeps the last `STDERR_KEEP` bytes
/// in `tail`.
fn keep_tail(mut stderr: impl Read, tail: &Mutex<Vec<u8>>) {
    let mut buffer = [0u8; 4096];
    loop {
        match stderr.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                let mut tail = lock(tail);
                tail.extend_from_slice(&buffer[..n]);
                if tail.len() > STDERR_KEEP {
                    let excess = tail.len() - STDERR_KEEP;
                    tail.drain(..excess);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

/// The last non-empty line of ssh's error output, as one clean line of limited length.
fn last_line(tail: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(tail);
    text.lines()
        .map(|line| crate::cleantext::one_line_max(line, MESSAGE_CHARS))
        .rfind(|line| !line.is_empty())
}

/// The state of "tmux-read".
struct Reader {
    sender: Sender,
    feeds: Feeds,
    events: futures_mpsc::UnboundedSender<LinkEvent>,
    ready: bool,
    version: String,
    /// `%exit` arrived (with its reason).
    exit: Option<Option<String>>,
    /// Set once tmux answered the version question (or the link ended): stops "tmux-wait".
    answered: Arc<(Mutex<bool>, Condvar)>,
    /// An end decided before ssh exits (too old, no answer, protocol).
    decided: Arc<Mutex<Option<End>>>,
    process: Process,
}

impl Reader {
    fn run(mut self, mut stdout: impl Read, errors: ErrorTail, detaching: &AtomicBool) {
        let mut parser = tmux_cm::Parser::new();
        let mut buffer = vec![0u8; 64 * 1024];
        let mut events = Vec::new();
        loop {
            let n = match stdout.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            parser.feed(&buffer[..n], &mut events);
            for event in events.drain(..) {
                self.handle(event);
            }
        }
        drop(stdout);
        self.answer();
        let code = self.reap();
        // Not a join: a process ssh left behind may keep its error output open.
        let tail = errors.take();
        lock(&self.feeds).clear();
        let end = match lock(&self.decided).take() {
            Some(end) => end,
            None if code == Some(EXIT_NO_TMUX) && !self.ready => End::NoTmux,
            None => match self.exit.take() {
                Some(reason) => End::Exited {
                    reason,
                    requested: detaching.load(Ordering::Relaxed),
                },
                None if !self.ready => End::Failed {
                    code,
                    message: last_line(&tail),
                },
                None => End::Lost,
            },
        };
        log::info!("tmux link ended: {}", end.kind());
        let _ = self.events.unbounded_send(LinkEvent::Ended(end));
    }

    /// Releases "tmux-wait".
    fn answer(&self) {
        let (flag, signal) = &*self.answered;
        *lock(flag) = true;
        signal.notify_all();
    }

    /// Waits for ssh to end (it does once its stdout closed; after 3 s it is killed) and
    /// returns its exit code.
    fn reap(&self) -> Option<i32> {
        let started = Instant::now();
        loop {
            {
                let mut guard = lock(&self.process);
                let child = guard.as_mut()?;
                match child.try_wait() {
                    Ok(Some(status)) => return status.code(),
                    Ok(None) if started.elapsed() > Duration::from_secs(3) => {
                        let _ = child.kill();
                        return child.wait().ok().and_then(|status| status.code());
                    }
                    Ok(None) => {}
                    Err(_) => return None,
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn emit(&self, event: LinkEvent) {
        let _ = self.events.unbounded_send(event);
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Output { pane, data } => self.output(pane, &data),
            Event::Reply {
                ok,
                lines,
                truncated,
            } => {
                if truncated {
                    log::debug!("tmux link: a reply was cut at its limit");
                }
                let pending = lock(&self.sender.pending).pop_front();
                match pending {
                    Some(pending) => self.reply(pending, ok, lines),
                    // Replies and commands are out of step: every later reply would be
                    // taken for the wrong command.
                    None => {
                        log::warn!("tmux link: a reply without a command");
                        lock(&self.decided).get_or_insert(End::Protocol);
                        terminate(&self.process);
                    }
                }
            }
            Event::WindowAdd { .. } if self.ready => self.sender.send(TmuxCommand::ListWindows),
            Event::LayoutChange { window, layout } => match tmux_layout::parse(&layout) {
                Some(layout) => self.emit(LinkEvent::Layout { window, layout }),
                None => log::debug!("tmux link: a layout Patina cannot use"),
            },
            Event::WindowClose { window } => self.emit(LinkEvent::WindowClosed(window)),
            Event::WindowRenamed { window, name } => {
                self.emit(LinkEvent::WindowRenamed { window, name })
            }
            Event::Exit { reason } => self.exit = Some(reason),
            Event::Overflow => {
                lock(&self.decided).get_or_insert(End::Protocol);
                terminate(&self.process);
            }
            Event::WindowAdd { window } => {
                log::debug!("tmux link: window @{window} came before attaching");
            }
            Event::SessionChanged { session, name } => {
                log::debug!("tmux link: attached to session ${session}");
                if name != SESSION_NAME {
                    log::warn!("tmux link: tmux attached another session than Patina's");
                }
                // The client moved to another session (`tmux switch-client` typed in a pane):
                // tmux sends only that session's output now, so the tabs follow its windows.
                if self.ready {
                    self.sender.send(TmuxCommand::ListWindows);
                }
            }
        }
    }

    /// Writes output into the pane's socket (outside the lock; a full socket holds the
    /// link up: back-pressure up to tmux).
    fn output(&self, pane: u32, data: &[u8]) {
        let stream = match lock(&self.feeds).get(&pane) {
            Some(feed) if feed.live => feed.stream.clone(),
            _ => return,
        };
        if (&*stream).write_all(data).is_err() {
            lock(&self.feeds).remove(&pane);
        }
    }

    fn reply(&mut self, pending: Pending, ok: bool, lines: Vec<Vec<u8>>) {
        match pending {
            Pending::Version => {
                self.answer();
                let line = lines.first().map(Vec::as_slice).unwrap_or_default();
                match (ok, tmux_cm::version_ok(line)) {
                    (true, Ok(())) => {
                        self.ready = true;
                        self.version = String::from_utf8_lossy(line).trim().to_string();
                        self.sender.send(TmuxCommand::ListWindows);
                        self.emit(LinkEvent::Ready {
                            version: self.version.clone(),
                        });
                    }
                    (_, result) => {
                        let shown = result.err().unwrap_or_else(|| "?".to_string());
                        lock(&self.decided).get_or_insert(End::TooOld(shown));
                        detach_within_deadline(&self.sender, &self.process);
                    }
                }
            }
            Pending::Windows if ok => {
                let mut windows = Vec::new();
                let mut more = false;
                for line in &lines {
                    let Some(window) = tmux_cm::parse_window_line(line) else {
                        continue;
                    };
                    let Some(layout) = tmux_layout::parse(&window.layout) else {
                        continue;
                    };
                    if windows.len() == MAX_WINDOWS {
                        more = true;
                        break;
                    }
                    windows.push(WindowInfo {
                        id: window.id,
                        active: window.active,
                        layout,
                        name: window.name,
                    });
                }
                self.emit(LinkEvent::Windows { windows, more });
            }
            Pending::Panes if ok => {
                let panes = lines
                    .iter()
                    .filter_map(|line| tmux_cm::parse_pane_line(line))
                    .collect();
                self.emit(LinkEvent::Panes(panes));
            }
            Pending::Capture(pane) => {
                let target = {
                    let mut feeds = lock(&self.feeds);
                    feeds.get_mut(&pane).map(|feed| {
                        feed.live = true;
                        (feed.stream.clone(), feed.restored.clone(), feed.info)
                    })
                };
                if let Some((stream, restored, info)) = target {
                    let screen = if ok {
                        tmux_cm::initial_screen(&lines, &info)
                    } else {
                        tmux_cm::initial_screen(&[], &info)
                    };
                    // Old content: shown, never recorded as new output (live output for this
                    // pane only follows it, from this thread).
                    restored.fetch_add(screen.len(), Ordering::AcqRel);
                    if (&*stream).write_all(&screen).is_err() {
                        lock(&self.feeds).remove(&pane);
                    }
                }
            }
            Pending::Windows | Pending::Panes => log::debug!("tmux link: a list failed"),
            Pending::Ignore(kind) => {
                if !ok {
                    log::debug!("tmux link: command failed ({kind})");
                }
            }
        }
    }
}

/// Where a tmux pane's output is written (for `Link::add_feed`).
#[derive(Clone)]
pub struct PaneFeed {
    stream: Arc<UnixStream>,
    /// Restored content about to be written adds its length here first (see
    /// `session::VirtualPort`).
    restored: Arc<AtomicUsize>,
}

/// The input side of one tmux pane.
pub struct PanePort {
    feed: Arc<UnixStream>,
    restored: Arc<AtomicUsize>,
    input: Arc<Mutex<Option<Sender>>>,
    /// Closed when the port goes: the session's event loop ends (see `Session::virtual_pane`).
    _end: UnixStream,
}

impl PanePort {
    /// Takes the far side of a session without a process (`peer`: its output goes in, its
    /// input comes out; `end`: closing it ends the session's event loop) and starts
    /// "tmux-input", which sends what the session's input writes to tmux pane `pane` through
    /// the attached link (nothing while detached). The thread ends with the session.
    pub fn bind(
        peer: UnixStream,
        end: UnixStream,
        restored: Arc<AtomicUsize>,
        pane: u32,
    ) -> io::Result<Self> {
        let feed = Arc::new(peer);
        let input: Arc<Mutex<Option<Sender>>> = Arc::new(Mutex::new(None));
        let reader = feed.clone();
        let slot = input.clone();
        thread::Builder::new()
            .name("tmux-input".into())
            .spawn(move || {
                let mut buffer = [0u8; 4096];
                loop {
                    let n = match (&*reader).read(&mut buffer) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    };
                    // Out of the lock: sending may wait for room (attach and detach must not).
                    let sender = lock(&slot).clone();
                    if let Some(sender) = sender {
                        sender.send(TmuxCommand::Keys {
                            pane,
                            bytes: buffer[..n].to_vec(),
                        });
                    }
                }
            })?;
        Ok(Self {
            feed,
            restored,
            input,
            _end: end,
        })
    }

    /// Typed bytes go through this link from now on.
    pub fn attach(&self, sender: &Sender) {
        *lock(&self.input) = Some(sender.clone());
    }

    /// Typed bytes are dropped (the link ended).
    pub fn detach(&self) {
        *lock(&self.input) = None;
    }

    /// Where the pane's output is written (for `Link::add_feed`).
    pub fn feed(&self) -> PaneFeed {
        PaneFeed {
            stream: self.feed.clone(),
            restored: self.restored.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::Connect;
    use crate::test_dir::TempDir;
    use iced::futures::StreamExt;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn launch(host: &str, user: Option<&str>, connect: Connect) -> Launch {
        Launch {
            extras: Default::default(),
            host: host.to_string(),
            user: user.map(str::to_string),
            connect,
        }
    }

    /// Writes a fake ssh (`body` after a line that records the arguments) into `dir`.
    fn fake(dir: &Path, body: &str) -> String {
        let path = dir.join("ssh");
        let script = format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"{}/args\"\n{body}",
            dir.display()
        );
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        path.display().to_string()
    }

    /// The events of a link on a plain channel (to wait with a time limit).
    fn pump(rx: futures_mpsc::UnboundedReceiver<LinkEvent>) -> mpsc::Receiver<LinkEvent> {
        let (tx, events) = mpsc::channel();
        thread::spawn(move || {
            iced::futures::executor::block_on(rx.for_each(|event| {
                let _ = tx.send(event);
                std::future::ready(())
            }));
        });
        events
    }

    /// The next event (at most 5 s).
    fn next(events: &mpsc::Receiver<LinkEvent>) -> LinkEvent {
        events
            .recv_timeout(Duration::from_secs(5))
            .expect("an event in time")
    }

    /// Every event of a link until it ends (at most 10 s).
    fn all_events(rx: futures_mpsc::UnboundedReceiver<LinkEvent>) -> Vec<LinkEvent> {
        rest(&pump(rx))
    }

    /// The remaining events until the end (at most 10 s).
    fn rest(events: &mpsc::Receiver<LinkEvent>) -> Vec<LinkEvent> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while let Ok(event) =
            events.recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            let last = matches!(event, LinkEvent::Ended(_));
            out.push(event);
            if last {
                break;
            }
        }
        out
    }

    fn ended(events: &[LinkEvent]) -> End {
        match events.last() {
            Some(LinkEvent::Ended(end)) => end.clone(),
            other => panic!("no end: {other:?}"),
        }
    }

    /// Waits until `path` holds `text` (at most 5 s).
    fn wait_for(path: &Path, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let content = std::fs::read_to_string(path).unwrap_or_default();
            if content.contains(text) || Instant::now() > deadline {
                return content;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_argv_is_exact() {
        let (program, args) =
            argv(&launch("web01", Some("tester"), Connect::Ssh), &[]).expect("valid host");
        assert_eq!(program, "ssh");
        assert_eq!(
            args,
            [
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=15",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-l",
                "tester",
                "--",
                "web01",
                REMOTE_COMMAND
            ]
        );
        let (_, args) = argv(
            &launch("[::1]", None, Connect::Ssh),
            &["-o".into(), "ControlPath=/x".into()],
        )
        .expect("valid host");
        assert_eq!(&args[..2], ["-o", "ControlPath=/x"]);
        assert_eq!(&args[args.len() - 3..], ["--", "::1", REMOTE_COMMAND]);
        assert!(argv(&launch("-oProxyCommand=x", None, Connect::Ssh), &[]).is_err());
        assert!(argv(&launch("web01", Some("-x"), Connect::Ssh), &[]).is_err());
        assert!(argv(&launch("web01", None, Connect::Tsh), &[]).is_err());
    }

    #[test]
    fn the_remote_command_has_no_host_data_and_installs_nothing() {
        assert!(!REMOTE_COMMAND.contains("install"));
        assert!(REMOTE_COMMAND.contains("command -v tmux"));
        assert!(REMOTE_COMMAND.contains("exit 120"));
        assert!(REMOTE_COMMAND.ends_with(&format!("new-session -A -s {SESSION_NAME}'")));
    }

    #[test]
    fn the_fake_gets_the_exact_arguments() {
        let dir = TempDir::for_programs();
        let program = fake(&dir, "exit 120\n");
        let (_, args) = argv(&launch("web01", Some("tester"), Connect::Ssh), &[]).unwrap();
        let (_link, rx) = Link::start(&program, &args).unwrap();
        assert_eq!(ended(&all_events(rx)), End::NoTmux);
        let recorded = std::fs::read_to_string(dir.join("args")).unwrap();
        let expected: String = args.iter().map(|a| format!("{a}\n")).collect();
        assert_eq!(recorded, expected);
    }

    #[test]
    fn ssh_errors_end_the_link_with_their_last_line() {
        let dir = TempDir::for_programs();
        let program = fake(
            &dir,
            "echo 'Warning: something' >&2\necho 'Permission denied (publickey).' >&2\nexit 255\n",
        );
        let (_link, rx) = Link::start(&program, &[]).unwrap();
        assert_eq!(
            ended(&all_events(rx)),
            End::Failed {
                code: Some(255),
                message: Some("Permission denied (publickey).".into())
            }
        );
    }

    #[test]
    fn a_silent_host_ends_without_answer_and_the_child_goes() {
        let dir = TempDir::for_programs();
        let program = fake(&dir, "echo $$ > \"$(dirname \"$0\")/pid\"\nexec sleep 60\n");
        let started = Instant::now();
        let (_link, rx) = Link::start(&program, &[]).unwrap();
        assert_eq!(ended(&all_events(rx)), End::NoAnswer);
        assert!(started.elapsed() < Duration::from_secs(30));
        let pid: i32 = std::fs::read_to_string(dir.join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only checks whether the process exists.
        assert!(unsafe { libc::kill(pid, 0) } != 0, "the fake still runs");
    }

    /// A fake tmux in control mode: answers each command with a block (see the design's
    /// template); `version` is what it reports.
    fn control_fake(dir: &Path, version: &str) -> String {
        control_fake_after(dir, version, "")
    }

    /// `control_fake` that runs `prelude` first.
    fn control_fake_after(dir: &Path, version: &str, prelude: &str) -> String {
        let layout = "a87d,100x30,0,0,0";
        fake(
            dir,
            &format!(
                r#"{prelude}printf '%%begin 1 1 0\n%%end 1 1 0\n%%session-changed $1 patina\n%%output %%1 early\n'
n=10
while IFS= read -r line; do
  n=$((n+1)); printf '%s\n' "$line" >> "{dir}/commands"
  printf '%%begin 1 %d 1\n' "$n"
  case "$line" in
    display-message*) printf '{version}\n' ;;
    list-windows*) printf '@1 1 {layout} shell\n@2 0 bad,layout logs\n' ;;
    list-panes*) printf '%%1 @1 2 0 0 0 0\n' ;;
    capture-pane*) printf 'hello\nworld\n' ;;
  esac
  printf '%%end 1 %d 1\n' "$n"
  case "$line" in
    capture-pane*) printf '%%output %%1 after\\015\\012\n' ;;
    detach-client*) printf '%%exit\n'; exit 0 ;;
  esac
done
"#,
                dir = dir.display()
            ),
        )
    }

    #[test]
    fn an_old_tmux_is_refused_and_detached() {
        let dir = TempDir::for_programs();
        let program = control_fake(&dir, "2.9");
        let (_link, rx) = Link::start(&program, &[]).unwrap();
        assert_eq!(ended(&all_events(rx)), End::TooOld("2.9".into()));
        let commands = std::fs::read_to_string(dir.join("commands")).unwrap();
        assert!(commands.contains("detach-client"), "{commands}");
        assert!(!commands.contains("list-windows"), "{commands}");
    }

    /// The number of typed `a` bytes (hex 61) in the `send-keys` lines of `log`, and those lines.
    fn typed_a(log: &str) -> (usize, Vec<&str>) {
        let lines: Vec<&str> = log
            .lines()
            .filter(|line| line.starts_with("send-keys") && line.contains(" 61"))
            .collect();
        (
            lines.iter().map(|line| line.matches(" 61").count()).sum(),
            lines,
        )
    }

    #[test]
    fn a_full_session_attaches_captures_types_and_detaches() {
        let dir = TempDir::for_programs();
        let program = control_fake(&dir, "3.4");
        let (link, rx) = Link::start(&program, &[]).unwrap();
        let events = pump(rx);
        assert!(matches!(next(&events), LinkEvent::Ready { version } if version == "3.4"));
        match next(&events) {
            LinkEvent::Windows { windows, more } => {
                assert!(!more);
                assert_eq!(windows.len(), 1, "the bad layout is skipped");
                assert_eq!(windows[0].id, 1);
                assert_eq!(windows[0].name, "shell");
                assert_eq!(windows[0].layout.panes(), vec![(0, 100, 30)]);
            }
            other => panic!("unexpected {other:?}"),
        }
        let (ours, peer) = UnixStream::pair().unwrap();
        let (_end_ours, end) = UnixStream::pair().unwrap();
        let port = PanePort::bind(peer, end, Arc::default(), 1).unwrap();
        port.attach(link.sender());
        link.add_feed(1, port.feed());
        link.sender().send(TmuxCommand::ListPanes);
        let info = match next(&events) {
            LinkEvent::Panes(panes) => {
                assert_eq!(panes.len(), 1);
                assert_eq!(panes[0].info.cursor, (2, 0));
                panes[0].info
            }
            other => panic!("unexpected {other:?}"),
        };
        link.capture(1, info);
        let mut expected = tmux_cm::initial_screen(&[b"hello".to_vec(), b"world".to_vec()], &info);
        expected.extend_from_slice(b"after\r\n");
        ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut got = vec![0u8; expected.len()];
        (&ours).read_exact(&mut got).unwrap();
        assert_eq!(
            got, expected,
            "early output dropped, the capture, then later output"
        );

        let commands = dir.join("commands");
        (&ours).write_all(b"ls\r").unwrap();
        let log = wait_for(&commands, "send-keys");
        assert!(log.contains("send-keys -t %1 -H 6c 73 0d\n"), "{log}");
        (&ours).write_all(&[b'a'; 300]).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut log = String::new();
        while Instant::now() < deadline {
            log = std::fs::read_to_string(&commands).unwrap_or_default();
            if typed_a(&log).0 >= 300 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let (typed, lines) = typed_a(&log);
        assert_eq!(typed, 300, "{log}");
        assert!(lines.len() >= 2, "{lines:?}");
        assert!(lines
            .iter()
            .all(|line| line.matches(' ').count() - 3 <= tmux_cm::KEYS_PER_COMMAND));

        link.detach();
        assert_eq!(
            ended(&rest(&events)),
            End::Exited {
                reason: None,
                requested: true
            }
        );
        drop(port);
    }

    #[test]
    fn killing_an_attached_link_loses_it() {
        let dir = TempDir::for_programs();
        let program = control_fake(&dir, "3.4");
        let (link, rx) = Link::start(&program, &[]).unwrap();
        let events = pump(rx);
        assert!(matches!(next(&events), LinkEvent::Ready { .. }));
        link.kill();
        assert_eq!(ended(&rest(&events)), End::Lost);
    }

    #[test]
    fn a_huge_line_is_a_protocol_error() {
        let dir = TempDir::for_programs();
        // Written beforehand and sent by one `cat`: made on the fly by a pipeline it could take
        // longer than the tests' answer deadline on a busy machine.
        let mut huge = vec![b'a'; 2 << 20];
        huge.push(b'\n');
        std::fs::write(dir.join("huge"), huge).unwrap();
        let program = fake(
            &dir,
            &format!("cat \"{}/huge\"\nexec sleep 5\n", dir.display()),
        );
        let (_link, rx) = Link::start(&program, &[]).unwrap();
        assert_eq!(ended(&all_events(rx)), End::Protocol);
    }

    /// Collects what "tmux-write" writes (in place of ssh's stdin).
    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            lock(&self.0).extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The bytes typed into tmux pane %1 by the `send-keys -H` lines of `text`, in order.
    fn typed_into_1(text: &[u8]) -> Vec<u8> {
        text.split(|&b| b == b'\n')
            .filter_map(|line| line.strip_prefix(b"send-keys -t %1 -H "))
            .flat_map(|hex| hex.split(|&b| b == b' '))
            .map(|digits| {
                u8::from_str_radix(std::str::from_utf8(digits).unwrap(), 16).expect("hex")
            })
            .collect()
    }

    #[test]
    fn a_paste_beyond_the_queue_limit_arrives_whole() {
        // The pasted text is 3 MiB, three times the queue limit, in a pattern that shows any
        // hole. ssh's stdin takes nothing until the queue is full, then everything.
        let (lines, received) = mpsc::channel();
        let sender = Sender::new(lines);
        let flow = sender.flow.clone();
        let sink = Sink::default();
        {
            let flow = flow.clone();
            let sink = sink.clone();
            thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(15);
                while lock(&flow.state).queued + 4096 <= MAX_QUEUED_INPUT
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(5));
                }
                write_lines(sink, received, &flow);
            });
        }
        let (ours, peer) = UnixStream::pair().unwrap();
        let (_end_ours, end) = UnixStream::pair().unwrap();
        let port = PanePort::bind(peer, end, Arc::default(), 1).unwrap();
        port.attach(&sender);
        let paste: Vec<u8> = (0..3usize << 20)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        let typing = {
            let paste = paste.clone();
            thread::spawn(move || (&ours).write_all(&paste).unwrap())
        };
        // Until all of it was written (looked at whenever nothing moved for a while).
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut last = (0, Instant::now());
        let typed = loop {
            let written = lock(&sink.0).len();
            if written != last.0 {
                last = (written, Instant::now());
            }
            let idle = typing.is_finished()
                && lock(&flow.state).queued == 0
                && last.1.elapsed() > Duration::from_millis(300);
            if idle || Instant::now() > deadline {
                let typed = typed_into_1(&lock(&sink.0));
                if typed.len() >= paste.len() || Instant::now() > deadline {
                    break typed;
                }
                last.1 = Instant::now();
            }
            thread::sleep(Duration::from_millis(20));
        };
        let first_difference = typed.iter().zip(&paste).position(|(a, b)| a != b);
        assert!(
            typed.len() == paste.len() && first_difference.is_none(),
            "{} of {} bytes arrived, the first wrong one at {first_difference:?}",
            typed.len(),
            paste.len()
        );
        drop(port);
    }

    #[test]
    fn keys_wait_for_room_and_stop_once_the_writer_ended() {
        let (lines, received) = mpsc::channel();
        let sender = Sender::new(lines);
        lock(&sender.flow.state).queued = MAX_QUEUED_INPUT - 10;
        let typing = {
            let sender = sender.clone();
            thread::spawn(move || {
                sender.send(TmuxCommand::Keys {
                    pane: 1,
                    bytes: vec![b'x'; 11],
                })
            })
        };
        thread::sleep(Duration::from_millis(200));
        assert!(!typing.is_finished(), "the keys wait for room");
        assert!(received.try_recv().is_err());
        sender.flow.written(MAX_QUEUED_INPUT - 10);
        let line = received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(line.keys, 11);
        typing.join().unwrap();
        // Nothing waits behind an empty queue, however much is sent at once.
        sender.flow.written(11);
        sender.send(TmuxCommand::Keys {
            pane: 1,
            bytes: vec![b'y'; MAX_QUEUED_INPUT + 1],
        });
        let mut keys = 0;
        while let Ok(line) = received.try_recv() {
            keys += line.keys;
        }
        assert_eq!(keys, MAX_QUEUED_INPUT + 1);
        // Once the writer ended, keys go nowhere and never wait.
        sender.flow.close();
        sender.send(TmuxCommand::Keys {
            pane: 1,
            bytes: vec![b'z'; 10],
        });
        sender.send(TmuxCommand::Keys {
            pane: 1,
            bytes: Vec::new(),
        });
        assert!(received.try_recv().is_err());
    }

    /// A fake tmux that answers the version and the window list and then nothing (as over a
    /// connection that broke without ssh noticing).
    fn deaf_fake(dir: &Path) -> String {
        fake(
            dir,
            r#"printf '%%begin 1 1 0\n%%end 1 1 0\n'
n=10
while IFS= read -r line; do
  n=$((n+1))
  case "$line" in
    display-message*) printf '%%begin 1 %d 1\n3.4\n%%end 1 %d 1\n' "$n" "$n" ;;
    list-windows*) printf '%%begin 1 %d 1\n%%end 1 %d 1\n' "$n" "$n" ;;
  esac
done
"#,
        )
    }

    #[test]
    fn a_detach_tmux_does_not_answer_ends_the_link_in_time() {
        let dir = TempDir::for_programs();
        let program = deaf_fake(&dir);
        let (link, rx) = Link::start(&program, &[]).unwrap();
        let events = pump(rx);
        assert!(matches!(next(&events), LinkEvent::Ready { .. }));
        let started = Instant::now();
        link.detach();
        assert_eq!(ended(&rest(&events)), End::Lost);
        assert!(started.elapsed() >= DETACH_DEADLINE);
        // A second detach while the first is unanswered ends it at once.
        let (link, rx) = Link::start(&program, &[]).unwrap();
        let events = pump(rx);
        assert!(matches!(next(&events), LinkEvent::Ready { .. }));
        let started = Instant::now();
        link.detach();
        link.detach();
        assert_eq!(ended(&rest(&events)), End::Lost);
        assert!(started.elapsed() < DETACH_DEADLINE);
    }

    #[test]
    fn a_process_that_keeps_stderr_open_does_not_hold_the_end() {
        // Like an older OpenSSH's ControlPersist master: it outlives ssh with ssh's error
        // output still open.
        let dir = TempDir::for_programs();
        let program = control_fake_after(
            &dir,
            "3.4",
            &format!(
                "sleep 30 >/dev/null </dev/null &\necho $! > '{}/holder'\n",
                dir.display()
            ),
        );
        let (link, rx) = Link::start(&program, &[]).unwrap();
        let events = pump(rx);
        assert!(matches!(next(&events), LinkEvent::Ready { .. }));
        let started = Instant::now();
        link.detach();
        let end = ended(&rest(&events));
        let took = started.elapsed();
        if let Ok(pid) = std::fs::read_to_string(dir.join("holder")) {
            if let Ok(pid) = pid.trim().parse::<i32>() {
                // SAFETY: `kill` has no memory effects; the fake's own child, by its pid.
                unsafe {
                    libc::kill(pid, libc::SIGTERM);
                }
            }
        }
        assert_eq!(
            end,
            End::Exited {
                reason: None,
                requested: true
            }
        );
        assert!(took < Duration::from_secs(2), "the end took {took:?}");
    }

    #[test]
    fn a_reply_without_a_command_ends_the_link() {
        let dir = TempDir::for_programs();
        let program = fake(
            &dir,
            r#"printf '%%begin 1 1 0\n%%end 1 1 0\n'
n=10
while IFS= read -r line; do
  n=$((n+1))
  case "$line" in
    display-message*) printf '%%begin 1 %d 1\n3.4\n%%end 1 %d 1\n' "$n" "$n" ;;
    list-windows*) printf '%%begin 1 %d 1\n%%end 1 %d 1\n%%begin 1 99 1\n%%end 1 99 1\n' "$n" "$n" ;;
  esac
done
"#,
        );
        let (_link, rx) = Link::start(&program, &[]).unwrap();
        assert_eq!(ended(&all_events(rx)), End::Protocol);
    }

    #[test]
    fn a_detached_port_drops_typing_and_dropping_it_closes_the_end() {
        let (lines, received) = mpsc::channel();
        let sender = Sender::new(lines);
        let (ours, peer) = UnixStream::pair().unwrap();
        let (end_ours, end) = UnixStream::pair().unwrap();
        let port = PanePort::bind(peer, end, Arc::default(), 3).unwrap();
        (&ours).write_all(b"x").unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(received.try_recv().is_err());
        port.attach(&sender);
        (&ours).write_all(b"y").unwrap();
        let line = received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(line.bytes, b"send-keys -t %3 -H 79\n");
        port.detach();
        drop(port);
        end_ours
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut byte = [0u8; 1];
        assert_eq!((&end_ours).read(&mut byte).unwrap(), 0);
    }

    #[test]
    fn the_last_stderr_line_is_clean_and_short() {
        assert_eq!(last_line(b"one\ntwo\n\n"), Some("two".into()));
        assert_eq!(last_line(b"\n \n"), None);
        assert_eq!(last_line(b"a\x1b[31mb\tc\n"), Some("a[31mb c".into()));
        let long = "x".repeat(500);
        assert_eq!(
            last_line(long.as_bytes()).map(|l| l.chars().count()),
            Some(MESSAGE_CHARS + 1)
        );
    }
}
