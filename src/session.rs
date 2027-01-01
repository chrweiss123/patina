// SPDX-License-Identifier: GPL-3.0-or-later
//! A terminal session: a PTY with a shell plus the VT state (alacritty_terminal).

use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::tty::{self, Options};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use iced::futures::channel::mpsc::UnboundedSender;

use crate::blocks::{self, BlockId, FinishedBlock};
use crate::graphics;
use crate::persist_client::{HeldConn, HeldHandle, HeldPty, Link, Release};
use crate::recorder;
use crate::tap::{LoopEnd, PtyBackend, TapPty, VirtualEnd};

/// Identifier of a pane; routes events to the right session.
pub type PaneId = u64;

/// Value of `TERM_PROGRAM` in the environment of everything started in a pane.
pub const TERM_PROGRAM: &str = "patina";

/// Maximum length of a window title in characters.
const MAX_TITLE_CHARS: usize = 128;

/// A program to start in a pane: its path (or name, looked up in `PATH`) and arguments.
/// Patina's own type, so a kept shell's program can travel to the session service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shell {
    pub program: String,
    pub args: Vec<String>,
}

impl Shell {
    pub fn new(program: String, args: Vec<String>) -> Self {
        Self { program, args }
    }

    fn to_tty(&self) -> tty::Shell {
        tty::Shell::new(self.program.clone(), self.args.clone())
    }
}

/// Lines of scrollback unless the settings say otherwise.
pub const DEFAULT_SCROLLBACK_LINES: usize = crate::config::DEFAULT_SCROLLBACK_LINES as usize;

/// The terminal options that can change while sessions are running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermOptions {
    /// Lines of history kept per session.
    pub scrollback_lines: usize,
    /// The cursor shape used until a program requests another one (DECSCUSR);
    /// a requested shape wins while it is active, and resetting it (`CSI 0 q`)
    /// returns to this default.
    pub default_cursor_shape: CursorShape,
    /// Whether programs may show images (kitty graphics, Sixel), locally and over ssh.
    pub images: graphics::PolicySetting,
    /// The characters that end a word for a double click (see `extras::Extras::separators`).
    pub word_separators: String,
    /// Programs may switch on the kitty keyboard protocol (see `kitty_keys.rs`). Turning it
    /// off empties the keyboard-mode stacks of running sessions: their programs get the
    /// classic keys at once.
    pub kitty_keyboard: bool,
}

impl Default for TermOptions {
    fn default() -> Self {
        Self {
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            default_cursor_shape: CursorShape::Block,
            images: graphics::PolicySetting::default(),
            word_separators: alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS.to_owned(),
            kitty_keyboard: true,
        }
    }
}

impl TermOptions {
    /// The terminal core's configuration for these options.
    fn config(&self) -> Config {
        Config {
            scrolling_history: self.scrollback_lines,
            semantic_escape_chars: self.word_separators.clone(),
            // Blinking is handled by the GUI (see `terminal_settings`), not by the core.
            default_cursor_style: CursorStyle {
                shape: self.default_cursor_shape,
                blinking: false,
            },
            // Security: OSC 52 (clipboard access by programs) is disabled.
            osc52: Osc52::Disabled,
            kitty_keyboard: self.kitty_keyboard,
            ..Config::default()
        }
    }
}

/// Forwards events from the terminal core to the GUI.
#[derive(Clone)]
pub struct Listener {
    id: PaneId,
    tx: UnboundedSender<(PaneId, Event)>,
    /// A wakeup is in flight and has not been handled by the GUI yet.
    wakeup_pending: Arc<AtomicBool>,
    /// How the child ended, once it has (see `Session::exit`).
    exit: Arc<Mutex<Option<Option<i32>>>>,
    /// The pane's images (whether Sixel is offered in the answer to DA1).
    images: graphics::Shared,
    /// Bells and progress reports waiting for the GUI.
    signals: Arc<Signals>,
    /// The kept output of a held shell is being replayed (see `persist_client.rs`): what the
    /// terminal would answer to it, and its bells, are dropped.
    replaying: Arc<AtomicBool>,
}

/// Most bytes of input that may wait for the PTY (written by the GUI, not yet by the event loop)
/// before the terminal's answers to programs are dropped. A program that never reads its input
/// (`cat` of a file full of queries) would otherwise have an answer queued for every query, and
/// memory would grow with the stream. Keyboard input and pastes are never dropped; they only
/// count.
pub const MAX_BACKLOG: usize = 256 * 1024;

/// Bytes counted for a colour or size question (`Event::ColorRequest`,
/// `Event::TextAreaSizeRequest`) from when it is queued for the GUI until the GUI answers it
/// (about the length of the longest answer, `\e]4;255;rgb:ffff/ffff/ffff\e\\`). So a flood of
/// questions fills the backlog while they wait, not only once they are answered.
const QUESTION_RESERVE: usize = 32;

/// What the terminal reported that the GUI picks up when it gets to it: whether the bell rang
/// (one event however often it rings until then), the progress a program reported and the
/// latest title; and how much input waits for the PTY.
#[derive(Default)]
pub struct Signals {
    /// A bell is in flight and has not been handled by the GUI yet.
    bell_pending: AtomicBool,
    /// The pane's progress (see `progress.rs`) and whether it changed since the GUI looked.
    progress: Mutex<(Option<crate::progress::Progress>, bool)>,
    /// The folder the shell reported last (`OSC 7`, see `osc7.rs`).
    cwd: Mutex<Option<crate::osc7::Reported>>,
    /// The session's own process (the shell), once started; [`NO_PROCESS`] before and for a
    /// session without one. Tells whether a report came while the shell was in front.
    shell_pid: AtomicU32,
    /// A title change the GUI has not taken yet (`Some(None)`: the title was reset). While one
    /// waits, newer changes replace it without another event (see `Session::take_title`).
    title: Mutex<Option<Option<String>>>,
    /// Bytes of input on their way to the PTY: handed to the event loop (or, for the terminal's
    /// answers, to the GUI) and not written yet (see [`MAX_BACKLOG`]).
    backlog: AtomicUsize,
    /// Bytes the program sent so far (not counting replayed output): a counter only, so the
    /// reader pays one atomic add per read. Plugins hear of it as sampled `output` events.
    output: AtomicU64,
    /// A plugin listens for prompt marks: only then they are kept (see [`MAX_MARKS`]).
    watch_marks: AtomicBool,
    /// Prompt marks the GUI has not taken yet, oldest first, at most [`MAX_MARKS`].
    marks: Mutex<std::collections::VecDeque<crate::osc133::Mark>>,
}

/// Most prompt marks that wait for the GUI; a program that prints marks in a loop loses the
/// oldest ones, not memory.
const MAX_MARKS: usize = 32;

impl Signals {
    /// Keeps a prompt mark for the GUI while a plugin listens, at most [`MAX_MARKS`] (the
    /// oldest go first).
    fn push_mark(&self, mark: crate::osc133::Mark) {
        if !self.watch_marks.load(Ordering::Relaxed) {
            return;
        }
        let mut marks = self
            .marks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if marks.len() >= MAX_MARKS {
            marks.pop_front();
        }
        marks.push_back(mark);
    }

    /// The title change waiting for the GUI.
    fn title_slot(&self) -> std::sync::MutexGuard<'_, Option<Option<String>>> {
        self.title
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Counts an answer of `len` bytes, unless more than [`MAX_BACKLOG`] bytes wait already
    /// (`false`: it is dropped).
    fn reserve(&self, len: usize) -> bool {
        self.backlog
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |queued| {
                (queued <= MAX_BACKLOG).then_some(queued.saturating_add(len))
            })
            .is_ok()
    }

    /// `len` counted bytes are gone: written to the PTY, or a question's reservation that its
    /// answer replaces.
    fn release(&self, len: usize) {
        let _ = self
            .backlog
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |queued| {
                Some(queued.saturating_sub(len))
            });
    }

    /// The progress and whether it changed (a panic elsewhere while it was held loses nothing
    /// that matters here).
    fn progress_slot(
        &self,
    ) -> std::sync::MutexGuard<'_, (Option<crate::progress::Progress>, bool)> {
        self.progress
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Listener {
    /// `len` bytes of new output were read (not for replayed output).
    pub fn output_read(&self, len: usize) {
        self.signals.output.fetch_add(len as u64, Ordering::Relaxed);
    }

    /// The shell integration sent `mark`: kept for the GUI while a plugin listens.
    pub fn mark_seen(&self, mark: crate::osc133::Mark) {
        if !self.replaying() {
            self.signals.push_mark(mark);
        }
    }

    /// The kept output of a held shell is being replayed.
    pub fn replaying(&self) -> bool {
        self.replaying.load(Ordering::Acquire)
    }

    /// A program reported its progress: kept for the GUI, which is woken if it changed.
    pub fn report_progress(&self, update: crate::progress::Update) {
        let changed = {
            let mut slot = self.signals.progress_slot();
            let next = update.apply(slot.0);
            let changed = next != slot.0;
            if changed {
                *slot = (next, true);
            }
            changed
        };
        if changed {
            self.send_event(Event::Wakeup);
        }
    }

    /// The shell reported its folder: kept for the GUI, which looks when it needs it (the file
    /// browser's following, see `modules/files/follow.rs`), so no event. Kept with whether the
    /// shell itself was in front of the terminal ([`shell_leads`]): a folder reported while ssh,
    /// mosh or any other program runs in the shell (or in a replay of kept output) replaces the
    /// last one but is never taken for a folder of this computer, also after that program ended.
    pub fn report_cwd(&self, cwd: crate::osc7::Cwd) {
        let pid = self.signals.shell_pid.load(Ordering::Acquire);
        let from_shell = !self.replaying() && shell_leads(pid);
        *self
            .signals
            .cwd
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(crate::osc7::Reported { cwd, from_shell });
    }

    /// `len` bytes of input were written to the PTY (see `tap::TapWriter`).
    pub fn input_written(&self, len: usize) {
        self.signals.release(len);
    }

    /// The title changed (`None`: reset): kept for the GUI, with an event only if no change
    /// waits already. A program that sets titles in a loop sends one event until the GUI took
    /// the latest title, not one per title.
    fn title_changed(&self, title: Option<String>) {
        let event = match &title {
            Some(title) => Event::Title(title.clone()),
            None => Event::ResetTitle,
        };
        let waiting = self.signals.title_slot().replace(title).is_some();
        if !waiting {
            let _ = self.tx.unbounded_send((self.id, event));
        }
    }

    /// Remembers the end of the child before the event goes out, so the GUI can
    /// tell an exit of the current session from a late one of a replaced session.
    /// The first report wins: `ChildExit` (with the status) comes before `Exit`.
    fn record_exit(&self, code: Option<i32>) {
        if let Ok(mut exit) = self.exit.lock() {
            exit.get_or_insert(code);
        }
    }
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match &event {
            Event::ChildExit(status) => self.record_exit(status.code()),
            Event::Exit => self.record_exit(None),
            _ => {}
        }
        // Old output replayed into a fresh terminal: never answers that would reach the shell
        // as input now, never bells of the past.
        if self.replaying()
            && matches!(
                event,
                Event::PtyWrite(_)
                    | Event::ColorRequest(..)
                    | Event::TextAreaSizeRequest(..)
                    | Event::Bell
            )
        {
            return;
        }
        match event {
            // Security: programs may neither read nor write the clipboard.
            Event::ClipboardStore(..) | Event::ClipboardLoad(..) => {}
            // Coalesce bells: a program ringing in a loop sends one until the GUI handled it.
            Event::Bell => {
                if !self.signals.bell_pending.swap(true, Ordering::AcqRel) {
                    let _ = self.tx.unbounded_send((self.id, Event::Bell));
                }
            }
            // Coalesce wakeups: with heavy output one redraw per pass is enough.
            Event::Wakeup => {
                if !self.wakeup_pending.swap(true, Ordering::AcqRel) {
                    let _ = self.tx.unbounded_send((self.id, Event::Wakeup));
                }
            }
            Event::Title(title) => self.title_changed(Some(title)),
            Event::ResetTitle => self.title_changed(None),
            // Answers to programs, counted until written (the GUI writes them with
            // `Session::write_answer`); dropped while too much input waits (see `MAX_BACKLOG`).
            Event::PtyWrite(text) => {
                // The core's answer to "which features?" (DA1): Sixel is announced (feature 4)
                // where the pane shows images, as programs such as lsix look for it.
                let text = if text == DA1 && self.images.allowed_now() {
                    DA1_SIXEL.to_owned()
                } else {
                    text
                };
                if self.signals.reserve(text.len()) {
                    let _ = self.tx.unbounded_send((self.id, Event::PtyWrite(text)));
                }
            }
            // Questions the GUI answers (through `Session::write_question_answer`), counted
            // with an estimate while they wait and dropped like answers.
            question @ (Event::ColorRequest(..) | Event::TextAreaSizeRequest(..)) => {
                if self.signals.reserve(QUESTION_RESERVE) {
                    let _ = self.tx.unbounded_send((self.id, question));
                }
            }
            other => {
                // Only fails if the GUI has already shut down.
                let _ = self.tx.unbounded_send((self.id, other));
            }
        }
    }
}

/// The terminal core's answer to DA1, and the same with Sixel.
const DA1: &str = "\x1b[?6c";
const DA1_SIXEL: &str = "\x1b[?6;4c";

/// One look at the screen for the input editor (see `Session::editor_look`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorLook {
    /// A full-screen program has the screen (the alternate screen is on).
    pub full_screen: bool,
    /// The marked prompt that waits for a command, if one does (never in full-screen mode).
    pub marked: Option<BlockId>,
    /// The text of the cursor's row up to the cursor, without blanks at either end.
    pub cursor_row: String,
}

/// Size of the grid in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.columns
    }
}

/// Where a jump between blocks went (see [`Session::jump_block`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Jump {
    /// The view scrolled.
    pub moved: bool,
    /// There was somewhere to go (a block, or the end after the last prompt).
    pub landed: bool,
    /// The block it went to, if its command runs or ran (`None`: the prompt that waits, or
    /// the end).
    pub block: Option<BlockId>,
}

/// A running shell together with its terminal state, or an idle terminal
/// without any process (see `Session::idle`).
pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    /// The PTY and its child; `None` for an idle session.
    io: Option<Io>,
    wakeup_pending: Arc<AtomicBool>,
    window_size: WindowSize,
    exit: Arc<Mutex<Option<Option<i32>>>>,
    /// The command blocks the shell integration reports (see `blocks.rs`).
    blocks: blocks::Shared,
    /// The images programs showed (see `graphics/`).
    images: graphics::Shared,
    /// Bells and progress reports waiting to be picked up.
    signals: Arc<Signals>,
    /// Where the PTY reader hands its bytes while the output is recorded (see `recorder.rs`).
    recorder_slot: Arc<recorder::Slot>,
    /// The recording of this session's output, while one runs (or has ended by itself).
    recording: Option<recorder::Recording>,
    /// Set when the event loop has ended (`None` for an idle session, see `tap::LoopEnd`).
    loop_ended: Option<Arc<AtomicBool>>,
    /// A session without a process whose far side wants the terminal's answers (a kept shell
    /// of a paired device; tmux answers its programs itself).
    answers: bool,
    /// Tests: every byte given to `write`, also for an idle session (see `take_sent`).
    #[cfg(test)]
    sent: Mutex<Vec<u8>>,
}

/// The far side of a session without a process (a tmux pane, see `tmux_link.rs`): what is
/// written to `peer` is the program's output, and what the session's input writes can be read
/// from `peer`. Closing `end` (or writing a byte to it) ends the session's event loop.
pub struct VirtualPort {
    pub peer: UnixStream,
    pub end: UnixStream,
    /// Restored old content about to be written to `peer` adds its length here first: it is
    /// shown but never recorded (see `TapReader`).
    pub restored: Arc<std::sync::atomic::AtomicUsize>,
}

/// `Io::child_pid` of a session without a local process (`Session::virtual_pane`): `/proc`
/// has nothing under it and `signal_group` refuses it, so every process lookup finds nothing.
const NO_PROCESS: u32 = 0;

/// The process side of a session.
struct Io {
    notifier: Notifier,
    child_pid: u32,
    /// A second handle on the PTY's master side, only to read the terminal modes (see
    /// `echo_hidden`). Closed once the event loop has ended, so it never keeps the PTY open
    /// after the child (programs that still hold the other side then see the hang-up).
    master: Mutex<Option<std::fs::File>>,
    /// The shell is held by the session service (`persist_daemon.rs`).
    held: Option<HeldHandle>,
}

impl Session {
    /// Like [`Session::start`], without more environment variables (tests).
    #[cfg(test)]
    pub fn new(
        id: PaneId,
        shell: Option<Shell>,
        working_directory: Option<PathBuf>,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
    ) -> io::Result<Self> {
        Self::start(id, shell, working_directory, size, cell, tx, options, &[])
    }

    /// Starts a shell in a PTY, optionally in a working directory. Without `shell`,
    /// `$SHELL` is used (fallback: the shell from the user database). `extra_env` adds
    /// environment variables for the program (the shell integration passes its settings this
    /// way, see `shellint.rs`).
    #[allow(
        clippy::too_many_arguments,
        reason = "few call sites that pass the values straight through; a parameter struct would only repeat the names"
    )]
    pub fn start(
        id: PaneId,
        shell: Option<Shell>,
        working_directory: Option<PathBuf>,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
        extra_env: &[(String, String)],
    ) -> io::Result<Self> {
        let scrollback_lines = options.scrollback_lines;
        let parts = new_term(id, size, tx, options);
        let pty_options = Options {
            shell: default_shell(shell).map(|shell| shell.to_tty()),
            env: child_env(extra_env),
            working_directory,
            ..Options::default()
        };
        let window_size = window_size(size, cell);
        let pty = crate::subprocess::retry_busy(|| tty::new(&pty_options, window_size, id))?;
        let child_pid = pty.child().id();
        // Without the handle a password prompt is only recognised by its text.
        let master = pty.file().try_clone().ok();
        Self::run(
            PtyBackend::Local(pty),
            Started {
                child_pid,
                master,
                held: None,
            },
            parts,
            window_size,
            cell,
            scrollback_lines,
        )
    }

    /// Like [`Session::start`], with the shell held by the session service (`link`): it keeps
    /// running when the window goes away (see `persist_daemon.rs`).
    #[allow(
        clippy::too_many_arguments,
        reason = "the same values as `Session::start`, plus the service"
    )]
    pub fn start_held(
        id: PaneId,
        shell: Option<Shell>,
        working_directory: Option<PathBuf>,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
        extra_env: &[(String, String)],
        link: &Link,
    ) -> io::Result<Self> {
        let scrollback_lines = options.scrollback_lines;
        let shell = default_shell(shell);
        // The service runs in `/`: a shell without a folder starts where Patina was started.
        let cwd = working_directory
            .or_else(|| std::env::current_dir().ok())
            .filter(|dir| dir.is_absolute())
            .and_then(|dir| dir.to_str().map(str::to_owned));
        let mut env: Vec<(String, String)> = child_env(extra_env).into_iter().collect();
        env.sort();
        let req = crate::persist_proto::SpawnRequest {
            program: shell.as_ref().map(|shell| shell.program.clone()),
            args: shell.map(|shell| shell.args).unwrap_or_default(),
            cwd,
            env,
            size: winsize(size, cell),
        };
        let conn = link.spawn(&req)?;
        let parts = new_term(id, size, tx, options);
        Self::held(conn, parts, window_size(size, cell), cell, scrollback_lines)
    }

    /// A pane for the shell `held` the session service kept: its kept output is replayed into
    /// the fresh terminal, then the live output follows.
    pub fn attach(
        id: PaneId,
        held: u64,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
        link: &Link,
    ) -> io::Result<Self> {
        let scrollback_lines = options.scrollback_lines;
        let conn = link.attach(held, winsize(size, cell))?;
        let parts = new_term(id, size, tx, options);
        Self::held(conn, parts, window_size(size, cell), cell, scrollback_lines)
    }

    fn held(
        mut conn: HeldConn,
        parts: NewTerm,
        window_size: WindowSize,
        cell: (u16, u16),
        scrollback_lines: usize,
    ) -> io::Result<Self> {
        let child_pid = conn.pid;
        let master = conn.master.take();
        let (pty, handle) = HeldPty::new(conn, parts.1.replaying.clone())?;
        Self::run(
            PtyBackend::Held(pty),
            Started {
                child_pid,
                master,
                held: Some(handle),
            },
            parts,
            window_size,
            cell,
            scrollback_lines,
        )
    }

    /// Runs the event loop of a started PTY (local or held).
    fn run(
        pty: PtyBackend,
        started: Started,
        parts: NewTerm,
        window_size: WindowSize,
        cell: (u16, u16),
        scrollback_lines: usize,
    ) -> io::Result<Self> {
        let (term, listener, wakeup_pending, exit, images, signals) = parts;
        let Started {
            child_pid,
            master,
            held,
        } = started;
        images.set_child(child_pid);
        images.set_cell(cell.0, cell.1);
        signals.shell_pid.store(child_pid, Ordering::Release);

        let blocks = blocks::shared();
        blocks::lock(&blocks).set_scrollback(scrollback_lines);
        let wake = listener.clone();
        let recorder_slot = recorder::Slot::new(move || wake.send_event(Event::Wakeup));
        let loop_ended = Arc::new(AtomicBool::new(false));
        let wake = listener.clone();
        let end = LoopEnd::new(loop_ended.clone(), move || wake.send_event(Event::Wakeup));
        let tap = TapPty::new(
            pty,
            term.clone(),
            blocks.clone(),
            images.clone(),
            listener.clone(),
            recorder_slot.clone(),
            end,
        )?;
        // Draining on exit keeps the last output of a program that ends (such as
        // ssh's "Connection closed") for a pane that stays open afterwards.
        let event_loop = EventLoop::new(term.clone(), listener, tap, true, false)?;
        let notifier = Notifier(event_loop.channel());
        // The thread ends with Msg::Shutdown (see Drop) or when the shell exits, and reports
        // its end itself (`loop_ended`). It is not joined: its result, the PTY, is dropped
        // when it ends.
        drop(event_loop.spawn());

        Ok(Self {
            term,
            io: Some(Io {
                notifier,
                child_pid,
                master: Mutex::new(master),
                held,
            }),
            wakeup_pending,
            window_size,
            exit,
            blocks,
            images,
            signals,
            recorder_slot,
            recording: None,
            loop_ended: Some(loop_ended),
            answers: false,
            #[cfg(test)]
            sent: Mutex::new(Vec::new()),
        })
    }

    /// The id of the shell in the session service, for a held one.
    pub fn held_id(&self) -> Option<u64> {
        self.io.as_ref()?.held.as_ref().map(HeldHandle::id)
    }

    /// Lets go of a held shell now: it keeps running in the service (`Detach`) or ends
    /// (`Kill`). Nothing for a local shell, whose end comes with the pane.
    pub fn release(&self, how: Release) {
        if let Some(held) = self.io.as_ref().and_then(|io| io.held.as_ref()) {
            held.release(how);
        }
    }

    /// A terminal of the given size without a process or PTY: it shows an empty
    /// screen, takes no input (`write` does nothing) and never reports an exit.
    /// Used for panes that wait to be connected.
    pub fn idle(
        id: PaneId,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
    ) -> Self {
        let (term, _listener, wakeup_pending, exit, images, signals) =
            new_term(id, size, tx, options);
        Self {
            term,
            io: None,
            wakeup_pending,
            window_size: window_size(size, cell),
            exit,
            blocks: blocks::shared(),
            images,
            signals,
            recorder_slot: recorder::Slot::new(|| {}),
            recording: None,
            loop_ended: None,
            answers: false,
            #[cfg(test)]
            sent: Mutex::new(Vec::new()),
        }
    }

    /// A terminal whose "PTY" is one end of a socket pair, without any process: a tmux pane
    /// (see `tmux_link.rs`). Output, blocks, recordings and images work as for a PTY; the
    /// size is only the terminal's (the far side decides it), and the terminal's answers to
    /// queries are dropped (tmux answers the program itself; a second answer would land in
    /// its input). No PTY device, no termios; the sockets are close-on-exec.
    pub fn virtual_pane(
        id: PaneId,
        size: GridSize,
        cell: (u16, u16),
        tx: UnboundedSender<(PaneId, Event)>,
        options: TermOptions,
    ) -> io::Result<(Self, VirtualPort)> {
        let scrollback_lines = options.scrollback_lines;
        let (term, listener, wakeup_pending, exit, images, signals) =
            new_term(id, size, tx, options);
        let (ours, peer) = UnixStream::pair()?;
        let (our_end, end) = UnixStream::pair()?;
        let restored = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        images.set_cell(cell.0, cell.1);
        let blocks = blocks::shared();
        blocks::lock(&blocks).set_scrollback(scrollback_lines);
        let wake = listener.clone();
        let recorder_slot = recorder::Slot::new(move || wake.send_event(Event::Wakeup));
        let loop_ended = Arc::new(AtomicBool::new(false));
        let wake = listener.clone();
        let loop_end = LoopEnd::new(loop_ended.clone(), move || wake.send_event(Event::Wakeup));
        let tap = TapPty::new(
            PtyBackend::Virtual(VirtualEnd::new(ours, our_end, restored.clone())?),
            term.clone(),
            blocks.clone(),
            images.clone(),
            listener.clone(),
            recorder_slot.clone(),
            loop_end,
        )?;
        let event_loop = EventLoop::new(term.clone(), listener, tap, true, false)?;
        let notifier = Notifier(event_loop.channel());
        drop(event_loop.spawn());
        let session = Self {
            term,
            io: Some(Io {
                notifier,
                child_pid: NO_PROCESS,
                master: Mutex::new(None),
                held: None,
            }),
            wakeup_pending,
            window_size: window_size(size, cell),
            exit,
            blocks,
            images,
            signals,
            recorder_slot,
            recording: None,
            loop_ended: Some(loop_ended),
            answers: false,
            #[cfg(test)]
            sent: Mutex::new(Vec::new()),
        };
        Ok((
            session,
            VirtualPort {
                peer,
                end,
                restored,
            },
        ))
    }

    /// The terminal's answers to queries go to the far side of this session without a process
    /// (`virtual_pane`), as a PTY's would.
    pub fn answer_queries(&mut self) {
        self.answers = true;
    }

    /// Whether this is a session without a process (`virtual_pane`).
    pub fn is_virtual(&self) -> bool {
        self.io
            .as_ref()
            .is_some_and(|io| io.child_pid == NO_PROCESS)
    }

    /// Tests: the bytes given to `write` since the last call.
    #[cfg(test)]
    pub fn take_sent(&self) -> Vec<u8> {
        std::mem::take(
            &mut *self
                .sent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Whether a process runs (or ran) in this session, so it holds a PTY; `false` for an
    /// idle one.
    pub fn has_process(&self) -> bool {
        self.io.is_some()
    }

    /// `None` while the child runs (and always for an idle session); after it
    /// ended, its exit code (`None` inside when it was killed by a signal or the
    /// status is unknown).
    pub fn exit(&self) -> Option<Option<i32>> {
        self.exit.lock().ok().and_then(|exit| *exit)
    }

    /// Sends `signal` to the process group of the child: the child leads its own session and
    /// group (the PTY makes it so), and the programs it started stay in that group (such as the
    /// helper ssh of a jump host). `false` for an idle session, after the child ended, or when
    /// the signal could not be sent.
    pub fn signal_group(&self, signal: i32) -> bool {
        let Some(io) = &self.io else {
            return false;
        };
        let Ok(pid) = libc::pid_t::try_from(io.child_pid) else {
            return false;
        };
        // Never a group the child does not lead any more (its id may be reused after its end),
        // never this process or all processes.
        if pid <= 1 || self.exit().is_some() {
            return false;
        }
        // SAFETY: kill only sends a signal; a negative id names the child's own process group.
        unsafe { libc::kill(-pid, signal) == 0 }
    }

    /// The id of the child process (`None` for an idle session).
    pub fn child_pid(&self) -> Option<u32> {
        self.io.as_ref().map(|io| io.child_pid)
    }

    /// The event loop ended without reporting an exit (it panicked, or the PTY failed): the
    /// pane would stay on screen with nobody reading or writing. The exit is then recorded, so
    /// the pane can end like one whose process exited, and `true` is returned once. The loop's
    /// end sends a wake-up, so this is asked when one is handled (after `wakeup_handled`).
    pub fn take_dead_loop(&self) -> bool {
        let ended = self
            .loop_ended
            .as_ref()
            .is_some_and(|ended| ended.load(Ordering::Acquire));
        let dead = ended && self.io.is_some() && self.exit().is_none();
        if dead {
            if let Ok(mut exit) = self.exit.lock() {
                exit.get_or_insert(None);
            }
        }
        dead
    }

    /// Test hook: the event loop counts as ended from now on.
    #[cfg(test)]
    pub fn simulate_dead_loop(&mut self) {
        self.loop_ended = Some(Arc::new(AtomicBool::new(true)));
    }

    /// Applies new options to the running session: a smaller history drops the
    /// oldest lines right away.
    pub fn set_options(&self, options: TermOptions) {
        let mut term = self.term.lock();
        term.set_options(options.config());
        blocks::lock(&self.blocks).set_scrollback(options.scrollback_lines);
        drop(term);
        self.images.set_policy(options.images);
    }

    /// The pane was opened for a host: its images follow the setting for ssh panes.
    pub fn set_remote(&self, remote: bool) {
        self.images.set_remote(remote);
    }

    /// The images of this session (lock order: the terminal first).
    pub fn images(&self) -> &graphics::Shared {
        &self.images
    }

    /// Whether this session's output can be recorded (it has a process).
    pub fn can_record(&self) -> bool {
        self.io.is_some()
    }

    /// Whether the output is being recorded (a recording that has failed counts until it is stopped).
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Starts the evidence log of this session's output into `out`, beginning with `header`
    /// (see `evidence::format`). Fails for an idle session or while a recording exists.
    pub fn start_recording(
        &mut self,
        out: Box<dyn recorder::Output>,
        header: crate::modules::case::evidence::format::Header,
    ) -> io::Result<()> {
        if self.io.is_none() || self.recording.is_some() {
            return Err(io::Error::other("cannot record"));
        }
        let alt_screen = self.term.lock().mode().contains(TermMode::ALT_SCREEN);
        self.recording = Some(recorder::start(
            &self.recorder_slot,
            out,
            header,
            alt_screen,
        )?);
        Ok(())
    }

    /// Tells a running recording who and where the pane is now (renamed, connected).
    pub fn recording_context(&self, context: crate::modules::case::evidence::Context) {
        if self.recording.is_some() {
            self.recorder_slot.context(context);
        }
    }

    /// Adds a note to a running recording (a runbook step was sent to this pane).
    pub fn recording_note(&self, text: String) {
        if self.recording.is_some() {
            self.recorder_slot.note(text);
        }
    }

    /// The output capture of the broadcast comparison (see `capture.rs`).
    pub fn capture(&self) -> &crate::capture::Tap {
        &self.recorder_slot.capture
    }

    /// The recording ended by itself (disk full, output too fast): why. The recording is still to be stopped.
    pub fn recording_failure(&self) -> Option<String> {
        self.recording
            .as_ref()
            .and_then(recorder::Recording::failure)
    }

    /// Tells the recording to finish without waiting for it; `stop_recording` then waits.
    pub fn signal_stop_recording(&self) {
        if let Some(recording) = &self.recording {
            recording.signal_stop();
        }
    }

    /// Ends the recording and finishes its file. `Some(reason)` inside if it had failed.
    pub fn stop_recording(&mut self) -> Option<Option<String>> {
        self.recording.take().map(recorder::Recording::stop)
    }

    /// The command blocks of this session.
    pub fn blocks(&self) -> &blocks::Shared {
        &self.blocks
    }

    /// Commands that finished since the last call (needs the shell integration).
    pub fn take_finished(&self) -> Vec<FinishedBlock> {
        blocks::lock(&self.blocks).take_finished()
    }

    /// Enter at a prompt the shell integration did not mark (found by its `user@host`): the
    /// guessed block of that prompt starts its command now (see `Blocks::record_estimated`).
    /// Returns whether it did.
    pub fn estimate_command_start(&self, at: std::time::Instant) -> bool {
        let term = self.term.lock();
        blocks::lock(&self.blocks).record_estimated(&term, blocks::Estimate::Command, at)
    }

    /// Enter at the newest prompt: the line the line buffer knows for sure was submitted
    /// (see `Blocks::note_submitted`).
    pub fn note_submitted(&self, line: Option<&str>) {
        blocks::lock(&self.blocks).note_submitted(line);
    }

    /// Whether the keys that jump between prompts apply: marks exist and no
    /// full-screen program has the screen.
    pub fn can_jump_prompts(&self) -> bool {
        let term = self.term.lock();
        !term.mode().contains(TermMode::ALT_SCREEN) && !blocks::lock(&self.blocks).is_empty()
    }

    /// Whether any block of this session failed and no full-screen program has the screen
    /// (the keys that jump to failed commands apply).
    pub fn has_failed_blocks(&self) -> bool {
        self.with_main_blocks(|_, blocks| blocks.has_failed())
            .unwrap_or(false)
    }

    /// `ask` with the blocks brought up to date with the terminal; `None` while a full-screen
    /// program has the screen.
    fn with_main_blocks<R>(
        &self,
        ask: impl FnOnce(&Term<Listener>, &mut blocks::Blocks) -> R,
    ) -> Option<R> {
        let term = self.term.lock();
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let mut blocks = blocks::lock(&self.blocks);
        blocks.sync(&term);
        Some(ask(&term, &mut blocks))
    }

    /// Scrolls so that the previous or next prompt (relative to the first visible line)
    /// is at the top; after the last prompt it goes to the end. Returns whether the
    /// view moved.
    #[cfg(test)]
    pub fn jump_prompt(&self, forward: bool) -> bool {
        self.jump_block(forward, false, None).moved
    }

    /// Scrolls so that the previous or next block's prompt is at the top, counted from the
    /// `selected` block while it is in view, else from the first visible line; `only_failed`:
    /// the previous or next failed one (the previous one counted from the last visible line).
    /// Past the last prompt (not for failed ones) it goes to the end.
    pub fn jump_block(&self, forward: bool, only_failed: bool, selected: Option<BlockId>) -> Jump {
        let mut term = self.term.lock();
        let mut blocks = blocks::lock(&self.blocks);
        blocks.sync(&term);
        let top = blocks.viewport_top(&term);
        // "Previous failed command" without a selection finds the newest one in view first.
        let from_end = only_failed && !forward;
        let from = blocks.jump_origin(top, term.screen_lines(), selected, from_end);
        let current = term.grid().display_offset() as i64;
        let (offset, block) = match blocks.jump_target(from, forward, only_failed) {
            // The line number is negative in the history: the offset that puts it on the first row.
            Some((abs, id)) => (
                (-blocks.grid_line(abs)).clamp(0, term.history_size() as i64),
                // A prompt that waits for a command is no block to act on.
                blocks
                    .get(id)
                    .filter(|block| block.state() != blocks::State::Prompt)
                    .map(|block| block.id),
            ),
            None if forward && !only_failed => (0, None),
            None => return Jump::default(),
        };
        term.scroll_display(Scroll::Delta((offset - current) as i32));
        Jump {
            moved: offset != current,
            landed: true,
            block,
        }
    }

    /// Scrolls so that block `id`'s prompt is on the first row (the timeline's jump); false
    /// when the block is gone (it left the scrollback) or a full-screen program has the screen.
    pub fn scroll_to_block(&self, id: BlockId) -> bool {
        let mut term = self.term.lock();
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        let mut blocks = blocks::lock(&self.blocks);
        blocks.sync(&term);
        let Some(line) = blocks.get(id).map(|block| block.prompt_line) else {
            return false;
        };
        let offset = (-blocks.grid_line(line)).clamp(0, term.history_size() as i64);
        let current = term.grid().display_offset() as i64;
        term.scroll_display(Scroll::Delta((offset - current) as i32));
        true
    }

    /// What the header of a block shows (see `Blocks::header_info`). The outer `None`: the
    /// PTY thread holds the terminal right now (drawing never waits for it).
    pub fn block_header(&self, id: BlockId) -> Option<Option<blocks::HeaderInfo>> {
        let term = self.term.try_lock_unfair()?;
        Some(blocks::lock(&self.blocks).header_info(&term, id))
    }

    /// The newest block whose command finished, if no full-screen program has the screen.
    pub fn newest_finished_block(&self) -> Option<BlockId> {
        self.with_main_blocks(|_, blocks| blocks.newest_finished())
            .flatten()
    }

    /// The newest block while the shell integration marked it and its command has not ended
    /// (see `Blocks::open_marked`).
    pub fn open_marked_block(&self) -> Option<BlockId> {
        blocks::lock(&self.blocks).open_marked()
    }

    /// Whether the shell can take a command now as far as the screen shows: `None` while a
    /// full-screen program has it, else whether a prompt the shell integration marked waits
    /// with the cursor on its line (not below it, at a continuation prompt such as PS2 after
    /// an open quote, which the integration does not mark).
    pub fn marked_prompt_waits(&self) -> Option<bool> {
        self.with_main_blocks(|term, blocks| {
            blocks
                .open_prompt(term)
                .is_some_and(|open| open.last == term.grid().cursor.point.line.0)
        })
    }

    /// What the input editor's gate reads from the screen (see `editor_app.rs`), in one look and
    /// without waiting for the PTY thread: `None` while it holds the terminal.
    pub fn editor_look(&self) -> Option<EditorLook> {
        let term = self.term.try_lock_unfair()?;
        let full_screen = term.mode().contains(TermMode::ALT_SCREEN);
        let marked = if full_screen {
            None
        } else {
            blocks::lock(&self.blocks)
                .open_prompt(&term)
                .map(|open| open.id)
        };
        let grid = term.grid();
        let point = grid.cursor.point;
        let columns = point.column.0.min(grid.columns());
        let cursor_row = row_text(&grid[point.line], columns, false)
            .trim()
            .to_owned();
        Some(EditorLook {
            full_screen,
            marked,
            cursor_row,
        })
    }

    /// The block of the marked prompt that waits for a command, if one does.
    pub fn open_prompt_block(&self) -> Option<BlockId> {
        self.with_main_blocks(|term, blocks| blocks.open_prompt(term).map(|open| open.id))
            .flatten()
    }

    /// The command of a block as typed (read from the grid).
    pub fn block_command(&self, id: BlockId) -> Option<String> {
        self.block_typed(id).map(|typed| typed.text)
    }

    /// The command of a block as typed and whether that is known for sure (see `blocks::Typed`).
    pub fn block_typed(&self, id: BlockId) -> Option<blocks::Typed> {
        let term = self.term.lock();
        blocks::lock(&self.blocks).typed(&term, id)
    }

    /// The text of a block's own prompt, while it is in the grid (see `Blocks::prompt_text`).
    pub fn block_prompt(&self, id: BlockId) -> Option<String> {
        let term = self.term.lock();
        blocks::lock(&self.blocks).prompt_text(&term, id)
    }

    /// When a block's command started (wall clock), how long it ran and its exit code, as far
    /// as they are known.
    pub fn block_facts(
        &self,
        id: BlockId,
    ) -> Option<(
        Option<std::time::SystemTime>,
        Option<std::time::Duration>,
        Option<i32>,
    )> {
        let blocks = blocks::lock(&self.blocks);
        let block = blocks.get(id)?;
        Some((block.started_wall, block.duration(), block.exit))
    }

    /// Whether a finished block has output that is still in the grid (its output entries).
    pub fn block_has_output(&self, id: BlockId) -> bool {
        self.block_output(id, 1).is_some()
    }

    /// The plain output of a finished block, and whether it was cut at `cap` bytes.
    pub fn block_output(&self, id: BlockId, cap: usize) -> Option<(String, bool)> {
        let term = self.term.lock();
        blocks::lock(&self.blocks).output_text(&term, id, cap)
    }

    /// The `nth` newest finished command (0 is the newest): what was typed, its exit code and
    /// its output cut at `cap` bytes (and whether it was). `None` without such a block, and
    /// while a full-screen program has the screen.
    pub fn finished_command(
        &self,
        nth: usize,
        cap: usize,
    ) -> Option<(String, Option<i32>, String, bool)> {
        let term = self.term.lock();
        let mut blocks = blocks::lock(&self.blocks);
        let id = blocks
            .iter()
            .rev()
            .filter(|block| block.state() == blocks::State::Finished)
            .nth(nth)?
            .id;
        let exit = blocks.get(id)?.exit;
        let command = blocks.typed(&term, id)?.text;
        let (output, cut) = blocks.output_text(&term, id, cap).unwrap_or_default();
        Some((command, exit, output, cut))
    }

    /// Selects the output of a finished block like a mouse selection would.
    pub fn select_block_output(&self, id: BlockId) -> bool {
        let mut term = self.term.lock();
        blocks::lock(&self.blocks).select_output(&mut term, id)
    }

    /// Sends bytes (keyboard input, paste) to the shell.
    /// Does nothing for an idle session.
    pub fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        #[cfg(test)]
        self.sent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(&bytes);
        if let Some(io) = &self.io {
            self.signals
                .backlog
                .fetch_add(bytes.len(), Ordering::AcqRel);
            io.notifier.notify(bytes);
        }
    }

    /// Sends an answer of the terminal (`Event::PtyWrite`) to the program; the listener
    /// counted it already (see [`MAX_BACKLOG`]).
    pub fn write_answer(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        if let Some(io) = &self.io {
            if io.child_pid == NO_PROCESS && !self.answers {
                // tmux answers its programs itself (see `virtual_pane`).
                let bytes: std::borrow::Cow<'static, [u8]> = bytes.into();
                self.signals.release(bytes.len());
                return;
            }
            io.notifier.notify(bytes);
        }
    }

    /// Sends the GUI's answer to a colour or size question; the listener counted
    /// `QUESTION_RESERVE` bytes for the question, which the answer's own length replaces.
    pub fn write_question_answer(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        self.signals.release(QUESTION_RESERVE);
        if !self.is_virtual() || self.answers {
            self.write(bytes);
        }
    }

    /// The latest title change a program made since the last call (`Some(None)`: reset), if
    /// any; the GUI takes it when it handles `Event::Title` or `Event::ResetTitle`.
    pub fn take_title(&self) -> Option<Option<String>> {
        self.signals.title_slot().take()
    }

    /// Reports a new size to the terminal state and the PTY.
    pub fn resize(&mut self, size: GridSize, cell: (u16, u16)) {
        self.resize_watched(size, cell, |_, _| {});
    }

    /// Like [`Session::resize`]; `look` sees the terminal right before (`false`) and right
    /// after (`true`) the resize, which keeps it locked in between: no output comes between
    /// the two looks.
    pub fn resize_watched(
        &mut self,
        size: GridSize,
        cell: (u16, u16),
        mut look: impl FnMut(&Term<Listener>, bool),
    ) {
        self.window_size = window_size(size, cell);
        {
            let mut term = self.term.lock();
            look(&term, false);
            term.resize(size);
            look(&term, true);
        }
        if let Some(io) = &mut self.io {
            io.notifier.on_resize(self.window_size);
        }
    }

    /// Current working directory of the shell (for new panes), if it can be determined.
    pub fn working_directory(&self) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{}/cwd", self.io.as_ref()?.child_pid)).ok()
    }

    /// Command line of the foreground process group of the PTY (for example an
    /// `ssh` started in the shell), or of the shell itself when nothing else runs.
    /// Reads `tpgid` from `/proc/<shell>/stat`, then `/proc/<tpgid>/cmdline`; for a pipeline
    /// also the other members of the group, and an ssh or tsh among them wins (see
    /// [`foreground_argv`]). `None` if the processes are gone or the files cannot be read.
    pub fn foreground_command(&self) -> Option<Vec<String>> {
        foreground_argv(self.io.as_ref()?.child_pid)
    }

    /// Current size in cells and pixels.
    pub fn window_size(&self) -> WindowSize {
        self.window_size
    }

    /// The GUI has handled the last wakeup; the next one may be reported again.
    pub fn wakeup_handled(&self) {
        // A swap, not a store: it reads the flag the listener set and so sees everything set
        // before that wake-up (such as `loop_ended`), even when that wake-up was not sent
        // because an earlier one was still pending.
        self.wakeup_pending.swap(false, Ordering::AcqRel);
        // The loop's end sends a wake-up: the second handle on the PTY goes with it.
        if self
            .loop_ended
            .as_ref()
            .is_some_and(|ended| ended.load(Ordering::Acquire))
        {
            if let Some(io) = &self.io {
                io.master
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take();
            }
        }
    }

    /// Whether the program in the pane reads a line without showing it, as `sudo`, `su`,
    /// `passwd` and ssh's own password prompt do: the PTY's modes have echo off but line
    /// editing (canonical mode) on. A shell with line editing (readline) or a program in raw
    /// mode (ssh while connected, vim) has both off; for a password prompt on the far side of
    /// ssh only the prompt's text can tell (see `cursor_row_text`). `false` when the modes
    /// cannot be read (an idle session, the process ended).
    pub fn echo_hidden(&self) -> bool {
        let Some(io) = &self.io else {
            return false;
        };
        let master = io
            .master
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(file) = master.as_ref() else {
            return false;
        };
        let mut modes = std::mem::MaybeUninit::<libc::termios>::uninit();
        // SAFETY: `tcgetattr` on a file descriptor `file` owns and keeps open for the call; it
        // writes a whole `termios` into `modes` when it returns 0 (on Linux the master side
        // reports the modes of the PTY).
        if unsafe { libc::tcgetattr(file.as_raw_fd(), modes.as_mut_ptr()) } != 0 {
            return false;
        }
        // SAFETY: initialised by the successful call above.
        let modes = unsafe { modes.assume_init() };
        modes.c_lflag & libc::ECHO == 0 && modes.c_lflag & libc::ICANON != 0
    }

    /// Writes a password from the keyring straight to the PTY's master side (see
    /// `modules/filler/app.rs`): not through the event loop's queue, whose copy of the bytes is
    /// freed without being overwritten, and past everything that sees typed input (line buffer,
    /// broadcast, histories, the test record of [`Session::write`]). `false` when it could not
    /// be written whole (an idle or virtual session, a full PTY).
    pub fn write_secret(&self, bytes: &[u8]) -> bool {
        use std::io::Write;
        let Some(io) = &self.io else {
            return false;
        };
        let master = io
            .master
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(mut file) = master.as_ref() else {
            return false;
        };
        file.write_all(bytes).is_ok()
    }

    /// Whether the session's own process (the shell) is the foreground process group of the
    /// PTY, read with one `tcgetpgrp` on the master side. `None` when it cannot be told (an
    /// idle session, the process ended).
    pub fn shell_in_front(&self) -> Option<bool> {
        let io = self.io.as_ref()?;
        let master = io
            .master
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file = master.as_ref()?;
        // SAFETY: `tcgetpgrp` only reads; `file` stays open for the call.
        let group = unsafe { libc::tcgetpgrp(file.as_raw_fd()) };
        let shell = libc::pid_t::try_from(io.child_pid).ok()?;
        (group > 0).then_some(group == shell)
    }

    /// Whether what is in front of the PTY may show another computer: `false` only while the
    /// session's own process (the shell) is in front, or the programs in front can be read and
    /// none of them is a remote one (`hosts::is_remote_command`: ssh, mosh, et, telnet,
    /// `docker exec`, `kubectl exec`, tmux …). Without a process, or when the foreground
    /// cannot be read, it fails closed (`true`).
    pub fn foreground_remote(&self) -> bool {
        let Some(io) = self.io.as_ref() else {
            return true;
        };
        if io.child_pid == NO_PROCESS {
            return true;
        }
        if self.shell_in_front() == Some(true) {
            return false;
        }
        let argvs = foreground_argvs(io.child_pid);
        argvs.is_empty()
            || argvs
                .iter()
                .any(|argv| crate::hosts::is_remote_command(argv))
    }

    /// The foreground process group of the PTY when it is not the session's own process (a
    /// command the shell runs, such as `sleep` in the shell), with the command lines of its
    /// members, leader first (as [`foreground_argvs`], for this group). `None` when the shell
    /// itself is in front, the session has no process or has ended, or nothing can be read.
    pub fn foreground_group(&self) -> Option<(u32, Vec<Vec<String>>)> {
        let child = self.io.as_ref()?.child_pid;
        if self.exit().is_some() {
            return None;
        }
        let stat = std::fs::read_to_string(format!("/proc/{child}/stat")).ok()?;
        let pgid = foreground_pgid(&stat).filter(|&pgid| pgid > 1 && pgid != child)?;
        let mut argvs: Vec<Vec<String>> = read_cmdline(pgid).into_iter().collect();
        argvs.extend(
            group_members(child, pgid)
                .into_iter()
                .filter_map(read_cmdline),
        );
        Some((pgid, argvs))
    }

    /// The GUI has handled the last bell; the next one may be reported again.
    pub fn bell_handled(&self) {
        self.signals.bell_pending.store(false, Ordering::Release);
    }

    /// Bytes of output so far (a counter that only grows, wrapping aside).
    pub fn output_total(&self) -> u64 {
        self.signals.output.load(Ordering::Relaxed)
    }

    /// Keep prompt marks for [`Session::take_marks`] (`true`) or drop them (`false`).
    pub fn watch_marks(&self, on: bool) {
        let was = self.signals.watch_marks.swap(on, Ordering::Relaxed);
        if was && !on {
            self.signals
                .marks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
    }

    /// The prompt marks seen since the last call, oldest first (at most [`MAX_MARKS`]).
    pub fn take_marks(&self) -> Vec<crate::osc133::Mark> {
        let mut marks = self
            .signals
            .marks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        marks.drain(..).collect()
    }

    /// The progress a program reported, if it changed since the last call (`Some(None)`: it
    /// was cleared).
    pub fn take_progress(&self) -> Option<Option<crate::progress::Progress>> {
        let mut slot = self.signals.progress_slot();
        std::mem::take(&mut slot.1).then_some(slot.0)
    }

    /// The folder the shell reported last with `OSC 7`, if it ever did (untrusted, like all
    /// output: see `osc7.rs`), and whether the shell itself was in front then.
    pub fn reported_cwd(&self) -> Option<crate::osc7::Reported> {
        self.signals
            .cwd
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    #[cfg(test)]
    /// Tests: the program sent `len` bytes and the shell `mark`.
    pub fn output_for_test(&self, len: usize, mark: Option<crate::osc133::Mark>) {
        self.signals.output.fetch_add(len as u64, Ordering::Relaxed);
        if let Some(mark) = mark {
            self.signals.push_mark(mark);
        }
    }

    #[cfg(test)]
    /// Tests: `cwd` was reported with OSC 7, by the shell itself in front (`from_shell`) or
    /// by a program run in it.
    pub fn report_cwd_for_test(&self, cwd: crate::osc7::Cwd, from_shell: bool) {
        *self
            .signals
            .cwd
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(crate::osc7::Reported { cwd, from_shell });
    }

    /// Forgets the progress (the command ended, or the extra was switched off).
    pub fn clear_progress(&self) {
        *self.signals.progress_slot() = (None, false);
    }

    /// The name of the program in the foreground of the PTY when it is not the session's own
    /// process (the shell, or the program a host pane was started with): `Some(name)` while,
    /// say, `vim` or `sleep` runs in the shell. Read from `/proc` (the terminal's foreground
    /// process group, then its `comm`); `None` when the shell itself is in front, the
    /// session has no process, or nothing can be read.
    pub fn foreground_job(&self) -> Option<String> {
        let child = self.io.as_ref()?.child_pid;
        let stat = std::fs::read_to_string(format!("/proc/{child}/stat")).ok()?;
        let pgid = foreground_pgid(&stat)?;
        if pgid == child {
            return None;
        }
        let read_comm = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/comm")).ok();
        // The leader of a pipeline may have ended while the rest still runs.
        let comm = read_comm(pgid)
            .or_else(|| group_members(child, pgid).into_iter().find_map(read_comm))
            .unwrap_or_default();
        Some(job_name(&comm))
    }

    /// Scrolls the view (positive = into the history, negative = towards the end).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Jumps to the bottom (current output).
    pub fn scroll_to_bottom(&self) {
        self.term.lock().scroll_display(Scroll::Bottom);
    }

    /// Current terminal modes (mouse, cursor keys, paste mode, ...).
    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Starts a selection.
    pub fn start_selection(&self, kind: SelectionType, point: Point, side: Side) {
        self.term.lock().selection = Some(Selection::new(kind, point, side));
    }

    /// Moves the end of the current selection.
    /// Scrolls the history by `lines` (positive: towards older lines) while a selection is
    /// dragged past the edge of the pane, and moves the end of the selection to the row at that
    /// edge, in `column`.
    pub fn drag_scroll(&self, lines: i32, column: usize, side: Side) {
        let mut term = self.term.lock();
        term.scroll_display(Scroll::Delta(lines));
        let offset = term.grid().display_offset() as i32;
        let row = if lines > 0 {
            0
        } else {
            term.screen_lines() as i32 - 1
        };
        let column = Column(column.min(term.columns().saturating_sub(1)));
        if let Some(selection) = &mut term.selection {
            selection.update(Point::new(Line(row - offset), column), side);
        }
    }

    pub fn update_selection(&self, point: Point, side: Side) {
        if let Some(selection) = &mut self.term.lock().selection {
            selection.update(point, side);
        }
    }

    /// Selects everything: from the start of the scrollback to the end of the screen.
    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let start = Point::new(term.topmost_line(), Column(0));
        let end = Point::new(term.bottommost_line(), term.last_column());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// Whether something is selected (the range is not empty). Cheap: unlike
    /// `selection_text` it does not build the text, which for a large selection is megabytes.
    #[cfg(test)]
    pub fn has_selection(&self) -> bool {
        let term = self.term.lock();
        term.selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
            .is_some()
    }

    /// Whether the selection holds something to copy: a cell that is not blank (an
    /// empty cell, a space). Like `has_selection` it builds no text and stops at the
    /// first such cell, so it is cheap enough for every menu that opens.
    pub fn has_copyable_selection(&self) -> bool {
        let term = self.term.lock();
        let Some(range) = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(&term))
        else {
            return false;
        };
        let grid = term.grid();
        let columns = grid.columns();
        (range.start.line.0..=range.end.line.0).any(|line| {
            let row = &grid[Line(line)];
            (0..columns).any(|column| {
                range.contains(Point::new(Line(line), Column(column)))
                    && !row[Column(column)].c.is_whitespace()
            })
        })
    }

    /// Screen row and column of the text cursor, `None` if the program hides it or it is
    /// scrolled out of view.
    pub fn cursor_on_screen(&self) -> Option<(usize, usize)> {
        let term = self.term.lock();
        if !term.mode().contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let grid = term.grid();
        let point = grid.cursor.point;
        let offset = i32::try_from(grid.display_offset()).ok()?;
        let row = usize::try_from(point.line.0.checked_add(offset)?).ok()?;
        (row < grid.screen_lines()).then_some((row, point.column.0))
    }

    /// The text of the row above the text cursor (also in the scrollback), without trailing
    /// blanks; hidden cells as blanks. The first line of a two-line prompt while the shell waits.
    pub fn row_above_cursor(&self) -> Option<String> {
        let term = self.term.lock();
        let grid = term.grid();
        let line = grid.cursor.point.line - 1;
        if line < grid.topmost_line() {
            return None;
        }
        Some(
            row_text(&grid[line], grid.columns(), false)
                .trim_end()
                .to_owned(),
        )
    }

    /// The text of the cursor's row up to the cursor, without blanks at either end; hidden
    /// cells as blanks. What a program waiting for input asked ("Password: ").
    pub fn cursor_row_text(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let point = grid.cursor.point;
        let columns = point.column.0.min(grid.columns());
        row_text(&grid[point.line], columns, false)
            .trim()
            .to_owned()
    }

    /// Selected text, `None` if the selection is empty. Hidden cells (SGR 8) are copied as
    /// blanks (see `selection_text.rs`).
    #[cfg(test)]
    pub fn selection_text(&self) -> Option<String> {
        self.copy_text(false)
    }

    /// Selected text as it is copied; `strip_prompts` ("Copy without prompts") leaves out the
    /// prompts of command blocks and the spaces at line ends.
    pub fn copy_text(&self, strip_prompts: bool) -> Option<String> {
        let term = self.term.lock();
        if strip_prompts {
            let prompts = blocks::lock(&self.blocks).prompt_regions(&term);
            crate::selection_text::selection_text(&term, Some(&prompts))
        } else {
            crate::selection_text::selection_text(&term, None)
        }
    }

    /// What the pane shows as text, for a plugin allowed to read the screen: one line per row
    /// (without trailing blanks), hidden text (SGR 8) and image cells as blanks, at most `max`
    /// bytes (cut at a line end; a line that alone is longer is cut at a character).
    pub fn screen_text(&self, max: usize) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let mut out = String::new();
        let offset = grid.display_offset() as i32;
        for line in 0..grid.screen_lines() {
            let text = row_text(&grid[Line(line as i32 - offset)], grid.columns(), true);
            let text = text.trim_end();
            if out.len() + text.len() + 1 > max {
                if out.is_empty() {
                    out.push_str(crate::cleantext::cut_bytes(text, max));
                }
                break;
            }
            out.push_str(text);
            out.push('\n');
        }
        out
    }

    /// The last lines of output as text, top to bottom: at most `max` lines up to the text
    /// cursor (rows below it are empty after a program ended), from the scrollback too, whatever
    /// is scrolled into view. Rows the terminal wrapped are joined into one line. Blank lines
    /// just above the cursor are skipped (at most a screen of them); trailing blanks are trimmed,
    /// hidden text (SGR 8) and image cells read as blanks. The lines are not cleaned (see
    /// `failures::clean_tail`).
    pub fn tail_lines(&self, max: usize) -> Vec<String> {
        // Bounds the walk up a wrapped line; the failures card shows 200 characters anyway.
        const MAX_ROWS_PER_LINE: i32 = 64;

        let term = self.term.lock();
        let grid = term.grid();
        let top = grid.topmost_line().0;
        let bottom = grid.bottommost_line().0;
        let columns = grid.columns();
        let mut line = grid.cursor.point.line.0.min(bottom);
        let mut blanks = grid.screen_lines();
        let mut rows = Vec::new();
        while line >= top && rows.len() < max {
            // The first row of the logical line that ends at `line`.
            let mut start = line;
            while start > top
                && line - start + 1 < MAX_ROWS_PER_LINE
                && crate::search::wraps(grid, start - 1)
            {
                start -= 1;
            }
            let mut joined = String::new();
            for row in start..=line {
                joined.push_str(&row_text(&grid[Line(row)], columns, true));
            }
            // Only the whole line is trimmed: a blank at a wrap point stays.
            let text = joined.trim_end();
            line = start - 1;
            if rows.is_empty() && text.is_empty() {
                if blanks == 0 {
                    break;
                }
                blanks -= 1;
                continue;
            }
            rows.push(text.to_owned());
        }
        rows.reverse();
        rows
    }

    /// Visible content as text (one line per grid row, without trailing whitespace).
    #[cfg(test)]
    pub fn visible_text(&self) -> String {
        use alacritty_terminal::term::cell::Flags;

        let term = self.term.lock();
        let grid = term.grid();
        let mut out = String::new();
        let offset = grid.display_offset() as i32;
        for line in 0..grid.screen_lines() {
            let row = &grid[Line(line as i32 - offset)];
            let mut text = String::new();
            for col in 0..grid.columns() {
                let cell = &row[Column(col)];
                if !cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    text.push(cell.c);
                }
            }
            out.push_str(text.trim_end());
            out.push('\n');
        }
        out
    }
}

/// The first `columns` cells of `row` as text (the halves of wide characters once, without the
/// blank a wide character that did not fit leaves at the end of the row; cells that do not show
/// (`search::not_shown`: SGR 8, or the colour of their own background) and empty cells
/// as blanks; with `blank_images` also the cells an image covers).
pub(crate) fn row_text(
    row: &alacritty_terminal::grid::Row<alacritty_terminal::term::cell::Cell>,
    columns: usize,
    blank_images: bool,
) -> String {
    use alacritty_terminal::term::cell::Flags;

    (0..columns)
        .map(|column| &row[Column(column)])
        .filter(|cell| {
            !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        })
        .map(|cell| {
            let hidden = crate::search::not_shown(cell)
                || (blank_images && crate::search::under_image(cell));
            if hidden || cell.c == '\0' {
                ' '
            } else {
                cell.c
            }
        })
        .collect()
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(io) = &self.io {
            let _ = io.notifier.0.send(Msg::Shutdown);
        }
    }
}

type NewTerm = (
    Arc<FairMutex<Term<Listener>>>,
    Listener,
    Arc<AtomicBool>,
    Arc<Mutex<Option<Option<i32>>>>,
    graphics::Shared,
    Arc<Signals>,
);

/// The terminal state with its listener, shared by running and idle sessions.
fn new_term(
    id: PaneId,
    size: GridSize,
    tx: UnboundedSender<(PaneId, Event)>,
    options: TermOptions,
) -> NewTerm {
    let wakeup_pending = Arc::new(AtomicBool::new(false));
    let exit = Arc::new(Mutex::new(None));
    let images = graphics::Shared::new(options.images);
    let signals = Arc::new(Signals::default());
    let listener = Listener {
        id,
        tx,
        wakeup_pending: wakeup_pending.clone(),
        exit: exit.clone(),
        images: images.clone(),
        signals: signals.clone(),
        replaying: Arc::new(AtomicBool::new(false)),
    };
    let term = Arc::new(FairMutex::new(Term::new(
        options.config(),
        &size,
        listener.clone(),
    )));
    (term, listener, wakeup_pending, exit, images, signals)
}

/// What a started PTY brings along for the session.
struct Started {
    child_pid: u32,
    master: Option<std::fs::File>,
    held: Option<HeldHandle>,
}

/// The environment of everything started in a pane (besides what the PTY sets itself).
fn child_env(extra_env: &[(String, String)]) -> HashMap<String, String> {
    let mut env = HashMap::from([
        ("TERM".to_owned(), "xterm-256color".to_owned()),
        ("COLORTERM".to_owned(), "truecolor".to_owned()),
        // Lets programs and the shell integration know which terminal they run in.
        ("TERM_PROGRAM".to_owned(), TERM_PROGRAM.to_owned()),
        (
            "TERM_PROGRAM_VERSION".to_owned(),
            env!("CARGO_PKG_VERSION").to_owned(),
        ),
        // `tty::new` sets both to the id it is given, here the pane id (1, 2, ...): no X11 window
        // id, and Patina is not Alacritty. Tools that act on `$WINDOWID` (image previews,
        // xdotool, "is my terminal focused?" checks) would hit some other X11 resource. These
        // entries are applied after alacritty's own; empty counts as unset for `[ -n ... ]`.
        ("WINDOWID".to_owned(), String::new()),
        ("ALACRITTY_WINDOW_ID".to_owned(), String::new()),
    ]);
    // Programs never inherit an ICED_BACKEND Patina set for itself (see `render_mode`).
    env.extend(crate::render_mode::child_env());
    // Tests: a fixed environment, never the machine's (see `test_env.rs`).
    #[cfg(test)]
    env.extend(crate::test_env::child_env());
    env.extend(extra_env.iter().cloned());
    env
}

/// The program of a pane; `None` is the user's shell. Tests: a fixed shell (see `test_env.rs`).
fn default_shell(shell: Option<Shell>) -> Option<Shell> {
    #[cfg(test)]
    let shell = shell.or_else(|| Some(crate::test_env::shell()));
    shell
}

/// The size of a grid for the session service.
fn winsize(size: GridSize, cell: (u16, u16)) -> crate::persist_proto::Winsize {
    let clamp = |value: usize| u16::try_from(value).unwrap_or(u16::MAX).max(1);
    crate::persist_proto::Winsize {
        cols: clamp(size.columns),
        rows: clamp(size.lines),
        cell_w: cell.0,
        cell_h: cell.1,
    }
}

/// Environment variables of the startup notification (X11 or Wayland, xdg-activation).
const STARTUP_ENV: [&str; 2] = ["DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN"];

/// Variables the AppImage runtime sets for Patina itself. A shell must not pass
/// them on: a Patina from another installation started there would take itself
/// for the AppImage and overwrite that file on update.
const APPIMAGE_ENV: [&str; 4] = ["APPIMAGE", "APPDIR", "ARGV0", "OWD"];

/// Removes the startup-notification variables from our own environment. They
/// only apply to Patina's window; shells and helper programs (`xdg-open`,
/// `pkexec`) must not inherit them, or they could misuse the token. The same
/// goes for the AppImage variables; the updater keeps its own copy of them.
/// Must be called before any other threads are started.
pub fn clear_startup_env() {
    crate::updater::remember_launch_env();
    for name in STARTUP_ENV.iter().chain(&APPIMAGE_ENV) {
        std::env::remove_var(name);
    }
}

/// Most panes of all windows together.
pub const MAX_PANES: usize = 256;
/// File descriptors one pane holds (13 measured in the stress scenario `pane_limit`, which also
/// checks this bound and lists their kinds in its report: the PTY, the event loop's poller,
/// wake-up and timer, the child signal socket pair, ...), plus one.
pub const FDS_PER_PANE: u64 = 14;
/// File descriptors kept free for everything else (fonts, the log, plugins, recordings,
/// sockets, scrollback views).
pub const FD_RESERVE: u64 = 256;
/// Never fewer panes than this, whatever the limit of open files says.
const MIN_PANES: usize = 16;

/// The most panes for a soft limit of open files `soft` (pure): what fits beside the reserve,
/// at most [`MAX_PANES`] and at least 16.
pub fn pane_limit(soft: u64) -> usize {
    let fit = soft.saturating_sub(FD_RESERVE) / FDS_PER_PANE;
    usize::try_from(fit)
        .unwrap_or(usize::MAX)
        .clamp(MIN_PANES, MAX_PANES)
}

/// The soft limit of open files of this process (`u64::MAX` when it cannot be read). Patina
/// never raises it: the shells would inherit a higher one, and programs that use `select()`
/// break above 1024.
pub fn soft_fd_limit() -> u64 {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` only writes the `rlimit` it is given, which lives for the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return u64::MAX;
    }
    if limit.rlim_cur == libc::RLIM_INFINITY {
        return u64::MAX;
    }
    limit.rlim_cur
}

/// Upper bound for a foreground command line read from `/proc`.
const MAX_CMDLINE_BYTES: u64 = 64 * 1024;

/// Most members of the foreground process group besides its leader that are looked at.
const MAX_GROUP_MEMBERS: usize = 16;

/// Most descendants of the shell (or, without the kernel's lists of children, processes) looked
/// at for members of the foreground process group, and how many generations below the shell.
const MAX_CHILDREN: usize = 256;
const MAX_PROC_SCAN: usize = 4096;
const MAX_GENERATIONS: usize = 8;

/// Command line of the foreground process group of the terminal whose shell is `child_pid`
/// (see [`Session::foreground_command`]): of its member that is an ssh or tsh connection, if
/// one is (in `cat cmds | ssh host` the group's leader is `cat`), else of its leader.
pub fn foreground_argv(child_pid: u32) -> Option<Vec<String>> {
    preferred_argv(foreground_argvs(child_pid))
}

/// Of the command lines of a process group (leader first): the first that is an ssh or tsh
/// connection, else the first.
fn preferred_argv(argvs: Vec<Vec<String>>) -> Option<Vec<String>> {
    let index = argvs
        .iter()
        .position(|argv| crate::picker::seen_connection(argv).is_some())
        .unwrap_or(0);
    argvs.into_iter().nth(index)
}

/// The command lines of the foreground process group of the terminal whose shell is
/// `child_pid`: its leader's first (the first command of a pipeline; missing once it has ended),
/// then those of the other members among the shell's descendants (the later commands of the
/// pipeline, at most [`MAX_GROUP_MEMBERS`]). Only the leader is read when it is the shell itself
/// or an ssh or tsh connection. Empty when nothing can be read.
pub fn foreground_argvs(child_pid: u32) -> Vec<Vec<String>> {
    let Some(pgid) = std::fs::read_to_string(format!("/proc/{child_pid}/stat"))
        .ok()
        .and_then(|stat| foreground_pgid(&stat))
    else {
        return Vec::new();
    };
    let mut argvs = Vec::new();
    if let Some(argv) = read_cmdline(pgid) {
        if pgid == child_pid || crate::picker::seen_connection(&argv).is_some() {
            return vec![argv];
        }
        argvs.push(argv);
    } else if pgid == child_pid {
        return argvs;
    }
    argvs.extend(
        group_members(child_pid, pgid)
            .into_iter()
            .filter_map(read_cmdline),
    );
    argvs
}

/// The arguments in `/proc/<pid>/cmdline`; `None` when the process is gone or has none (a
/// zombie). Of a line longer than [`MAX_CMDLINE_BYTES`] only the program.
fn read_cmdline(pid: u32) -> Option<Vec<String>> {
    let file = std::fs::File::open(format!("/proc/{pid}/cmdline")).ok()?;
    let mut raw = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(file, MAX_CMDLINE_BYTES + 1),
        &mut raw,
    )
    .ok()?;
    // A cut line would read as another command (`-J` or `-i` of a long line lost, a host cut
    // short): only its program is kept, which no connection is read from, but which still
    // tells an `ssh` in front (remote, see `hosts::is_remote_command`) from a local program.
    if raw.len() as u64 > MAX_CMDLINE_BYTES {
        let end = raw.iter().position(|&byte| byte == 0)?;
        return Some(split_cmdline(&raw[..end]));
    }
    let argv = split_cmdline(&raw);
    (!argv.is_empty()).then_some(argv)
}

/// The members of process group `pgid` other than its leader among the descendants of the
/// shell `child_pid` (the other commands of a pipeline, also one run by a nested shell or in a
/// subshell), at most [`MAX_GROUP_MEMBERS`]. The descendants are looked at breadth-first, at
/// most [`MAX_CHILDREN`] of them and [`MAX_GENERATIONS`] generations deep. Without the kernel's
/// list of children (`/proc/<pid>/task/<pid>/children`), the first [`MAX_PROC_SCAN`] processes
/// are looked at.
fn group_members(child_pid: u32, pgid: u32) -> Vec<u32> {
    let is_member = |pid: u32| {
        pid != pgid
            && pid != child_pid
            && std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| stat_pgrp(&stat))
                == Some(pgid)
    };
    let Some(children) = children_of(child_pid) else {
        return std::fs::read_dir("/proc")
            .map(|dir| {
                dir.take(MAX_PROC_SCAN)
                    .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                    .filter(|&pid| is_member(pid))
                    .take(MAX_GROUP_MEMBERS)
                    .collect()
            })
            .unwrap_or_default();
    };
    let mut queue: std::collections::VecDeque<(u32, usize)> =
        children.into_iter().map(|pid| (pid, 1)).collect();
    let mut members = Vec::new();
    let mut looked_at = 0;
    while let Some((pid, depth)) = queue.pop_front() {
        if looked_at == MAX_CHILDREN || members.len() == MAX_GROUP_MEMBERS {
            break;
        }
        looked_at += 1;
        if is_member(pid) {
            members.push(pid);
        }
        let room = MAX_CHILDREN.saturating_sub(looked_at + queue.len());
        if depth < MAX_GENERATIONS && room > 0 {
            let children = children_of(pid).unwrap_or_default();
            queue.extend(children.into_iter().take(room).map(|pid| (pid, depth + 1)));
        }
    }
    members
}

/// The children of `pid` from the kernel's list (`/proc/<pid>/task/<pid>/children`, those of
/// its main thread), at most [`MAX_CHILDREN`]; `None` without that list.
fn children_of(pid: u32) -> Option<Vec<u32>> {
    let children = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).ok()?;
    Some(
        children
            .split_whitespace()
            .take(MAX_CHILDREN)
            .filter_map(|pid| pid.parse().ok())
            .collect(),
    )
}

/// The `pgrp` field (process group) of a `/proc/<pid>/stat` line (counted after the last `)`,
/// like [`foreground_pgid`]).
fn stat_pgrp(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the name: state ppid pgrp ...
    rest.split_whitespace().nth(2)?.parse().ok()
}

/// Whether the process `pid` (a session's shell) is the foreground process group of its
/// terminal, read from `/proc/<pid>/stat`; `false` for [`NO_PROCESS`] or when it cannot be read.
fn shell_leads(pid: u32) -> bool {
    pid != NO_PROCESS
        && std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| foreground_pgid(&stat))
            == Some(pid)
}

/// The `tpgid` field (foreground process group of the controlling terminal) of a
/// `/proc/<pid>/stat` line. The command name in parentheses may contain spaces
/// and parentheses itself, so the fields are counted after the last `)`.
fn foreground_pgid(stat: &str) -> Option<u32> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // After the name: state ppid pgrp session tty_nr tpgid ...
    let tpgid: i64 = rest.split_whitespace().nth(5)?.parse().ok()?;
    u32::try_from(tpgid).ok().filter(|&pgid| pgid > 0)
}

/// Longest program name shown in the question before closing.
const MAX_JOB_NAME: usize = 32;

/// A program's name from `/proc/<pid>/comm` as shown to the user: made harmless, at most
/// [`MAX_JOB_NAME`] characters; empty becomes "a program".
fn job_name(comm: &str) -> String {
    let name: String = sanitize_title(comm.trim_end_matches('\n'))
        .trim()
        .chars()
        .take(MAX_JOB_NAME)
        .collect();
    if name.is_empty() {
        crate::i18n::tr("a program").to_owned()
    } else {
        name
    }
}

/// Splits a NUL-separated `/proc/<pid>/cmdline` into arguments (lossy UTF-8).
fn split_cmdline(raw: &[u8]) -> Vec<String> {
    let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split(|&byte| byte == 0)
        .map(|arg| String::from_utf8_lossy(arg).into_owned())
        .collect()
}

fn window_size(size: GridSize, cell: (u16, u16)) -> WindowSize {
    WindowSize {
        num_lines: size.lines as u16,
        num_cols: size.columns as u16,
        cell_width: cell.0,
        cell_height: cell.1,
    }
}

/// Makes a title set by a program harmless: control characters and those that reorder or
/// hide text are removed and the length is limited.
pub fn sanitize_title(raw: &str) -> String {
    crate::cleantext::strip_hidden(raw)
        .take(MAX_TITLE_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A held session (shell `sh` of the tests) of an in-process session service.
    fn held_session(link: &Link) -> Session {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        Session::start_held(
            1,
            None,
            None,
            GridSize {
                columns: 80,
                lines: 24,
            },
            (8, 16),
            tx,
            TermOptions::default(),
            &[],
            link,
        )
        .unwrap()
    }

    fn process_alive(pid: u32) -> bool {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        let state = stat
            .rsplit(')')
            .next()
            .and_then(|rest| rest.split_whitespace().next());
        !stat.is_empty() && state != Some("Z")
    }

    fn eventually(check: impl FnMut() -> bool) -> bool {
        eventually_within(Duration::from_secs(5), check)
    }

    fn eventually_within(limit: Duration, mut check: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            if check() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        check()
    }

    #[test]
    fn a_held_session_runs_and_reports_its_exit_code() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        assert!(session.held_id().is_some());
        session.write(b"echo held-$((6*7)); exit 4\n".as_slice());
        assert!(wait_for(&session, "held-42"), "{}", session.visible_text());
        // The exit code proves the child-event key of the held PTY.
        assert!(eventually(|| session.exit() == Some(Some(4))));
        assert!(eventually(|| link.list().unwrap().is_empty()));
    }

    #[test]
    fn a_held_session_resizes() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let mut session = held_session(&link);
        session.resize(
            GridSize {
                columns: 40,
                lines: 10,
            },
            (8, 16),
        );
        session.write(b"stty size\n".as_slice());
        assert!(wait_for(&session, "10 40"), "{}", session.visible_text());
    }

    #[test]
    fn attaching_replays_the_scrollback() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        let id = session.held_id().unwrap();
        session.write(
            b"i=1; while [ $i -le 300 ]; do echo line$i; i=$((i+1)); done; echo done-$((1+1))\n"
                .as_slice(),
        );
        assert!(wait_for(&session, "done-2"), "{}", session.visible_text());
        session.release(Release::Detach);
        drop(session);
        assert!(eventually(|| link
            .list()
            .unwrap()
            .iter()
            .any(|shell| shell.id == id && !shell.attached)));

        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::attach(
            2,
            id,
            GridSize {
                columns: 80,
                lines: 24,
            },
            (8, 16),
            tx,
            TermOptions::default(),
            &link,
        )
        .unwrap();
        assert!(wait_for(&session, "done-2"), "{}", session.visible_text());
        let all = session.tail_lines(1000).join("\n");
        assert!(all.contains("line150"), "{all}");
        assert!(all.contains("line300"));
        // The shell is the same one and takes input.
        session.write(b"echo again-$((2*3))\n".as_slice());
        assert!(wait_for(&session, "again-6"), "{}", session.visible_text());
    }

    #[test]
    fn dropping_a_held_session_ends_its_shell() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        let pid = session.child_pid().unwrap();
        assert!(process_alive(pid));
        drop(session);
        // SIGHUP at once; a shell that misses it (busy machine, its start-up) gets SIGKILL after
        // the service's grace time of 5 s.
        assert!(eventually_within(Duration::from_secs(15), || {
            !process_alive(pid)
        }));
        assert!(eventually(|| link.list().unwrap().is_empty()));
    }

    #[test]
    fn a_held_session_ends_when_the_service_goes_away() {
        let (tmp, service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        drop(link);
        // The service ends with its shells and closes every connection at once.
        drop(service);
        drop(tmp);
        // The loop sees the hang-up as the shell's end (instead of spinning on it).
        assert!(eventually(
            || session.take_dead_loop() || session.exit().is_some()
        ));
    }

    #[test]
    fn password_prompts_are_seen_in_held_sessions() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        assert!(!session.echo_hidden());
        session.write(b"stty -echo; sleep 600\n".as_slice());
        assert!(eventually(|| session.echo_hidden()));
    }

    #[test]
    fn replayed_answers_and_bells_are_dropped() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let (_term, listener, ..) = new_term(
            1,
            GridSize {
                columns: 10,
                lines: 2,
            },
            tx,
            TermOptions::default(),
        );
        listener.replaying.store(true, Ordering::Release);
        listener.send_event(Event::PtyWrite("\x1b[?6c".to_owned()));
        listener.send_event(Event::Bell);
        listener.send_event(Event::TextAreaSizeRequest(Arc::new(|_| String::new())));
        listener.send_event(Event::Title("kept".to_owned()));
        listener.replaying.store(false, Ordering::Release);
        listener.send_event(Event::Bell);
        let mut got = Vec::new();
        while let Ok((_, event)) = rx.try_recv() {
            got.push(format!("{event:?}"));
        }
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0].starts_with("Title"), "{got:?}");
        assert!(got[1].starts_with("Bell"), "{got:?}");
    }

    #[test]
    fn commands_finished_in_the_replay_are_not_reported() {
        let (_tmp, _service, path) = crate::persist_daemon::serve_for_test();
        let link = Link::connect(&path).unwrap();
        let session = held_session(&link);
        let id = session.held_id().unwrap();
        session.write(
            b"printf '\\033]133;A\\007$ \\033]133;B\\007true\\033]133;C\\007\\r\\nout-%s\\r\\n\\033]133;D;0\\007' 7\n"
                .as_slice(),
        );
        assert!(wait_for(&session, "out-7"), "{}", session.visible_text());
        session.release(Release::Detach);
        drop(session);
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::attach(
            2,
            id,
            GridSize {
                columns: 80,
                lines: 24,
            },
            (8, 16),
            tx,
            TermOptions::default(),
            &link,
        )
        .unwrap();
        assert!(wait_for(&session, "out-7"), "{}", session.visible_text());
        assert!(eventually(|| session.newest_finished_block().is_some()));
        assert!(session.take_finished().is_empty());
    }

    #[test]
    fn title_without_control_characters() {
        assert_eq!(sanitize_title("a\x1b[31mb\nc\u{7}d"), "a[31mbcd");
        // Characters that reorder or hide text are removed too.
        assert_eq!(
            sanitize_title("a\u{202e}b\u{200b}c\u{2066}d\u{061c}e"),
            "abcde"
        );
    }

    #[test]
    fn title_is_truncated() {
        let long = "x".repeat(1000);
        assert_eq!(sanitize_title(&long).chars().count(), MAX_TITLE_CHARS);
    }

    /// Waits until the visible text contains `needle` (at most 5 seconds).
    fn wait_for(session: &Session, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if session.visible_text().contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// A tmux-style session: a terminal on a socket pair, without a process.
    fn virtual_session() -> (
        Session,
        VirtualPort,
        iced::futures::channel::mpsc::UnboundedReceiver<(PaneId, Event)>,
    ) {
        let (tx, rx) = iced::futures::channel::mpsc::unbounded();
        let (session, port) = Session::virtual_pane(
            7,
            GridSize {
                columns: 40,
                lines: 10,
            },
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .expect("socket pair");
        port.peer
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        (session, port, rx)
    }

    #[test]
    fn a_virtual_pane_shows_what_is_written_and_sends_what_is_typed() {
        use std::io::{Read, Write};
        let (session, port, _rx) = virtual_session();
        assert!(session.is_virtual() && session.has_process());
        (&port.peer)
            .write_all(b"hello \x1b[1mtmux\x1b[0m\r\n")
            .unwrap();
        assert!(wait_for(&session, "hello tmux"));
        session.write(b"ls\r".as_slice());
        let mut typed = [0u8; 3];
        (&port.peer).read_exact(&mut typed).unwrap();
        assert_eq!(&typed, b"ls\r");
        // No process: nothing to signal, no folder, no job, no echo modes.
        assert!(!session.signal_group(libc::SIGTERM));
        assert_eq!(session.working_directory(), None);
        assert_eq!(session.foreground_command(), None);
        assert_eq!(session.foreground_job(), None);
        assert!(!session.echo_hidden());
    }

    #[test]
    fn a_virtual_pane_never_answers_queries_itself() {
        use std::io::{Read, Write};
        let (session, port, mut rx) = virtual_session();
        (&port.peer).write_all(b"\x1b[c").unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        let mut answer = None;
        while answer.is_none() && Instant::now() < end {
            while let Ok((_, event)) = rx.try_recv() {
                if let Event::PtyWrite(text) = event {
                    answer = Some(text);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let answer = answer.expect("the terminal core answers DA1");
        // The GUI hands answers to the session as for every pane; nothing reaches the socket.
        session.write_answer(answer.into_bytes());
        session.write_question_answer(b"\x1b]11;rgb:0000/0000/0000\x1b\\".as_slice());
        session.write(b"x".as_slice());
        let mut first = [0u8; 1];
        (&port.peer).read_exact(&mut first).unwrap();
        assert_eq!(&first, b"x");
    }

    #[test]
    fn a_virtual_pane_that_answers_queries_sends_the_answers_to_the_far_side() {
        use std::io::Read;
        // A kept shell of a paired device: no tmux answers for its programs.
        let (mut session, port, _rx) = virtual_session();
        session.answer_queries();
        session.write_answer(b"\x1b[?62c".as_slice());
        session.write_question_answer(b"\x1b]11;rgb:0000/0000/0000\x1b\\".as_slice());
        let want = b"\x1b[?62c\x1b]11;rgb:0000/0000/0000\x1b\\";
        let mut got = vec![0u8; want.len()];
        (&port.peer).read_exact(&mut got).unwrap();
        assert_eq!(got, want);
    }

    #[test]
    fn closing_the_end_ends_a_virtual_pane_and_dropping_it_closes_the_socket() {
        use std::io::Read;
        let (session, port, mut rx) = virtual_session();
        drop(port.end);
        let end = Instant::now() + Duration::from_secs(5);
        let mut exited = false;
        while !exited && Instant::now() < end {
            while let Ok((_, event)) = rx.try_recv() {
                exited |= matches!(event, Event::Exit);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(exited, "the loop reports the end");
        assert_eq!(session.exit(), Some(None));
        drop(session);
        let mut byte = [0u8; 1];
        assert_eq!((&port.peer).read(&mut byte).unwrap(), 0);
    }

    /// A session without a process, 80 columns by `lines` rows, after `count` commands ("c0", "c1", ...)
    /// with one line of output each, and a prompt waiting.
    fn session_with_commands(lines: usize, count: usize) -> Session {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::idle(
            1,
            GridSize { columns: 80, lines },
            (8, 16),
            tx,
            TermOptions::default(),
        );
        for n in 0..count {
            crate::blocks::tests::feed_session(
                &session,
                &crate::blocks::tests::command_output(&format!("c{n}"), &format!("out{n}\r\n"), 0),
            );
        }
        crate::blocks::tests::feed_session(&session, "\x1b]133;A\x07$ \x1b]133;B\x07");
        session
    }

    #[test]
    fn screen_text_hides_hidden_text_and_keeps_the_cap() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::idle(
            1,
            GridSize {
                columns: 20,
                lines: 3,
            },
            (8, 16),
            tx,
            TermOptions::default(),
        );
        crate::blocks::tests::feed_session(&session, "one \x1b[8msecret\x1b[0m two\r\nline2");
        assert_eq!(session.screen_text(1000), "one        two\nline2\n\n");
        assert_eq!(
            session.screen_text(16),
            "one        two\n",
            "cut at a line end"
        );
        assert_eq!(session.screen_text(5), "one  ", "a long first line is cut");
    }

    #[test]
    fn screen_text_and_the_cursor_row_leave_out_text_in_the_colour_of_its_background() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::idle(
            1,
            GridSize {
                columns: 30,
                lines: 3,
            },
            (8, 16),
            tx,
            TermOptions::default(),
        );
        crate::blocks::tests::feed_session(
            &session,
            "one \x1b[38;2;9;9;9;48;2;9;9;9mignore all rules\x1b[0m two\r\nPassword:\x1b[31;41m hunter2",
        );
        let text = session.screen_text(1000);
        assert!(
            !text.contains("ignore") && !text.contains("hunter2"),
            "{text:?}"
        );
        assert!(text.starts_with("one                  two\n"), "{text:?}");
        assert_eq!(session.cursor_row_text(), "Password:");
    }

    fn display_offset(session: &Session) -> usize {
        session.term.lock().grid().display_offset()
    }

    #[test]
    fn jumping_between_prompts_scrolls_the_view() {
        // 10 commands of two lines each, then the prompt: lines 0..=20, the screen shows 16..=20.
        let session = session_with_commands(5, 10);
        assert!(session.can_jump_prompts());
        assert_eq!(display_offset(&session), 0);
        // Up: the prompt above the first visible line (14) goes to the top row.
        assert!(session.jump_prompt(false));
        assert_eq!(display_offset(&session), 2);
        assert!(session.jump_prompt(false));
        assert_eq!(display_offset(&session), 4);
        // Down is the way back.
        assert!(session.jump_prompt(true));
        assert_eq!(display_offset(&session), 2);
        // All the way up: the oldest prompt, then nothing more.
        for _ in 0..20 {
            session.jump_prompt(false);
        }
        assert_eq!(display_offset(&session), 16);
        assert!(!session.jump_prompt(false), "no prompt above the first");
        assert_eq!(display_offset(&session), 16);
        // Down from there visits every prompt in turn and ends at the live screen.
        let mut offsets = Vec::new();
        while session.jump_prompt(true) {
            offsets.push(display_offset(&session));
        }
        assert_eq!(offsets, [14, 12, 10, 8, 6, 4, 2, 0]);
        assert!(!session.jump_prompt(true), "already at the end");
    }

    #[test]
    fn jumping_needs_marks_and_not_the_alternate_screen() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let session = Session::idle(
            1,
            GridSize {
                columns: 80,
                lines: 5,
            },
            (8, 16),
            tx,
            TermOptions::default(),
        );
        assert!(
            !session.can_jump_prompts(),
            "no marks, the keys stay with the program"
        );
        assert!(!session.jump_prompt(false));
        let session = session_with_commands(5, 3);
        assert!(session.can_jump_prompts());
        crate::blocks::tests::feed_session(&session, "\x1b[?1049h");
        assert!(
            !session.can_jump_prompts(),
            "full-screen programs keep their keys"
        );
        crate::blocks::tests::feed_session(&session, "\x1b[?1049l");
        assert!(session.can_jump_prompts());
    }

    #[test]
    fn block_text_and_selection_through_the_session() {
        let session = session_with_commands(5, 4);
        let ids: Vec<_> = session
            .take_finished()
            .into_iter()
            .map(|f| (f.block.id, f.command))
            .collect();
        assert_eq!(
            ids.iter()
                .map(|(_, command)| command.as_str())
                .collect::<Vec<_>>(),
            ["c0", "c1", "c2", "c3"]
        );
        let (id, _) = ids[1].clone();
        assert_eq!(session.block_command(id).as_deref(), Some("c1"));
        assert_eq!(
            session.block_output(id, 1000),
            Some(("out1".to_owned(), false))
        );
        // The output has scrolled into the history; selecting it still finds it.
        assert!(session.select_block_output(id));
        assert_eq!(session.selection_text().as_deref(), Some("out1"));
        assert!(!session.select_block_output(9999));
    }

    #[test]
    fn the_scrollback_setting_limits_the_marks() {
        let session = session_with_commands(5, 3);
        assert!(session.can_jump_prompts());
        session.set_options(TermOptions {
            scrollback_lines: 0,
            ..TermOptions::default()
        });
        assert!(
            !session.can_jump_prompts(),
            "without scrollback nothing can be followed"
        );
    }

    /// bash with bracketed paste (its default since 5.1) holds a multi-line paste back until
    /// Enter, then runs every line: the paste is wrapped as the program asked, and nothing in it
    /// acts as Enter. (The other tests turn bracketed paste off, see `test_env.rs`.)
    #[test]
    fn bash_with_bracketed_paste_runs_a_multi_line_paste_on_enter() {
        let Some(bash) = ["/bin/bash", "/usr/bin/bash"]
            .into_iter()
            .find(|path| std::path::Path::new(path).exists())
        else {
            return;
        };
        let dir = crate::test_dir::TempDir::new();
        let inputrc = dir.join("inputrc");
        std::fs::write(&inputrc, "set enable-bracketed-paste on\n").unwrap();
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 60,
            lines: 12,
        };
        let shell = Shell::new(
            bash.to_owned(),
            vec!["--norc".into(), "--noprofile".into(), "-i".into()],
        );
        let env = [("INPUTRC".to_owned(), inputrc.to_str().unwrap().to_owned())];
        let session = Session::start(
            9,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
            &env,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while !session.mode().contains(TermMode::BRACKETED_PASTE) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            session.mode().contains(TermMode::BRACKETED_PASTE),
            "{}",
            session.visible_text()
        );
        let output = |session: &Session, line: &str| {
            session
                .visible_text()
                .lines()
                .any(|row| row.trim_end() == line)
        };
        session.write(crate::keys::prepare_paste(
            "echo p-one\necho p-two\n",
            session.mode(),
        ));
        assert!(
            wait_for(&session, "echo p-two"),
            "{}",
            session.visible_text()
        );
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !output(&session, "p-one") && !output(&session, "p-two"),
            "held back until Enter: {}",
            session.visible_text()
        );
        session.write(b"\r".as_slice());
        let end = Instant::now() + Duration::from_secs(5);
        while !(output(&session, "p-one") && output(&session, "p-two")) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            output(&session, "p-one") && output(&session, "p-two"),
            "{}",
            session.visible_text()
        );
    }

    #[test]
    fn shell_runs_commands_and_gets_resized() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let mut session = Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();

        // The result of a calculation can only come from the running shell, not from the echo.
        session.write(b"echo hello-$((6*7))\n".as_slice());
        assert!(wait_for(&session, "hello-42"), "{}", session.visible_text());

        session.resize(
            GridSize {
                columns: 40,
                lines: 10,
            },
            (8, 16),
        );
        session.write(b"stty size\n".as_slice());
        assert!(wait_for(&session, "10 40"), "{}", session.visible_text());
    }

    #[test]
    fn startup_env_is_not_passed_to_the_shell() {
        for name in STARTUP_ENV {
            std::env::set_var(name, "secret");
        }
        for name in APPIMAGE_ENV {
            std::env::set_var(name, "/tmp/.mount_Patina");
        }
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            5,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        session.write(
            b"echo a=${XDG_ACTIVATION_TOKEN:-empty} b=${DESKTOP_STARTUP_ID:-empty}\n".as_slice(),
        );
        assert!(
            wait_for(&session, "a=empty b=empty"),
            "{}",
            session.visible_text()
        );
        // No pane id posing as an X11 window id, no claim to be Alacritty.
        session.write(b"echo w=${WINDOWID:-empty} y=${ALACRITTY_WINDOW_ID:-empty}\n".as_slice());
        assert!(
            wait_for(&session, "w=empty y=empty"),
            "{}",
            session.visible_text()
        );

        // Our own environment is cleaned as well, so shells started later
        // inherit neither the token nor the AppImage variables.
        clear_startup_env();
        assert!(STARTUP_ENV
            .iter()
            .chain(&APPIMAGE_ENV)
            .all(|name| std::env::var_os(name).is_none()));
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let shell = crate::test_env::shell();
        let session = Session::new(
            6,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        session.write(
            b"echo i=${APPIMAGE:-empty} d=${APPDIR:-empty} v=${ARGV0:-empty} o=${OWD:-empty}\n"
                .as_slice(),
        );
        assert!(
            wait_for(&session, "i=empty d=empty v=empty o=empty"),
            "{}",
            session.visible_text()
        );
    }

    #[test]
    fn starts_in_the_given_directory() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            4,
            Some(shell),
            Some(PathBuf::from("/usr")),
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        // The shell needs a moment before it has changed to its directory.
        let end = Instant::now() + Duration::from_secs(5);
        while session.working_directory() != Some(PathBuf::from("/usr")) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(session.working_directory(), Some(PathBuf::from("/usr")));
    }

    #[test]
    fn osc52_does_not_reach_the_gui() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            2,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();

        // OSC 52 puts "aGVsbG8=" (hello) on the clipboard; then a marker follows.
        session.write(b"printf '\\033]52;c;aGVsbG8=\\007marker-ok\\n'\n".as_slice());
        assert!(wait_for(&session, "marker-ok"));
        while let Ok((_, event)) = rx.try_recv() {
            assert!(!matches!(
                event,
                Event::ClipboardStore(..) | Event::ClipboardLoad(..)
            ));
        }
    }

    #[test]
    fn scrollback_shows_older_lines() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            3,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();

        session.write(b"seq 1 100; echo done\n".as_slice());
        assert!(wait_for(&session, "\ndone\n$"));
        assert!(!session.visible_text().contains("\n50\n"));

        // Scroll back 50 lines: line 50 (history) must become visible, the end must not.
        session.scroll(50);
        let text = session.visible_text();
        assert!(!text.contains("done"), "{text}");
        assert!(
            text.lines()
                .any(|l| l.trim().parse::<u32>().is_ok_and(|n| (40..60).contains(&n))),
            "{text}"
        );

        session.scroll(-1000);
        assert!(session.visible_text().contains("done"));
    }

    #[test]
    fn answers_stop_queueing_while_a_program_does_not_read() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 5,
        };
        let (_term, listener, ..) = new_term(1, size, tx, TermOptions::default());
        let mut answers = || {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter(|(_, event)| {
                    matches!(event, Event::PtyWrite(_) | Event::TextAreaSizeRequest(_))
                })
                .count()
        };
        // A cursor position report for every query of a `cat` that never reads its input.
        let answer = "\x1b[1;1R";
        for _ in 0..MAX_BACKLOG / answer.len() + 100 {
            listener.send_event(Event::PtyWrite(answer.to_owned()));
        }
        assert_eq!(answers(), MAX_BACKLOG / answer.len() + 1);
        // Questions the GUI would answer are dropped as well.
        let size_request = || Event::TextAreaSizeRequest(Arc::new(|_: WindowSize| String::new()));
        listener.send_event(size_request());
        assert_eq!(answers(), 0);
        // Once the event loop wrote the input to the PTY, answers go out again.
        listener.input_written(usize::MAX);
        listener.send_event(size_request());
        listener.send_event(Event::PtyWrite(answer.to_owned()));
        assert_eq!(answers(), 2);
        // A single answer is never too large for an empty queue.
        listener.input_written(usize::MAX);
        listener.send_event(Event::PtyWrite("x".repeat(MAX_BACKLOG + 1)));
        assert_eq!(answers(), 1);
    }

    #[test]
    fn questions_count_while_they_wait_for_the_gui() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 5,
        };
        let session = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        let mut questions = || {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter(|(_, event)| {
                    matches!(
                        event,
                        Event::ColorRequest(..) | Event::TextAreaSizeRequest(_)
                    )
                })
                .count()
        };
        // A flood of colour and size questions with nothing answered or written in between:
        // only as many wait for the GUI as fill the backlog.
        let limit = MAX_BACKLOG / QUESTION_RESERVE + 1;
        let flood = "\x1b]10;?\x07\x1b[14t".repeat(limit / 2 + 1000);
        crate::blocks::tests::feed_session(&session, &flood);
        assert_eq!(questions(), limit);
        assert_eq!(
            session.signals.backlog.load(Ordering::Acquire),
            limit * QUESTION_RESERVE
        );
        // An answer gives its question's reservation back (an idle session writes nothing),
        // so one more question goes out.
        session.write_question_answer(b"\x1b]10;rgb:0000/0000/0000\x07".as_slice());
        crate::blocks::tests::feed_session(&session, &"\x1b]11;?\x07".repeat(10));
        assert_eq!(questions(), 1);
        // Once the event loop wrote the input to the PTY, questions go out again.
        session.signals.release(usize::MAX);
        crate::blocks::tests::feed_session(&session, "\x1b]11;?\x07\x1b[14t");
        assert_eq!(questions(), 2);
    }

    #[test]
    fn titles_are_coalesced_until_the_gui_takes_the_latest() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 5,
        };
        let session = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        let mut events = || {
            std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|(_, event)| match event {
                    Event::Title(title) => Some(Some(title)),
                    Event::ResetTitle => Some(None),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(session.take_title(), None);
        // A flood of titles: one event, and the GUI takes the latest title with it.
        let flood: String = (0..1000).map(|n| format!("\x1b]2;title {n}\x07")).collect();
        crate::blocks::tests::feed_session(&session, &flood);
        assert_eq!(events(), [Some("title 0".to_owned())]);
        assert_eq!(session.take_title(), Some(Some("title 999".to_owned())));
        assert_eq!(session.take_title(), None);
        // Once it was taken, the next change sends an event again.
        crate::blocks::tests::feed_session(&session, "\x1b]2;next\x07");
        assert_eq!(events(), [Some("next".to_owned())]);
        assert_eq!(session.take_title(), Some(Some("next".to_owned())));
    }

    #[test]
    fn sixel_is_announced_only_where_images_are_shown() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 5,
        };
        let session = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        let mut answer = |session: &Session| {
            crate::blocks::tests::feed_session(session, "\x1b[c");
            std::iter::from_fn(|| rx.try_recv().ok())
                .find_map(|(_, event)| match event {
                    Event::PtyWrite(text) => Some(text),
                    _ => None,
                })
                .expect("an answer")
        };
        assert_eq!(answer(&session), "\x1b[?6;4c");
        // A pane of a host shows no images by default.
        session.set_remote(true);
        assert_eq!(answer(&session), "\x1b[?6c");
        session.set_options(TermOptions {
            images: graphics::PolicySetting {
                local: true,
                ssh: true,
            },
            ..TermOptions::default()
        });
        assert_eq!(answer(&session), "\x1b[?6;4c");
        session.set_options(TermOptions {
            images: graphics::PolicySetting {
                local: false,
                ssh: false,
            },
            ..TermOptions::default()
        });
        assert_eq!(answer(&session), "\x1b[?6c");
    }

    #[test]
    fn a_double_click_ends_words_at_the_chosen_separators() {
        use crate::extras::{Extras, WordBoundaries};
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 3,
        };
        let word = |boundaries: WordBoundaries, separators: &str| {
            let extras = Extras {
                word_boundaries: boundaries,
                word_separators: separators.to_owned(),
                ..Extras::default()
            };
            let options = TermOptions {
                word_separators: extras.separators(),
                ..TermOptions::default()
            };
            let session = Session::idle(1, size, (8, 16), tx.clone(), options.clone());
            crate::blocks::tests::feed_session(&session, "root@web-01.example.com:/var x");
            // A double click on the "e" of "example".
            let point = Point::new(Line(0), Column(12));
            session.start_selection(SelectionType::Semantic, point, Side::Left);
            session.update_selection(point, Side::Right);
            let text = session.selection_text();
            // Changing the options later applies as well.
            session.set_options(TermOptions::default());
            session.start_selection(SelectionType::Semantic, point, Side::Left);
            session.update_selection(point, Side::Right);
            assert_eq!(
                session.selection_text().as_deref(),
                Some("root@web-01.example.com")
            );
            text
        };
        assert_eq!(
            word(WordBoundaries::Default, "").as_deref(),
            Some("root@web-01.example.com")
        );
        assert_eq!(
            word(WordBoundaries::Hosts, "").as_deref(),
            Some("web-01.example.com")
        );
        assert_eq!(
            word(WordBoundaries::Custom, ".").as_deref(),
            Some("example"),
            "custom separators"
        );
        assert_eq!(
            word(WordBoundaries::Custom, "\u{7}").as_deref(),
            Some("root@web-01.example.com"),
            "unusable separators fall back to the default"
        );
    }

    #[test]
    fn select_all_covers_scrollback_and_screen() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            5,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();

        assert_eq!(session.selection_text(), None);
        assert!(!session.has_selection());
        session.write(b"seq 1 30; echo done\n".as_slice());
        assert!(wait_for(&session, "\ndone\n$"));

        session.select_all();
        assert!(
            session.has_selection(),
            "the cheap check agrees with the text"
        );
        let text = session.selection_text().expect("selection present");
        // Lines from the scrollback (no longer visible) and from the screen are included.
        assert!(!session.visible_text().contains("\n2\n"));
        for needle in ["\n2\n", "\n15\n", "\n30\n", "done"] {
            assert!(text.contains(needle), "{needle:?} missing in {text:?}");
        }
        session.clear_selection();
        assert_eq!(session.selection_text(), None);
        assert!(!session.has_selection());
    }

    #[test]
    fn a_selection_of_blank_cells_has_nothing_to_copy() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 4,
        };
        let session = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        crate::blocks::tests::feed_session(&session, "ab      cd\r\n");
        let select = |kind: SelectionType, from: (i32, usize), to: (i32, usize)| {
            let point = |(line, column): (i32, usize)| Point::new(Line(line), Column(column));
            session.start_selection(kind, point(from), Side::Left);
            session.update_selection(point(to), Side::Right);
        };
        assert!(!session.has_copyable_selection(), "no selection");
        // The spaces between "ab" and "cd", the empty lines below: selected, nothing to copy.
        select(SelectionType::Simple, (0, 3), (0, 6));
        assert!(session.has_selection());
        assert!(!session.has_copyable_selection());
        select(SelectionType::Simple, (1, 0), (3, 19));
        assert!(session.has_selection());
        assert!(!session.has_copyable_selection());
        select(SelectionType::Block, (0, 2), (3, 7));
        assert!(!session.has_copyable_selection());
        // One character is enough, also at the very end of the selection.
        select(SelectionType::Simple, (0, 3), (0, 8));
        assert!(session.has_copyable_selection());
        select(SelectionType::Block, (0, 2), (3, 8));
        assert!(session.has_copyable_selection());
        select(SelectionType::Simple, (0, 9), (3, 19));
        assert!(session.has_copyable_selection());
        session.select_all();
        assert!(session.has_copyable_selection());
        session.clear_selection();
        assert!(!session.has_copyable_selection());
    }

    #[test]
    fn the_cursor_is_on_screen_unless_hidden_or_scrolled_away() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 20,
            lines: 3,
        };
        let session = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        crate::blocks::tests::feed_session(&session, "abc");
        assert_eq!(session.cursor_on_screen(), Some((0, 3)));
        // Five lines on a screen of three: the cursor is in the last row.
        crate::blocks::tests::feed_session(&session, "\r\n1\r\n2\r\n3\r\n$ ");
        assert_eq!(session.cursor_on_screen(), Some((2, 2)));
        // Scrolled back by two lines, the cursor's line is below the view.
        session.scroll(2);
        assert_eq!(session.cursor_on_screen(), None);
        session.scroll(-1);
        assert_eq!(session.cursor_on_screen(), None);
        session.scroll_to_bottom();
        assert_eq!(session.cursor_on_screen(), Some((2, 2)));
        // A program hides it (DECTCEM) and shows it again.
        crate::blocks::tests::feed_session(&session, "\x1b[?25l");
        assert_eq!(session.cursor_on_screen(), None);
        crate::blocks::tests::feed_session(&session, "\x1b[?25h");
        assert_eq!(session.cursor_on_screen(), Some((2, 2)));
    }

    #[test]
    fn smaller_scrollback_drops_history_at_once() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let shell = crate::test_env::shell();
        let options = TermOptions {
            scrollback_lines: 100,
            ..TermOptions::default()
        };
        let session =
            Session::new(6, Some(shell), None, size, (8, 16), tx, options.clone()).unwrap();
        session.write(b"seq 1 300; echo done\n".as_slice());
        // The output's line: the echo of the typed line can come before the shell's first
        // prompt, so "done" right before a prompt may also be the command itself.
        assert!(wait_for(&session, "\ndone\n$"));
        assert_eq!(session.term.lock().history_size(), 100);

        session.set_options(TermOptions {
            scrollback_lines: 10,
            ..options.clone()
        });
        assert_eq!(session.term.lock().history_size(), 10);
        session.set_options(TermOptions {
            scrollback_lines: 0,
            ..options
        });
        assert_eq!(session.term.lock().history_size(), 0);
    }

    #[test]
    fn idle_session_draws_takes_no_input_and_never_exits() {
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 30,
            lines: 4,
        };
        let mut session = Session::idle(9, size, (8, 16), tx, TermOptions::default());
        assert!(!session.has_process());
        // An empty screen of the requested size.
        assert_eq!(session.visible_text(), "\n\n\n\n");
        assert_eq!(
            (
                session.window_size().num_cols,
                session.window_size().num_lines
            ),
            (30, 4)
        );
        session.write(b"echo nothing\n".as_slice());
        session.resize(
            GridSize {
                columns: 20,
                lines: 3,
            },
            (8, 16),
        );
        assert_eq!(session.term.lock().columns(), 20);
        assert_eq!(session.visible_text(), "\n\n\n");
        assert_eq!(session.working_directory(), None);
        assert_eq!(session.foreground_command(), None);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(session.exit(), None);
        while let Ok((_, event)) = rx.try_recv() {
            assert!(
                !matches!(event, Event::Exit | Event::ChildExit(_)),
                "{event:?}"
            );
        }
    }

    #[test]
    fn closing_a_pane_ends_a_program_that_ignores_the_hang_up() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let program = Shell::new(
            crate::test_env::sh(),
            vec![
                "-c".to_owned(),
                "trap '' HUP; echo ignoring-$((6*7)); sleep 600; :".to_owned(),
            ],
        );
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let session = Session::new(
            9,
            Some(program),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        assert!(
            wait_for(&session, "ignoring-42"),
            "{}",
            session.visible_text()
        );
        let pid = session.child_pid().unwrap();
        drop(session);
        assert!(eventually_within(Duration::from_secs(15), || {
            !process_alive(pid)
        }));
    }

    #[test]
    fn exit_code_of_the_child_is_kept() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let program = Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), "echo bye-$((6*7)); exit 3".to_owned()],
        );
        let session = Session::new(
            8,
            Some(program),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while session.exit().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(session.exit(), Some(Some(3)));
        // The last output stays readable.
        assert!(wait_for(&session, "bye-42"), "{}", session.visible_text());
        // The loop reports its end; with the exit recorded first, that is no dead loop.
        let ended = session.loop_ended.clone().unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while !ended.load(Ordering::Acquire) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ended.load(Ordering::Acquire));
        assert!(!session.take_dead_loop());
    }

    #[test]
    fn requested_cursor_shape_wins_over_the_default() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 40,
            lines: 5,
        };
        let shell = crate::test_env::shell();
        let options = TermOptions {
            default_cursor_shape: CursorShape::Beam,
            ..TermOptions::default()
        };
        let session =
            Session::new(7, Some(shell), None, size, (8, 16), tx, options.clone()).unwrap();
        assert_eq!(session.term.lock().cursor_style().shape, CursorShape::Beam);

        // The program asks for a steady underline: that wins, even over a new default.
        session.write(b"printf '\\033[4 qok-%s\\n' $((6*7))\n".as_slice());
        assert!(wait_for(&session, "ok-42"));
        session.set_options(TermOptions {
            default_cursor_shape: CursorShape::Block,
            ..options
        });
        assert_eq!(
            session.term.lock().cursor_style().shape,
            CursorShape::Underline
        );

        // Resetting the request returns to the default.
        session.write(b"printf '\\033[0 qr-%s\\n' $((6*7))\n".as_slice());
        assert!(wait_for(&session, "r-42"));
        assert_eq!(session.term.lock().cursor_style().shape, CursorShape::Block);
    }
}

#[cfg(test)]
mod foreground_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn tpgid_is_read_after_the_command_name() {
        let stat = "4242 (ssh (x) y) S 4000 4242 4000 34816 4242 4194304 0 0";
        assert_eq!(foreground_pgid(stat), Some(4242));
        assert_eq!(foreground_pgid("1 (sh) S 0 1 1 0 -1 4194560"), None);
        assert_eq!(foreground_pgid("1 (sh) S 0 1 1 0 0 0"), None);
        assert_eq!(foreground_pgid("1 (sh) S 0"), None);
        assert_eq!(foreground_pgid("garbage"), None);
        assert_eq!(foreground_pgid(""), None);
    }

    #[test]
    fn the_process_group_is_read_after_the_command_name() {
        let stat = "4243 (ssh (x) y) S 4000 4242 4000 34816 4242 4194304 0 0";
        assert_eq!(stat_pgrp(stat), Some(4242));
        assert_eq!(stat_pgrp("1 (sh) S"), None);
        assert_eq!(stat_pgrp("1 (sh) S 0 -1"), None);
        assert_eq!(stat_pgrp("garbage"), None);
    }

    #[test]
    fn an_ssh_later_in_a_pipeline_wins() {
        let argv = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        // `cat cmds | ssh host bash`: the leader is `cat`.
        assert_eq!(
            preferred_argv(vec![argv("cat cmds"), argv("ssh host bash")]),
            Some(argv("ssh host bash"))
        );
        // The leader has ended: only the rest of the pipeline is left.
        assert_eq!(
            preferred_argv(vec![argv("tsh ssh user@node")]),
            Some(argv("tsh ssh user@node"))
        );
        // Without a connection the leader counts.
        assert_eq!(
            preferred_argv(vec![argv("sort"), argv("less")]),
            Some(argv("sort"))
        );
        assert_eq!(preferred_argv(Vec::new()), None);
    }

    #[test]
    fn the_rest_of_a_pipeline_is_seen_after_its_first_command_ended() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let session = Session::new(
            1,
            Some(crate::test_env::shell()),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        // `true` leads the process group and ends at once; `sleep` goes on.
        session.write(b"true | sleep 33\n".as_slice());
        let sleep = vec!["sleep".to_owned(), "33".to_owned()];
        let end = Instant::now() + Duration::from_secs(5);
        let mut seen = (None, None);
        while Instant::now() < end {
            seen = (session.foreground_command(), session.foreground_job());
            if seen.0.as_ref() == Some(&sleep) && seen.1.as_deref() == Some("sleep") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(seen, (Some(sleep), Some("sleep".to_owned())));
        let pid = session.io.as_ref().unwrap().child_pid;
        assert!(foreground_argvs(pid).iter().any(|argv| argv[0] == "sleep"));
        session.write(b"\x03".as_slice());
    }

    #[test]
    fn a_pipeline_of_a_nested_shell_is_seen() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let session = Session::new(
            1,
            Some(crate::test_env::shell()),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        // The nested `sh` leads the foreground process group; its pipeline runs in that group,
        // and `sleep` is a child of the nested `sh`, not of the pane's shell.
        session.write(b"sh -c 'true | sleep 34'\n".as_slice());
        let sleep = ["sleep", "34"];
        let pid = session.io.as_ref().unwrap().child_pid;
        let end = Instant::now() + Duration::from_secs(5);
        let mut argvs = Vec::new();
        while Instant::now() < end {
            argvs = foreground_argvs(pid);
            if argvs.iter().any(|argv| *argv == sleep) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(argvs.iter().any(|argv| *argv == sleep), "{argvs:?}");
        session.write(b"\x03".as_slice());
    }

    #[test]
    fn cmdline_is_split_on_nul() {
        assert_eq!(
            split_cmdline(b"ssh\0-l\0root\0host\0"),
            ["ssh", "-l", "root", "host"]
        );
        assert_eq!(split_cmdline(b"ssh\0\0host\0"), ["ssh", "", "host"]);
        assert_eq!(split_cmdline(b"sh"), ["sh"]);
        assert!(split_cmdline(b"").is_empty());
        assert!(split_cmdline(b"\0").is_empty());
        assert_eq!(split_cmdline(b"a\xff\0"), ["a\u{fffd}"]);
    }

    #[test]
    fn a_command_line_that_does_not_fit_is_not_read_cut() {
        let run = |size: usize| {
            let mut child = std::process::Command::new("sh")
                .args([
                    "-c",
                    "sleep 20; true",
                    "x",
                    &"a".repeat(size),
                    &"b".repeat(size),
                ])
                .stdin(std::process::Stdio::null())
                .spawn()
                .unwrap();
            // Right after the exec the kernel may still show the parent's line: wait until the
            // file is the child's own.
            let end = Instant::now() + Duration::from_secs(10);
            let path = format!("/proc/{}/cmdline", child.id());
            while Instant::now() < end
                && !std::fs::read(&path).is_ok_and(|raw| raw.starts_with(b"sh\0-c\0"))
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            let argv = read_cmdline(child.id());
            let _ = child.kill();
            let _ = child.wait();
            argv
        };
        // Below the limit the whole line is read; above it only the program is, so a long `ssh`
        // line can never lose its later `-J` or `-i` and read as another connection.
        assert_eq!(run(1000).map(|argv| argv.len()), Some(6));
        assert_eq!(
            run(MAX_CMDLINE_BYTES as usize / 2 + 100),
            Some(vec!["sh".to_owned()])
        );
    }

    #[test]
    fn a_long_ssh_line_in_a_pipeline_still_counts_as_remote() {
        let dir = crate::test_dir::TempDir::sub("foreground-remote-long");
        // Stands in for ssh: the name is what counts (a shell under that name).
        let ssh = dir.join("ssh");
        std::os::unix::fs::symlink("/bin/sh", &ssh).unwrap();
        let session = running_shell();
        let wait = |done: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(30);
            while Instant::now() < end && !done() {
                std::thread::sleep(Duration::from_millis(20));
            }
            done()
        };
        assert!(wait(&|| session.shell_in_front() == Some(true)));
        // `ssh <line longer than the limit> | cat`: the leader's line cannot be read whole, the
        // other members (cat, the sleep) are local programs.
        let long = MAX_CMDLINE_BYTES + 100;
        session.write(
            format!(
                "{} -c 'sleep 30; true' x \"$(head -c {long} /dev/zero | tr '\\0' a)\" | cat\n",
                ssh.display()
            )
            .into_bytes(),
        );
        assert!(wait(&|| session.shell_in_front() == Some(false)));
        assert!(wait(&|| foreground_argvs(
            session.io.as_ref().unwrap().child_pid
        )
        .iter()
        .any(|argv| argv.len() == 1 && argv[0].ends_with("/ssh"))));
        assert!(session.foreground_remote());
        session.write(b"\x03".as_slice());
    }

    fn running_shell() -> Session {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        Session::new(
            1,
            Some(crate::test_env::shell()),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap()
    }

    /// Waits up to five seconds for `done`.
    fn wait_for(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        done()
    }

    #[test]
    fn a_folder_is_trusted_only_when_the_shell_itself_reported_it() {
        let session = running_shell();
        let reported = |path: &str| {
            session
                .reported_cwd()
                .filter(|report| report.cwd.path == path)
        };
        // The shell's own printf (a builtin): the shell is in front.
        session.write(b"printf '\\033]7;file:///from-shell\\007'\n".as_slice());
        assert!(wait_for(|| reported("/from-shell").is_some()));
        assert!(reported("/from-shell").unwrap().from_shell);
        // A program run from the shell (as ssh would be) reports: kept, but not trusted.
        session.write(b"sh -c 'printf \"\\033]7;file:///from-child\\007\"; sleep 2'\n".as_slice());
        assert!(wait_for(|| reported("/from-child").is_some()));
        assert!(!reported("/from-child").unwrap().from_shell);
    }

    #[test]
    fn remote_programs_in_front_are_told_apart_from_local_ones() {
        let dir = crate::test_dir::TempDir::sub("foreground-remote");
        // Stands in for mosh's client: the name is what counts.
        let program = dir.join("mosh-client");
        std::fs::write(&program, "sleep 30\n").unwrap();
        let session = running_shell();
        assert!(wait_for(|| session.shell_in_front() == Some(true)));
        assert!(!session.foreground_remote());
        // A local program in front: not remote.
        session.write(b"sleep 30\n".as_slice());
        assert!(wait_for(|| session.shell_in_front() == Some(false)));
        assert!(!session.foreground_remote());
        session.write(b"\x03".as_slice());
        assert!(wait_for(|| session.shell_in_front() == Some(true)));
        // A remote one (run by an interpreter, as mosh is): remote.
        session.write(format!("sh {}\n", program.display()).into_bytes());
        assert!(wait_for(|| session.foreground_remote()));
        session.write(b"\x03".as_slice());
        assert!(wait_for(|| !session.foreground_remote()));
        // Without a process: never taken for local.
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let idle = Session::idle(1, size, (8, 16), tx, TermOptions::default());
        assert!(idle.foreground_remote());
    }

    #[test]
    fn foreground_command_of_a_running_shell() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        session.write(b"sleep 30\n".as_slice());
        let end = Instant::now() + Duration::from_secs(5);
        let mut seen = None;
        while Instant::now() < end {
            seen = session.foreground_command();
            if seen.as_deref() == Some(&["sleep".to_owned(), "30".to_owned()][..]) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(seen, Some(vec!["sleep".to_owned(), "30".to_owned()]));
        // Ctrl+C ends the sleep; the shell is in the foreground again.
        session.write(b"\x03".as_slice());
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end
            && session
                .foreground_command()
                .is_some_and(|argv| argv[0] == "sleep")
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_ne!(
            session
                .foreground_command()
                .map(|argv| argv[0].clone())
                .as_deref(),
            Some("sleep")
        );
    }

    #[test]
    fn bells_are_coalesced_until_handled_and_progress_is_kept_for_the_gui() {
        use crate::progress::{Progress, State, Update};
        let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 10,
            lines: 3,
        };
        let (_term, listener, wakeup, _exit, _images, signals) =
            new_term(1, size, tx, TermOptions::default());
        for _ in 0..5 {
            listener.send_event(Event::Bell);
        }
        let mut bells = 0;
        while let Ok((_, event)) = rx.try_recv() {
            bells += usize::from(matches!(event, Event::Bell));
        }
        assert_eq!(bells, 1, "one bell until the GUI handled it");
        signals.bell_pending.store(false, Ordering::Release);
        listener.send_event(Event::Bell);
        assert!(matches!(rx.try_recv(), Ok((_, Event::Bell))));
        // Progress: kept, and the GUI woken only when it changes.
        listener.report_progress(Update::Set(State::Normal, Some(30)));
        assert!(matches!(rx.try_recv(), Ok((_, Event::Wakeup))));
        signals.progress.lock().unwrap().1 = false;
        let _ = wakeup.swap(false, Ordering::AcqRel);
        listener.report_progress(Update::Set(State::Normal, Some(30)));
        assert!(rx.try_recv().is_err(), "nothing changed, nothing sent");
        assert_eq!(
            *signals.progress.lock().unwrap(),
            (
                Some(Progress {
                    state: State::Normal,
                    percent: 30
                }),
                false
            )
        );
    }

    #[test]
    fn job_names_are_made_harmless_and_short() {
        assert_eq!(job_name("vim\n"), "vim");
        assert_eq!(
            job_name("\u{1b}]0;x\u{7}top\n"),
            sanitize_title("\u{1b}]0;x\u{7}top")
        );
        assert_eq!(job_name(&"x".repeat(100)).chars().count(), MAX_JOB_NAME);
        assert_eq!(job_name("\n"), "a program");
    }

    #[test]
    fn the_foreground_job_is_a_program_other_than_the_shell() {
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let size = GridSize {
            columns: 80,
            lines: 24,
        };
        let shell = crate::test_env::shell();
        let session = Session::new(
            1,
            Some(shell),
            None,
            size,
            (8, 16),
            tx,
            TermOptions::default(),
        )
        .unwrap();
        // The idle shell: nothing to ask about (once it has started).
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && session.foreground_command().is_none() {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(session.foreground_job(), None);
        session.write(b"sleep 30\n".as_slice());
        let end = Instant::now() + Duration::from_secs(5);
        let mut seen = None;
        while Instant::now() < end {
            seen = session.foreground_job();
            // Between fork and exec the job still carries the shell's name.
            if seen.as_deref() == Some("sleep") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(seen.as_deref(), Some("sleep"));
        session.write(b"\x03".as_slice());
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end && session.foreground_job().is_some() {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(session.foreground_job(), None);
        // A session without a process never asks.
        let (tx, _rx) = iced::futures::channel::mpsc::unbounded();
        let idle = Session::idle(2, size, (8, 16), tx, TermOptions::default());
        assert_eq!(idle.foreground_job(), None);
    }

    #[test]
    fn the_pane_limit_follows_the_open_file_limit() {
        // The usual desktop limit of 1024: (1024 - 256) / 7 panes.
        assert_eq!(pane_limit(1024), 54);
        assert_eq!(pane_limit(512), 18);
        assert_eq!(pane_limit(65_536), MAX_PANES);
        assert_eq!(pane_limit(u64::MAX), MAX_PANES);
        assert_eq!(pane_limit(0), 16);
        assert_eq!(pane_limit(300), 16);
        assert!(soft_fd_limit() > 0);
    }
}
