// SPDX-License-Identifier: GPL-3.0-or-later
//! A look at the byte stream of a PTY on its way into the terminal core, to find
//! the shell-integration marks (OSC 133, see `osc133.rs`) at the right place.
//!
//! The terminal core does not report these sequences, and a mark is only useful
//! with the cursor position at the moment it was processed. So the PTY handed to
//! the core's event loop is wrapped ([`TapPty`]): its reader returns the bytes
//! unchanged, but never past the end of a mark. The event loop parses what it got
//! and then asks again; at that point the reader ends the loop's pass (the loop
//! gives up its lock on the terminal), and in the next pass, before anything else
//! is read, the mark is recorded with the terminal exactly in the state right
//! after the mark's sequence. Bytes behind the mark are held back until then.
//!
//! The bytes the terminal gets are the bytes the PTY delivered, in order, nothing
//! added, removed or changed; only the way they are cut into reads differs.
//! Without marks in the stream the reader just scans each read for them. The one exception:
//! an OSC string longer than `osc133::MAX_OSC` loses the bytes past that length (the core would
//! keep all of them in memory until the string ends, and a string that never ends would use
//! memory without limit); its terminator still comes through. A read call leaves out at most
//! `MAX_DROPPED_READ` such bytes and then ends the pass, as the core does after that much
//! parsed output, so the loop gets to its input and the GUI to the terminal.
//!
//! Inside a synchronized update (DEC mode 2026) the core holds the bytes back and applies
//! them all at its end, so the terminal is not in the state right after a mark there: such
//! marks are dropped (a missing prompt is better than one recorded on a wrong line).
//!
//! Image commands (kitty graphics, Sixel; see `graphics/`) are cut like marks. In the next
//! pass the command goes to the pane's decoder thread and the reader ends the pass at once
//! ("would block"), so the loop gives up its lease on the terminal while the image decodes (the
//! GUI would wait for it otherwise). Meanwhile the poller is told not to report the PTY as
//! readable (the loop polls it level-triggered and would spin), and nothing after the command
//! is handed out. The decoder wakes the loop when it is done, and that pass places the image
//! at the cursor right after its sequence, then goes on with the rest. After the child has
//! ended, image commands are dropped (there is no further pass to place them in).
//!
//! Inside a synchronized update the reader splits the update around an image instead of
//! dropping it: after the command it hands out an end of the update (`CSI ? 2026 l`, so the
//! core applies what it held back), places the image, and then begins the update again
//! (`CSI ? 2026 h`) before the rest. A Sixel image ended by a bare ESC (the start of the
//! next escape sequence, not `ESC \`) is not split: the added sequences would come between that
//! ESC and the rest of its sequence. Such an image is stored, not shown, like one that could not
//! be split.
//!
//! The reader also keeps the core's keyboard-mode stacks (kitty keyboard protocol) within a
//! limit (see `kbd_guard.rs`): a push past it ends the bytes handed out, and the next read
//! begins with a pop of one mode (`CSI < u`), which undoes it. These three sequences (the end
//! and begin of an update, the pop) are the only bytes the reader ever adds; they are not part
//! of a recording.
//!
//! While a pane's output is recorded (see `recorder.rs`), every chunk handed out is also
//! copied to the recorder's slot, and every mark recorded goes there too, right after the
//! bytes up to it (with the command as read from the screen for `C`); without a recording
//! that costs one atomic load each.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::tty::{ChildEvent, EventedPty, EventedReadWrite, Pty};
use polling::{Event as PollEvent, PollMode, Poller};

use crate::blocks;
use crate::graphics;
use crate::kbd_guard::{self, KeyboardStackGuard};
use crate::osc133::{Found, Mark, Scanner};
use crate::persist_client::{HeldPty, HeldReader, HeldWriter};
use crate::recorder;
use crate::session::Listener;
use crate::shell_modes;

/// The poll key the event loop uses for reading the PTY (`PTY_READ_WRITE_TOKEN` in the core).
const READ_KEY: usize = 0;
/// The poll key the event loop uses for the child's end (`PTY_CHILD_EVENT_TOKEN` in the core).
const CHILD_KEY: usize = 1;

/// How long the core keeps a synchronized update open without its end sequence after the last
/// begin (`SYNC_UPDATE_TIMEOUT` in vte); it ends it once the PTY has nothing more to read then.
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);

/// The end and the begin of a synchronized update, handed out around an image inside one.
const SYNC_END: &[u8] = b"\x1b[?2026l";
const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";

/// Most bytes of overlong OSC strings one read call leaves out before it ends the loop's pass
/// ("would block"; the PTY stays readable, the next pass reads on). Like the core's
/// `MAX_LOCKED_READ`, after which it ends a pass of parsed output; bytes left out never reach
/// that count, so without this limit a stream of them would keep the loop, and its lease on
/// the terminal, inside one read. After the exit the last pass ends there as well.
const MAX_DROPPED_READ: usize = u16::MAX as usize;

/// What the reader does with the marks and image commands it finds.
pub trait Sink {
    /// A mark is to be recorded (an image command carried out) now: the terminal is in the
    /// state right after its sequence and is not locked by the event loop. `place`: false for
    /// an image inside a synchronized update that could not be split (it is stored, not shown).
    fn resolve(&mut self, found: Found, at: Instant, place: bool);
    /// Make the event loop run another pass over the PTY (data is being held back).
    fn request_pass(&mut self);
    /// The loop has started that pass.
    fn pass_started(&mut self);
    /// Like `resolve`, for when the loop cannot be asked to end its pass: records the mark
    /// if the terminal is free right now. `false`: it was not, the mark is dropped.
    fn try_resolve(&mut self, found: Found, at: Instant, place: bool) -> bool;
    /// The reader is about to report "would block" while the loop still has bytes it could not
    /// parse (the terminal was busy): wait until the terminal is free, so the loop does not
    /// spin on read attempts meanwhile. Only called when the loop does not hold the terminal.
    fn wait_for_terminal(&mut self);
    /// An image command is to be carried out now (the terminal is in the state right after its
    /// sequence): start decoding it away from the event loop, and have the loop make another
    /// pass when that is done. `false`: there is nothing to wait for (images are off).
    fn start_decode(&mut self, cut: graphics::Cut) -> bool;
    /// If the image started last is decoded: apply it (the terminal is not locked by the
    /// loop and still in the state right after its sequence) and return `true`. `false`: it
    /// is still being decoded.
    fn finish_decode(&mut self, place: bool) -> bool;
    /// Forget the image being decoded (the child has ended).
    fn abandon_decode(&mut self);
    /// The bytes read now are a held shell's kept output being replayed (see
    /// `persist_client.rs`): old output, never recorded.
    fn replaying(&self) -> bool {
        false
    }
    /// A program reported its progress (`OSC 9;4`, see `progress.rs`). It needs no place in
    /// the terminal, so it is no cut: it is handed on as soon as it is scanned.
    fn progress(&mut self, _update: crate::progress::Update) {}
    /// The shell reported its folder (`OSC 7`, see `osc7.rs`): no cut either.
    fn cwd(&mut self, _cwd: crate::osc7::Cwd) {}
    /// `len` bytes of new output (not of a replay, not added by the reader) were read.
    fn output(&mut self, _len: usize) {}
}

/// Where the reader is in handing out a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    /// Nothing outstanding.
    Open,
    /// Bytes up to the end of a mark were handed out; the loop may not have parsed them yet.
    Delivered,
    /// The loop has parsed them and its pass was ended; the mark is recorded at the next read.
    Parsed,
    /// An image command is being decoded; nothing is handed out until it is applied.
    Decoding,
}

/// Reads from the PTY, cutting each read at the end of a mark (see the module description).
pub struct TapReader<R, S> {
    inner: R,
    sink: S,
    scanner: Scanner,
    /// Bytes read from the PTY that follow a mark and have not been handed out yet.
    pending: Vec<u8>,
    pending_from: usize,
    /// The largest buffer size seen: what the loop offers when it has nothing unparsed.
    full: usize,
    gate: Gate,
    /// What ends the bytes handed out, when it was found, and whether it lies inside a
    /// synchronized update.
    found: Option<(Found, Instant, bool)>,
    /// The end of the update was handed out after an image inside one (see the module
    /// description); the begin follows once the image is placed.
    split: bool,
    /// The image found last ends with a bare ESC that began the next escape sequence (see
    /// `Scanner::cut_after_esc`): the update is not split there, since the end and begin added
    /// would take that ESC's place.
    no_split: bool,
    /// Whether the image being decoded may be placed.
    decode_place: bool,
    /// The child has ended: the loop reads what is left in one last pass.
    exited: bool,
    /// Where the bytes handed out are copied to while the pane is recorded (see `recorder.rs`).
    recorder: Option<Arc<recorder::Slot>>,
    /// How many of the next bytes read are restored old content (a tmux pane's screen captured
    /// at attach, see `tmux_link.rs`): never copied to the recorder.
    restored: Option<Arc<AtomicUsize>>,
    /// When the core ends the open synchronized update on its own (see `next_mark`).
    sync_deadline: Option<Instant>,
    /// The PTY had nothing more to read since the update was last begun.
    drained: bool,
    /// The bytes of the read being scanned that are left out (see `Scanner::dropped`).
    dropped: Vec<std::ops::Range<usize>>,
    /// Follows the core's keyboard-mode stacks in the bytes handed out (see `kbd_guard.rs`).
    keyboard: KeyboardStackGuard,
    /// The bytes handed out last ended with a push over the limit: the pop comes next.
    pop_pending: bool,
    /// Another pass was asked for because bytes are held back without a cut (see
    /// `ask_again_if_held`); the next read takes the wake-up.
    held_wake: bool,
}

impl<R: Read, S: Sink> TapReader<R, S> {
    pub fn new(inner: R, sink: S) -> Self {
        Self {
            inner,
            sink,
            scanner: Scanner::new(),
            pending: Vec::new(),
            pending_from: 0,
            full: 0,
            gate: Gate::Open,
            found: None,
            split: false,
            no_split: false,
            decode_place: false,
            exited: false,
            recorder: None,
            restored: None,
            sync_deadline: None,
            drained: false,
            dropped: Vec::new(),
            keyboard: KeyboardStackGuard::new(),
            pop_pending: false,
            held_wake: false,
        }
    }

    /// Uses `scanner` (one that also finds image commands) instead of a plain one.
    pub fn with_scanner(mut self, scanner: Scanner) -> Self {
        self.scanner = scanner;
        self
    }

    /// Copies everything this reader hands out into `slot` while a recording runs.
    pub fn with_recorder(mut self, slot: Arc<recorder::Slot>) -> Self {
        self.recorder = Some(slot);
        self
    }

    /// Counts restored bytes off `restored` (see the field) as they are read.
    pub fn with_restored(mut self, restored: Option<Arc<AtomicUsize>>) -> Self {
        self.restored = restored;
        self
    }

    /// How many of the `len` bytes just read are restored content (taken off the count).
    fn take_restored(&self, len: usize) -> usize {
        self.restored.as_ref().map_or(0, |left| {
            left.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                Some(n - n.min(len))
            })
            .map_or(0, |n| n.min(len))
        })
    }

    /// The child process has ended. The event loop now reads what is left in a single
    /// last pass (so everything must come out of it): the reader stops ending passes (except
    /// after `MAX_DROPPED_READ` bytes of overlong OSC strings), and marks are only recorded
    /// where the terminal happens to be free.
    /// In that last pass the loop holds the terminal while it reads, so the marks of the
    /// final output are usually not recorded (their position cannot be told afterwards,
    /// and a wrong one is worse than none): a command that was still running when the
    /// shell ended stays unfinished and gives no notification.
    pub fn finish(&mut self) {
        self.exited = true;
    }

    /// Scans `bytes` for the next cut: a mark to record or image command to carry out (see
    /// `next_mark`), or a push past the keyboard-mode limit (then `pop_pending` is set); where
    /// to cut (just after it), with the mark or image, or the whole length and `None`.
    fn next_cut(&mut self, bytes: &[u8]) -> (usize, Option<(Found, bool)>) {
        // The guard looks first, on a copy: the bytes handed out end with a push over the
        // limit at the latest. The guard itself goes exactly as far as they do.
        let mut probe = self.keyboard.clone();
        let over = probe.scan(bytes);
        let limit = over.unwrap_or(bytes.len());
        let (len, found) = self.next_mark(&bytes[..limit]);
        if len == limit {
            self.keyboard = probe;
            self.pop_pending = over.is_some();
        } else {
            // A mark or an image comes first; the push (if any) is read again later.
            let _ = self.keyboard.scan(&bytes[..len]);
        }
        (len, found)
    }

    /// Scans `bytes` for the next mark to record or image command to carry out: where to
    /// cut (just after it) and what it is, with whether it lies inside a synchronized update;
    /// or the whole length and `None`. A mark inside an update is passed over (see the
    /// module description).
    fn next_mark(&mut self, bytes: &[u8]) -> (usize, Option<(Found, bool)>) {
        let now = Instant::now();
        // The core ended an update without its end sequence: the PTY ran dry after the timeout.
        if self.drained && self.sync_deadline.is_some_and(|deadline| now >= deadline) {
            self.scanner.end_sync();
        }
        let mut offset = 0;
        loop {
            let found = self.scanner.scan_found(&bytes[offset..]);
            let base = offset;
            self.dropped.extend(
                self.scanner
                    .dropped()
                    .iter()
                    .map(|range| range.start + base..range.end + base),
            );
            if let Some(update) = self.scanner.take_progress() {
                self.sink.progress(update);
            }
            if let Some(cwd) = self.scanner.take_cwd() {
                self.sink.cwd(cwd);
            }
            if self.scanner.take_sync_begun() {
                self.sync_deadline = Some(now + SYNC_TIMEOUT);
                self.drained = false;
            }
            match found {
                Some((end, found)) => {
                    offset += end;
                    // After the child has ended no image is placed any more (see
                    // `Sink::try_resolve`), so an image command is no cut. Cutting there would
                    // even hand out nothing at all for a Sixel image whose closing ESC ended
                    // the previous read (it ends at offset 0 of this one): an empty read ends
                    // the last pass with the rest of the output still unread.
                    if self.exited && matches!(found, Found::Graphics(_)) {
                        continue;
                    }
                    let in_sync = self.scanner.in_sync();
                    if matches!(found, Found::Graphics(_)) || !in_sync {
                        self.no_split = self.scanner.cut_after_esc();
                        return (offset, Some((found, in_sync)));
                    }
                }
                None => return (bytes.len(), None),
            }
        }
    }

    /// Notes what ends the bytes just handed out.
    fn deliver(&mut self, found: Option<(Found, bool)>) {
        if let Some((found, in_sync)) = found {
            self.found = Some((found, Instant::now(), in_sync));
            self.gate = Gate::Delivered;
            // The loop may end its pass right after parsing this read (it does so after a
            // large amount of data) without asking again: make sure there is another pass
            // that records the mark and brings what is held back. (After the exit there
            // is no other pass.)
            if !self.exited {
                self.sink.request_pass();
            }
        } else {
            self.ask_again_if_held();
        }
    }

    /// Bytes held back without a cut (the pop after a push over the keyboard-mode limit and
    /// the rest of that read, or held-back bytes that did not fit into the buffer): the loop
    /// may end its pass now, after a large amount of data, and the PTY may have been read
    /// empty, so ask for another pass. The read that hands them out takes the wake-up again
    /// (it is level-triggered: a wake-up left in place would make the loop spin).
    fn ask_again_if_held(&mut self) {
        if (self.pop_pending || self.pending_from < self.pending.len()) && !self.exited {
            self.sink.request_pass();
            self.held_wake = true;
        }
    }

    /// The bytes handed out end with an image inside a synchronized update that has not
    /// been split yet (and may be: not right after an ESC that began the next sequence).
    fn wants_split(&self) -> bool {
        !self.split && !self.no_split && matches!(self.found, Some((Found::Graphics(_), _, true)))
    }
}

impl<R: Read, S: Sink> Read for TapReader<R, S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = self.read_tapped(buf);
        if let Ok((len, false)) = &result {
            // Old content shown again (a tmux pane's captured screen, a kept shell's replay)
            // is no new output: it is never recorded.
            let restored = self.take_restored(*len);
            if !self.sink.replaying() {
                self.sink.output(len.saturating_sub(restored));
            }
            if let Some(slot) = self.recorder.as_ref().filter(|_| !self.sink.replaying()) {
                // Exactly the bytes the program sent, in order (not the ones the reader added).
                slot.feed(&buf[restored..*len]);
            }
        }
        result.map(|(len, _)| len)
    }
}

impl<R: Read, S: Sink> TapReader<R, S> {
    /// Like `read`; `true` with the length: the reader added these bytes itself.
    fn read_tapped(&mut self, buf: &mut [u8]) -> io::Result<(usize, bool)> {
        if buf.is_empty() {
            return Ok((0, false));
        }
        // The loop reads into the rest of its buffer, so a buffer of the full size
        // means that everything it read before has been parsed.
        self.full = self.full.max(buf.len());
        match self.gate {
            Gate::Open => {}
            Gate::Delivered | Gate::Parsed if self.exited => {
                if buf.len() < self.full {
                    // Not parsed yet: wait for the terminal like before.
                    self.sink.wait_for_terminal();
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.gate = Gate::Open;
                if let Some((found, at, in_sync)) = self.found.take() {
                    self.sink.try_resolve(found, at, !in_sync);
                }
            }
            Gate::Delivered => {
                if buf.len() == self.full && self.wants_split() && buf.len() >= SYNC_END.len() {
                    // Parsed: end the update, so the core applies what it held back.
                    buf[..SYNC_END.len()].copy_from_slice(SYNC_END);
                    self.split = true;
                    return Ok((SYNC_END.len(), true));
                }
                if buf.len() == self.full {
                    // Parsed. Reporting "nothing more" ends the pass, and with it the loop's
                    // hold on the terminal; the mark is recorded in the next one.
                    self.gate = Gate::Parsed;
                    self.sink.request_pass();
                }
                // Not parsed yet (the terminal was busy): the loop wants its lock. It would retry
                // at once, so the wait for the lock happens here instead of in a busy loop.
                if buf.len() < self.full {
                    self.sink.wait_for_terminal();
                }
                return Err(io::ErrorKind::WouldBlock.into());
            }
            Gate::Decoding => {
                if self.exited {
                    // No further pass would place it.
                    self.sink.abandon_decode();
                } else {
                    // Wake-ups are taken first: the decoder's, if it finishes after the look
                    // below, stays and brings another pass.
                    self.sink.pass_started();
                    if !self.sink.finish_decode(self.decode_place) {
                        // Still decoding: end the pass without holding anything.
                        return Err(io::ErrorKind::WouldBlock.into());
                    }
                }
                self.gate = Gate::Open;
                if let Some(begin) = self.begin_again(buf) {
                    return Ok((begin, true));
                }
            }
            Gate::Parsed => {
                self.gate = Gate::Open;
                match self.found.take() {
                    Some((Found::Graphics(cut), _, in_sync)) => {
                        self.sink.pass_started();
                        if self.sink.start_decode(cut) {
                            // The pass ends here; the decoder asks for the next one.
                            self.gate = Gate::Decoding;
                            self.decode_place = !in_sync || self.split;
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                    }
                    Some((found, at, in_sync)) => {
                        self.sink.resolve(found, at, !in_sync || self.split);
                    }
                    None => {}
                }
                self.sink.pass_started();
                if let Some(begin) = self.begin_again(buf) {
                    return Ok((begin, true));
                }
            }
        }

        if std::mem::take(&mut self.held_wake) {
            self.sink.pass_started();
        }
        if self.pop_pending {
            // Before anything else: undo the push over the keyboard-mode limit.
            if buf.len() < kbd_guard::POP.len() {
                // The loop parses what it has and comes back with room.
                self.ask_again_if_held();
                return Err(io::ErrorKind::WouldBlock.into());
            }
            buf[..kbd_guard::POP.len()].copy_from_slice(kbd_guard::POP);
            self.pop_pending = false;
            // The rest of the read that ended with the push is still held back.
            self.ask_again_if_held();
            return Ok((kbd_guard::POP.len(), true));
        }
        self.hand_out(buf)
    }

    /// After an image that split a synchronized update: begins the update again in `buf`
    /// before the rest of it; the length handed out.
    fn begin_again(&mut self, buf: &mut [u8]) -> Option<usize> {
        if std::mem::take(&mut self.split) && buf.len() >= SYNC_BEGIN.len() {
            buf[..SYNC_BEGIN.len()].copy_from_slice(SYNC_BEGIN);
            self.sync_deadline = Some(Instant::now() + SYNC_TIMEOUT);
            self.drained = false;
            return Some(SYNC_BEGIN.len());
        }
        None
    }

    /// Hands out held-back bytes, or reads new ones, up to the next cut.
    fn hand_out(&mut self, buf: &mut [u8]) -> io::Result<(usize, bool)> {
        // Bytes of overlong OSC strings left out in this call (see `MAX_DROPPED_READ`).
        let mut left_out = 0;
        loop {
            let (len, found) = if self.pending_from < self.pending.len() {
                let rest = &self.pending[self.pending_from..];
                let take = rest.len().min(buf.len());
                // Only the first `len` bytes count as handed out.
                buf[..take].copy_from_slice(&rest[..take]);
                let (len, found) = self.next_cut(&buf[..take]);
                self.pending_from += len;
                if self.pending_from == self.pending.len() {
                    self.pending.clear();
                    self.pending_from = 0;
                }
                (len, found)
            } else {
                if left_out >= MAX_DROPPED_READ {
                    // Nothing held back (the check comes before a new read), so a level-
                    // triggered poll still reports the rest; `drained` stays as it was.
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                let got = match self.inner.read(buf) {
                    Ok(got) => got,
                    Err(err) => {
                        if err.kind() == io::ErrorKind::WouldBlock {
                            // Nothing more to read right now (see `next_mark`).
                            self.drained = true;
                        }
                        // The program ended while the loop still holds bytes it has not parsed
                        // (the terminal was busy): the core drops them on any error but "would
                        // block", which would cost the program's last output. Once parsed, the
                        // hang-up is reported.
                        if err.raw_os_error() == Some(libc::EIO) && buf.len() < self.full {
                            self.sink.wait_for_terminal();
                            return Err(io::ErrorKind::WouldBlock.into());
                        }
                        return Err(err);
                    }
                };
                if got == 0 {
                    return Ok((0, false));
                }
                let (len, found) = self.next_cut(&buf[..got]);
                if len < got {
                    self.pending.clear();
                    self.pending.extend_from_slice(&buf[len..got]);
                    self.pending_from = 0;
                }
                (len, found)
            };
            let kept = leave_out(buf, len, &mut self.dropped);
            // All of it was the rest of an overlong OSC string: an empty read would end the
            // pass (and after the exit, the last one), so read on, up to `MAX_DROPPED_READ`.
            if kept == 0 && len > 0 && found.is_none() && !self.pop_pending {
                left_out += len;
                continue;
            }
            self.deliver(found);
            return Ok((kept, false));
        }
    }
}

/// Moves the bytes of `buf[..len]` outside the ranges `dropped` (ordered, inside `..len`) to
/// the front, and empties `dropped`; how many bytes are left.
fn leave_out(buf: &mut [u8], len: usize, dropped: &mut Vec<std::ops::Range<usize>>) -> usize {
    let mut kept = 0;
    let mut from = 0;
    for range in dropped.drain(..) {
        buf.copy_within(from..range.start, kept);
        kept += range.start - from;
        from = range.end;
    }
    buf.copy_within(from..len, kept);
    kept + len - from
}

/// The PTY's registration with the event loop's poller, shared by [`TapPty`] (which the loop
/// registers) and its sink (which stops the PTY from being reported as readable while an image
/// decodes, see the module description).
#[derive(Default)]
struct Registration {
    poll: Option<Arc<Poller>>,
    /// What the loop asked for last, and how.
    interest: Option<(PollEvent, PollMode)>,
    /// Reading is paused: the PTY is registered without "readable".
    paused: bool,
}

impl Registration {
    /// What the PTY is registered for: what the loop asked for, without "readable" while
    /// paused.
    fn effective(&self, mut interest: PollEvent) -> PollEvent {
        interest.readable &= !self.paused;
        interest
    }

    /// Pauses or resumes reading the PTY `fd` (registered as the loop asked for).
    fn set_reading(&mut self, fd: BorrowedFd<'_>, on: bool) {
        if self.paused != on {
            return;
        }
        self.paused = !on;
        let (Some(poll), Some((mut interest, mode))) = (&self.poll, self.interest) else {
            return;
        };
        interest.key = READ_KEY;
        if let Err(err) = poll.modify_with_mode(fd, self.effective(interest), mode) {
            log::warn!("pausing the PTY for an image failed: {err}");
        }
    }
}

/// Where the output comes from.
pub enum Source {
    Local(File),
    Held(HeldReader),
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Local(file) => file.read(buf),
            Self::Held(reader) => reader.read(buf),
        }
    }
}

/// Where the input goes.
pub enum Out {
    Local(File),
    Held(HeldWriter),
}

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Local(file) => file.write(buf),
            Self::Held(writer) => writer.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Local(file) => file.flush(),
            Self::Held(writer) => writer.flush(),
        }
    }
}

/// The real sink: records the mark in the pane's blocks (or carries out the image command)
/// and wakes the event loop through a socket.
pub struct PtySink {
    term: Arc<FairMutex<Term<Listener>>>,
    blocks: blocks::Shared,
    images: graphics::Shared,
    decoder: graphics::Decoder,
    listener: Listener,
    /// Written to ask for another pass; the read end is registered with the event loop's poller.
    wake_tx: UnixStream,
    wake_rx: UnixStream,
    registration: Arc<Mutex<Registration>>,
    /// The PTY's own descriptor (the one registered with the poller; owned by [`TapPty`]).
    pty_fd: RawFd,
    /// The pane's recorder: marks go there too while a recording runs (see `recorder.rs`).
    recorder: Arc<recorder::Slot>,
    /// The process the PTY was started with (the shell): its own marks reset the modes (see
    /// [`PtySink::shell_mark`]).
    shell_pid: libc::pid_t,
}

impl PtySink {
    /// Hands a recorded mark on to a running recording (the terminal is locked by the caller:
    /// lock order terminal, then blocks).
    fn forward_mark(&self, mark: Mark) {
        self.listener.mark_seen(mark);
        // Marks of replayed output are as old as the output.
        if !self.recorder.is_active() || self.listener.replaying() {
            return;
        }
        let typed = if mark == Mark::OutputStart {
            blocks::lock(&self.blocks).running_typed()
        } else {
            None
        };
        self.recorder.mark(mark, typed);
    }

    /// Commands that finished in replayed output (a held shell's kept output, see
    /// `persist_client.rs`) are history: their blocks stay, but they never count as just
    /// finished (no rules, no notices).
    fn forget_replayed(&self) {
        if self.listener.replaying() {
            let _ = blocks::lock(&self.blocks).take_finished();
        }
    }

    /// A prompt mark of the shell itself, while it is in the foreground (not one a remote
    /// shell sends through ssh, or a program prints): at the prompt's start the modes a
    /// program left behind are reset, at its end the shell's own modes are noted (see
    /// `shell_modes.rs`). Lock order: terminal (held by the caller), then blocks.
    fn shell_mark(&self, term: &mut Term<Listener>, mark: Mark) {
        if !matches!(mark, Mark::PromptStart | Mark::PromptEnd) || !self.shell_in_front() {
            return;
        }
        if mark == Mark::PromptStart {
            // Before the first prompt's end nothing of the shell is known: what it set itself
            // stays (readline turns on bracketed paste before it prints the prompt).
            let shell = blocks::lock(&self.blocks)
                .shell_modes()
                .unwrap_or_else(|| shell_modes::snapshot(*term.mode()));
            shell_modes::restore(term, Some(shell));
        } else {
            blocks::lock(&self.blocks).set_shell_modes(shell_modes::snapshot(*term.mode()));
        }
    }

    /// Whether the shell is the foreground process group of the PTY.
    fn shell_in_front(&self) -> bool {
        // SAFETY: `tcgetpgrp` only reads; the descriptor is open as long as the `TapPty` that
        // owns this sink exists (see `set_reading`).
        let group = unsafe { libc::tcgetpgrp(self.pty_fd) };
        group > 0 && group == self.shell_pid
    }

    fn set_reading(&self, on: bool) {
        // SAFETY: the descriptor belongs to the `Pty` of the `TapPty` that owns this sink (as
        // its reader's sink); it is open as long as that `TapPty` exists, and this is only
        // called from the reader while the event loop uses it.
        let fd = unsafe { BorrowedFd::borrow_raw(self.pty_fd) };
        self.registration
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_reading(fd, on);
    }
}

impl Sink for PtySink {
    fn replaying(&self) -> bool {
        self.listener.replaying()
    }

    fn resolve(&mut self, found: Found, at: Instant, _place: bool) {
        match found {
            Found::Mark(mark) => {
                // Lock order: terminal, then blocks.
                let mut term = self.term.lock_unfair();
                self.shell_mark(&mut term, mark);
                blocks::record_guarded(&self.blocks, &term, mark, at);
                self.forget_replayed();
                self.forward_mark(mark);
            }
            // Images go through `start_decode`.
            Found::Graphics(_) => {}
        }
        // The GUI redraws and looks for finished commands.
        self.listener.send_event(Event::Wakeup);
    }

    fn start_decode(&mut self, cut: graphics::Cut) -> bool {
        if !self.decoder.start(cut) {
            return false;
        }
        self.set_reading(false);
        true
    }

    fn finish_decode(&mut self, place: bool) -> bool {
        let graphics::Decoded::Done(prepared) = self.decoder.take() else {
            return false;
        };
        self.set_reading(true);
        // The reply goes to the program like other answers of the terminal (in order, before
        // anything the core answers to the bytes after the command).
        if let Some(reply) = prepared
            .and_then(|prepared| graphics::apply_guarded(&self.images, &self.term, prepared, place))
        {
            self.listener.send_event(Event::PtyWrite(reply));
        }
        self.listener.send_event(Event::Wakeup);
        true
    }

    fn abandon_decode(&mut self) {
        self.decoder.abandon();
        self.set_reading(true);
    }

    fn progress(&mut self, update: crate::progress::Update) {
        self.listener.report_progress(update);
    }

    fn cwd(&mut self, cwd: crate::osc7::Cwd) {
        self.listener.report_cwd(cwd);
    }

    fn output(&mut self, len: usize) {
        self.listener.output_read(len);
    }

    fn request_pass(&mut self) {
        // A full socket buffer means a pass is requested already.
        let _ = (&self.wake_tx).write(&[1]);
    }

    fn try_resolve(&mut self, found: Found, at: Instant, _place: bool) -> bool {
        match found {
            Found::Mark(mark) => {
                let Some(mut term) = self.term.try_lock_unfair() else {
                    return false;
                };
                self.shell_mark(&mut term, mark);
                blocks::record_guarded(&self.blocks, &term, mark, at);
                self.forget_replayed();
                self.forward_mark(mark);
            }
            // After the child has ended there is no pass to place an image in.
            Found::Graphics(_) => return false,
        }
        self.listener.send_event(Event::Wakeup);
        true
    }

    fn wait_for_terminal(&mut self) {
        // The loop holds no guard here (it has unparsed bytes, which means its lock attempt
        // failed), only its lease; the GUI holds the lock for a short time and never waits for us.
        drop(self.term.lock_unfair());
    }

    fn pass_started(&mut self) {
        let mut sink = [0u8; 16];
        while matches!((&self.wake_rx).read(&mut sink), Ok(n) if n > 0) {}
    }
}

/// Reports the end of the event loop: sets the flag, then wakes the GUI once.
///
/// The core deregisters the PTY at every regular end of its loop (see `TapPty::deregister`).
/// A panic in the loop thread drops the PTY while unwinding, and a failed registration hands
/// it back as the thread's result, which is dropped when the (detached) thread ends. So the
/// end is always reported, without anyone polling the thread.
pub struct LoopEnd {
    ended: Arc<AtomicBool>,
    wake: Box<dyn Fn() + Send>,
}

impl LoopEnd {
    pub fn new(ended: Arc<AtomicBool>, wake: impl Fn() + Send + 'static) -> Self {
        Self {
            ended,
            wake: Box::new(wake),
        }
    }

    fn signal(&self) {
        // The flag is set before the wake-up, so the GUI sees it when the wake-up arrives.
        if !self.ended.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }
}

impl Drop for LoopEnd {
    fn drop(&mut self) {
        self.signal();
    }
}

/// What the event loop reads and writes: a PTY with its child, a pane connection to the session
/// service whose shell is held there (see `persist_client.rs`), or one end of a socket pair
/// without any process (a tmux pane, see `Session::virtual_pane`).
pub enum PtyBackend {
    Local(Pty),
    Held(HeldPty),
    Virtual(VirtualEnd),
}

/// The session's side of a pane without a process: `file` is read and written like a PTY;
/// `end` becomes readable (a byte, or EOF) when the far side is done, which ends the loop.
pub struct VirtualEnd {
    file: File,
    end: UnixStream,
    /// How many of the next bytes in `file` are restored old content (see `TapReader`).
    restored: Arc<AtomicUsize>,
}

impl VirtualEnd {
    /// `file` and `end` are made nonblocking here.
    pub fn new(file: UnixStream, end: UnixStream, restored: Arc<AtomicUsize>) -> io::Result<Self> {
        file.set_nonblocking(true)?;
        end.set_nonblocking(true)?;
        Ok(Self {
            file: File::from(std::os::fd::OwnedFd::from(file)),
            end,
            restored,
        })
    }
}

impl PtyBackend {
    /// # Safety
    /// As `EventedReadWrite::register`: the sources outlive their registration.
    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        mut interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        match self {
            PtyBackend::Local(pty) => {
                // SAFETY: what the caller promised for `self` holds for the PTY in it.
                unsafe { pty.register(poll, interest, mode) }
            }
            PtyBackend::Held(held) => {
                // SAFETY: what the caller promised for `self` holds for the connection in it.
                unsafe { held.register(poll, interest, mode) }
            }
            PtyBackend::Virtual(end) => {
                interest.key = READ_KEY;
                // SAFETY: both sources live in `self` and are removed in `deregister`.
                unsafe {
                    poll.add_with_mode(&end.file, interest, mode)?;
                    poll.add_with_mode(&end.end, PollEvent::readable(CHILD_KEY), PollMode::Level)
                }
            }
        }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        mut interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        match self {
            PtyBackend::Local(pty) => pty.reregister(poll, interest, mode),
            PtyBackend::Held(held) => held.reregister(poll, interest, mode),
            PtyBackend::Virtual(end) => {
                interest.key = READ_KEY;
                poll.modify_with_mode(&end.file, interest, mode)
            }
        }
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        match self {
            PtyBackend::Local(pty) => pty.deregister(poll),
            PtyBackend::Held(held) => held.deregister(poll),
            PtyBackend::Virtual(end) => {
                let _ = poll.delete(&end.end);
                poll.delete(&end.file)
            }
        }
    }

    fn next_child_event(&mut self) -> Option<ChildEvent> {
        match self {
            PtyBackend::Local(pty) => pty.next_child_event(),
            PtyBackend::Held(held) => held.next_child_event(),
            // A byte or EOF on `end`: the far side is done (no exit status: no process).
            PtyBackend::Virtual(end) => match (&end.end).read(&mut [0u8; 1]) {
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => None,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => None,
                _ => Some(ChildEvent::Exited(None)),
            },
        }
    }

    fn on_resize(&mut self, window_size: WindowSize) {
        match self {
            PtyBackend::Local(pty) => pty.on_resize(window_size),
            PtyBackend::Held(held) => held.resize(window_size),
            // No PTY to tell for a virtual pane (its size is decided on the far side).
            PtyBackend::Virtual(_) => {}
        }
    }
}

/// The PTY of a session with the tap in its reader; used by the terminal core's event loop.
pub struct TapPty {
    pty: PtyBackend,
    reader: TapReader<Source, PtySink>,
    writer: TapWriter,
    /// The read end of the wake-up socket, for the poller (a copy of the sink's).
    wake: UnixStream,
    registration: Arc<Mutex<Registration>>,
    end: LoopEnd,
}

impl TapPty {
    pub fn new(
        mut pty: PtyBackend,
        term: Arc<FairMutex<Term<Listener>>>,
        blocks: blocks::Shared,
        images: graphics::Shared,
        listener: Listener,
        recorder: Arc<recorder::Slot>,
        end: LoopEnd,
    ) -> io::Result<Self> {
        let (wake_tx, wake_rx) = UnixStream::pair()?;
        wake_tx.set_nonblocking(true)?;
        wake_rx.set_nonblocking(true)?;
        let wake = wake_rx.try_clone()?;
        let (source, out, pty_fd) = match &mut pty {
            PtyBackend::Local(local) => (
                Source::Local(local.file().try_clone()?),
                Out::Local(local.file().try_clone()?),
                local.file().as_raw_fd(),
            ),
            PtyBackend::Held(held) => (
                Source::Held(
                    held.take_reader()
                        .ok_or_else(|| io::Error::other("no reader"))?,
                ),
                Out::Held(held.writer()),
                held.read_fd().as_raw_fd(),
            ),
            PtyBackend::Virtual(end) => (
                Source::Local(end.file.try_clone()?),
                Out::Local(end.file.try_clone()?),
                end.file.as_raw_fd(),
            ),
        };
        let writer = TapWriter {
            file: out,
            listener: listener.clone(),
        };
        let scanner = Scanner::with_images(images.clone());
        // The decoder's thread asks for another pass when an image is decoded.
        let decoder_wake = wake_tx.try_clone()?;
        let decoder = graphics::Decoder::new(images.clone(), move || {
            let _ = (&decoder_wake).write(&[1]);
        });
        let registration = Arc::new(Mutex::new(Registration::default()));
        let restored = match &pty {
            PtyBackend::Virtual(end) => Some(end.restored.clone()),
            _ => None,
        };
        let sink = PtySink {
            term,
            blocks,
            images,
            decoder,
            listener,
            wake_tx,
            wake_rx,
            registration: registration.clone(),
            pty_fd,
            recorder: recorder.clone(),
            // Only a local PTY has its shell here; a held shell's marks reset nothing (its
            // foreground group cannot be read on this side).
            shell_pid: match &pty {
                PtyBackend::Local(pty) => libc::pid_t::try_from(pty.child().id()).unwrap_or(-1),
                _ => -1,
            },
        };
        Ok(Self {
            pty,
            reader: TapReader::new(source, sink)
                .with_scanner(scanner)
                .with_recorder(recorder)
                .with_restored(restored),
            writer,
            wake,
            registration,
            end,
        })
    }
}

impl TapPty {
    fn registration(&self) -> std::sync::MutexGuard<'_, Registration> {
        self.registration
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The PTY's writer for the event loop: it tells the listener how much of the input (keyboard,
/// pastes, the terminal's answers) went out, so answers stop queueing while a program does not
/// read (see `session::MAX_BACKLOG`).
pub struct TapWriter {
    file: Out,
    listener: Listener,
}

impl Write for TapWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.file.write(buf)?;
        self.listener.input_written(written);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl EventedReadWrite for TapPty {
    type Reader = TapReader<Source, PtySink>;
    type Writer = TapWriter;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        {
            let mut registration = self.registration();
            registration.poll = Some(poll.clone());
            registration.interest = Some((interest, mode));
        }
        // SAFETY: the sources outlive their registration (they are removed in `deregister`
        // before the event loop drops them), as the trait demands.
        unsafe {
            self.pty.register(poll, interest, mode)?;
            // Readable as long as a wake-up byte is in the socket: another read pass.
            poll.add_with_mode(&self.wake, PollEvent::readable(READ_KEY), PollMode::Level)
        }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: PollEvent,
        mode: PollMode,
    ) -> io::Result<()> {
        let effective = {
            let mut registration = self.registration();
            registration.interest = Some((interest, mode));
            registration.effective(interest)
        };
        self.pty.reregister(poll, effective, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        let _ = poll.delete(&self.wake);
        let result = self.pty.deregister(poll);
        // The core deregisters only when its loop ends.
        self.end.signal();
        result
    }

    fn reader(&mut self) -> &mut Self::Reader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut TapWriter {
        &mut self.writer
    }
}

/// A local child that is still there when its pane closes gets SIGKILL this long after SIGHUP.
const END_GRACE: Duration = Duration::from_secs(5);

impl Drop for TapPty {
    fn drop(&mut self) {
        // The core's PTY sends SIGHUP to the child when dropped and then waits for it: one that
        // ignores SIGHUP would keep running, and this thread waiting, forever.
        if let PtyBackend::Local(pty) = &mut self.pty {
            if !self.reader.exited {
                end_child(pty);
            }
        }
    }
}

/// SIGHUP to the group of a child that has not exited, SIGKILL after [`END_GRACE`] if it is
/// still there. The child is not reaped before, so its group id cannot be another's.
fn end_child(pty: &mut Pty) {
    let Ok(pid) = libc::pid_t::try_from(pty.child().id()) else {
        return;
    };
    if pid <= 1 {
        return;
    }
    // SAFETY: kill only sends a signal; a negative id names the child's own group.
    unsafe { libc::kill(-pid, libc::SIGHUP) };
    let until = Instant::now() + END_GRACE;
    while Instant::now() < until {
        if matches!(pty.next_child_event(), Some(ChildEvent::Exited(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // SAFETY: as above.
    unsafe { libc::kill(-pid, libc::SIGKILL) };
}

impl EventedPty for TapPty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        let event = self.pty.next_child_event();
        if matches!(event, Some(ChildEvent::Exited(_))) {
            self.reader.finish();
        }
        event
    }
}

impl OnResize for TapPty {
    fn on_resize(&mut self, window_size: WindowSize) {
        // Images are sized in the cells programs are told about.
        self.reader
            .sink
            .images
            .set_cell(window_size.cell_width, window_size.cell_height);
        self.pty.on_resize(window_size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osc133::Mark;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::os::fd::AsFd;
    use std::rc::Rc;

    /// The size of the buffer the loop offers; any size works as long as it is constant.
    const FULL: usize = 64;

    /// What the "terminal" has parsed and what happened, shared by the test pieces.
    #[derive(Default)]
    struct World {
        /// Everything the event loop has parsed, in order.
        parsed: Vec<u8>,
        /// Each recorded mark with the number of bytes parsed at that moment.
        marks: Vec<(Mark, usize)>,
        /// Each image command with the bytes parsed at that moment and whether it may be placed.
        cuts: Vec<(graphics::Cut, usize, bool)>,
        wake_requested: bool,
        locked: bool,
        /// The image command being decoded.
        decoding: Option<graphics::Cut>,
        /// How many more looks at the decoder find it still busy (per image).
        decode_waits: usize,
        decode_waits_left: usize,
        /// Times the reader waited for the terminal.
        waits: usize,
        /// What the reads bring now is a kept shell's replayed output.
        replaying: bool,
    }

    struct TestSink(Rc<RefCell<World>>);

    impl Sink for TestSink {
        fn replaying(&self) -> bool {
            self.0.borrow().replaying
        }
        fn resolve(&mut self, found: Found, _at: Instant, place: bool) {
            let mut world = self.0.borrow_mut();
            assert!(
                !world.locked,
                "the mark is resolved while the loop holds the terminal"
            );
            let parsed = world.parsed.len();
            match found {
                Found::Mark(mark) => world.marks.push((mark, parsed)),
                Found::Graphics(cut) => world.cuts.push((cut, parsed, place)),
            }
        }
        fn request_pass(&mut self) {
            self.0.borrow_mut().wake_requested = true;
        }
        fn pass_started(&mut self) {
            self.0.borrow_mut().wake_requested = false;
        }
        fn wait_for_terminal(&mut self) {
            self.0.borrow_mut().waits += 1;
        }
        fn start_decode(&mut self, cut: graphics::Cut) -> bool {
            let mut world = self.0.borrow_mut();
            assert!(world.decoding.is_none(), "one image at a time");
            world.decoding = Some(cut);
            world.decode_waits_left = world.decode_waits;
            // The decoder asks for a pass when it is done.
            world.wake_requested = true;
            true
        }
        fn finish_decode(&mut self, place: bool) -> bool {
            let mut world = self.0.borrow_mut();
            assert!(
                !world.locked,
                "an image is placed while the loop holds the terminal"
            );
            if world.decode_waits_left > 0 {
                world.decode_waits_left -= 1;
                world.wake_requested = true;
                return false;
            }
            let cut = world.decoding.take().expect("an image being decoded");
            let parsed = world.parsed.len();
            world.cuts.push((cut, parsed, place));
            true
        }
        fn abandon_decode(&mut self) {
            self.0.borrow_mut().decoding = None;
        }
        fn try_resolve(&mut self, found: Found, _at: Instant, place: bool) -> bool {
            let mut world = self.0.borrow_mut();
            if world.locked {
                return false;
            }
            let parsed = world.parsed.len();
            match found {
                Found::Mark(mark) => world.marks.push((mark, parsed)),
                Found::Graphics(cut) => world.cuts.push((cut, parsed, place)),
            }
            true
        }
    }

    /// A PTY that delivers the queued pieces one per read and then would block.
    struct Pipe(VecDeque<Vec<u8>>);

    impl Read for Pipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let Some(piece) = self.0.front_mut() else {
                return Err(io::ErrorKind::WouldBlock.into());
            };
            let n = piece.len().min(buf.len());
            buf[..n].copy_from_slice(&piece[..n]);
            piece.drain(..n);
            if piece.is_empty() {
                self.0.pop_front();
            }
            Ok(n)
        }
    }

    /// One pass of the core's event loop over the reader, as `EventLoop::pty_read` does it.
    /// `busy`: how many attempts to get the terminal lock fail first, per parse.
    fn pass(reader: &mut TapReader<Pipe, TestSink>, world: &Rc<RefCell<World>>, busy: usize) {
        let mut buf = [0u8; FULL];
        let mut unprocessed = 0;
        let mut held = false;
        let mut failures = 0;
        loop {
            match reader.read(&mut buf[unprocessed..]) {
                Ok(0) if unprocessed == 0 => break,
                Ok(got) => unprocessed += got,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    if unprocessed == 0 {
                        break;
                    }
                }
                Err(err) => panic!("{err}"),
            }
            if !held {
                if failures < busy {
                    failures += 1;
                    continue;
                }
                held = true;
                world.borrow_mut().locked = true;
            }
            world
                .borrow_mut()
                .parsed
                .extend_from_slice(&buf[..unprocessed]);
            unprocessed = 0;
        }
        world.borrow_mut().locked = false;
    }

    /// Delivers `pieces` through the tap, running passes until nothing is left, and
    /// returns what happened.
    fn run(pieces: &[&[u8]], busy: usize) -> World {
        run_with(pieces, busy, false)
    }

    /// `exited`: the child has ended, the loop gets one last pass.
    fn run_with(pieces: &[&[u8]], busy: usize, exited: bool) -> World {
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(pieces.iter().map(|piece| piece.to_vec()).collect());
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        if exited {
            reader.finish();
        }
        // The event loop passes when the PTY is readable or a wake-up was requested.
        for round in 0..10_000 {
            if reader.inner.0.is_empty() && !world.borrow().wake_requested {
                break;
            }
            // After the exit there is a single pass; it must bring everything.
            assert!(
                !exited || round == 0,
                "the pass of an ended child left data behind"
            );
            pass(&mut reader, &world, busy);
        }
        assert!(
            reader.inner.0.is_empty() && reader.pending.is_empty(),
            "everything was delivered"
        );
        let result = std::mem::take(&mut *world.borrow_mut());
        result
    }

    #[test]
    fn the_terminal_gets_the_stream_unchanged() {
        let stream = b"plain\x1b]133;A\x07$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07out\r\n\x1b]133;D;0\x07\x1b]133;A\x1b\\more";
        for busy in [0, 1, 3] {
            let world = run(&[stream], busy);
            assert_eq!(world.parsed, stream, "busy {busy}");
        }
    }

    #[test]
    fn marks_are_recorded_exactly_after_their_sequence() {
        let stream: &[u8] = b"abc\x1b]133;A\x07de\x1b]133;B\x07fghij\x1b]133;D;3\x07tail";
        let marks = |world: &World| world.marks.clone();
        for busy in [0, 1, 2, 7] {
            let world = run(&[stream], busy);
            assert_eq!(
                marks(&world),
                [
                    (Mark::PromptStart, 3 + 8),
                    (Mark::PromptEnd, 3 + 8 + 2 + 8),
                    (Mark::Finished(Some(3)), 3 + 8 + 2 + 8 + 5 + 10)
                ],
                "busy {busy}"
            );
        }
    }

    #[test]
    fn splits_in_the_stream_and_in_the_marks_make_no_difference() {
        let stream: &[u8] = b"x\x1b]133;D;42\x1b\\yy\x1b]133;A\x07zz\x1b]133;C\x07";
        let expected = run(&[stream], 0).marks;
        assert_eq!(expected.len(), 3);
        for split in 1..stream.len() {
            let world = run(&[&stream[..split], &stream[split..]], 0);
            assert_eq!(world.marks, expected, "split at {split}");
            assert_eq!(world.parsed, stream);
        }
        let singles: Vec<&[u8]> = stream.chunks(1).collect();
        let world = run(&singles, 1);
        assert_eq!(world.marks, expected);
        assert_eq!(world.parsed, stream);
    }

    #[test]
    fn data_behind_a_mark_is_held_back_until_it_is_recorded() {
        // Many marks in one read, and more data than the buffer holds.
        let mut stream = Vec::new();
        for n in 0..50 {
            stream.extend_from_slice(
                format!("line {n}\r\n\x1b]133;A\x07$ \x1b]133;B\x07").as_bytes(),
            );
        }
        stream.extend(std::iter::repeat_n(b'z', 5000));
        let world = run(&[&stream], 2);
        assert_eq!(world.parsed, stream);
        assert_eq!(world.marks.len(), 100);
        let mut offset = 0;
        for (n, pair) in world.marks.chunks(2).enumerate() {
            offset += format!("line {n}\r\n").len() + 8;
            assert_eq!(pair[0], (Mark::PromptStart, offset));
            offset += 2 + 8;
            assert_eq!(pair[1], (Mark::PromptEnd, offset));
        }
    }

    #[test]
    fn after_the_child_ended_one_pass_brings_everything() {
        let mut stream = Vec::new();
        for n in 0..20 {
            stream.extend_from_slice(
                format!("out {n}\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07").as_bytes(),
            );
        }
        stream.extend_from_slice(b"Connection closed.\r\n");
        for busy in [0, 2] {
            let world = run_with(&[&stream], busy, true);
            assert_eq!(world.parsed, stream, "busy {busy}");
        }
        // Split into many reads too.
        let pieces: Vec<&[u8]> = stream.chunks(7).collect();
        let world = run_with(&pieces, 1, true);
        assert_eq!(world.parsed, stream);
    }

    #[test]
    fn a_stream_without_marks_is_passed_through_untouched() {
        let stream: Vec<u8> = (0..=255u8).cycle().take(10_000).collect();
        let world = run(&[&stream], 1);
        assert_eq!(world.parsed, stream);
        assert!(world.marks.is_empty());
    }

    #[test]
    fn a_pass_that_ends_right_after_a_mark_still_gets_another_one() {
        // The core's loop stops after a large read without asking for more: the bytes
        // behind the mark are held back and nothing else would wake it.
        let mut stream = vec![b'z'; 40];
        stream.extend_from_slice(b"\x1b]133;A\x07$ \x1b]133;B\x07after the mark");
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(VecDeque::from([stream.clone()]));
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        let mut buf = [0u8; FULL];
        let got = reader.read(&mut buf).unwrap();
        world.borrow_mut().parsed.extend_from_slice(&buf[..got]);
        assert!(got < stream.len(), "the read was cut at the mark");
        assert!(
            world.borrow().wake_requested,
            "a wake-up was requested together with the mark"
        );
        // The next passes bring the mark and the rest.
        for _ in 0..10 {
            pass(&mut reader, &world, 0);
        }
        assert_eq!(world.borrow().parsed, stream);
        assert_eq!(world.borrow().marks.len(), 2);
        assert!(!world.borrow().wake_requested);
    }

    #[test]
    fn marks_inside_a_synchronized_update_are_dropped() {
        // The core applies the update's bytes only at its end: the prompt mark inside would be
        // recorded with the cursor from before the update.
        let stream: &[u8] = b"\x1b[?2026h\r\n\r\n\x1b]133;A\x07$ \x1b[?2026l\x1b]133;B\x07tail";
        let expected = vec![(Mark::PromptEnd, stream.len() - 4)];
        for busy in [0, 2] {
            let world = run(&[stream], busy);
            assert_eq!(world.parsed, stream, "busy {busy}");
            assert_eq!(world.marks, expected, "busy {busy}");
        }
        for split in 1..stream.len() {
            let world = run(&[&stream[..split], &stream[split..]], 0);
            assert_eq!(world.parsed, stream, "split at {split}");
            assert_eq!(world.marks, expected, "split at {split}");
        }
    }

    #[test]
    fn an_update_the_core_ends_by_its_timeout_no_longer_drops_marks() {
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(VecDeque::from([b"\x1b[?2026hframe".to_vec()]));
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        // The update never ends; the PTY runs dry.
        pass(&mut reader, &world, 0);
        std::thread::sleep(SYNC_TIMEOUT + Duration::from_millis(20));
        reader.inner.0.push_back(b"\x1b]133;A\x07$ ".to_vec());
        for _ in 0..10 {
            pass(&mut reader, &world, 0);
        }
        assert_eq!(world.borrow().marks, [(Mark::PromptStart, 13 + 8)]);
    }

    /// A PTY whose program has ended: the queued output, then EIO (how Linux reports it).
    struct HungUp(Pipe);

    impl Read for HungUp {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf).map_err(|err| {
                if err.kind() == io::ErrorKind::WouldBlock {
                    io::Error::from_raw_os_error(libc::EIO)
                } else {
                    err
                }
            })
        }
    }

    #[test]
    fn the_hang_up_does_not_cost_the_output_the_loop_has_not_parsed() {
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = HungUp(Pipe(VecDeque::from([b"bye-42\r\n".to_vec()])));
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        let mut buf = [0u8; FULL];
        let got = reader.read(&mut buf).unwrap();
        assert_eq!(&buf[..got], b"bye-42\r\n");
        // The terminal is busy: the core reads on into the rest of its buffer before it parses,
        // and drops what it read on any error but "would block".
        let err = reader.read(&mut buf[got..]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(world.borrow().waits, 1);
        // Parsed: now the hang-up is reported.
        let err = reader.read(&mut buf).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EIO));
    }

    #[test]
    fn a_pass_without_marks_does_not_ask_for_another_one() {
        let world = run(&[b"hello \x1b[1mworld\x1b[0m"], 0);
        assert!(!world.wake_requested);
    }

    /// A sink that waits on a real fair mutex, like the real one waits on the terminal.
    struct LockSink(Arc<FairMutex<()>>);

    impl Sink for LockSink {
        fn resolve(&mut self, _found: Found, _at: Instant, _place: bool) {}
        fn request_pass(&mut self) {}
        fn pass_started(&mut self) {}
        fn try_resolve(&mut self, _found: Found, _at: Instant, _place: bool) -> bool {
            true
        }
        fn wait_for_terminal(&mut self) {
            drop(self.0.lock_unfair());
        }
        fn start_decode(&mut self, _cut: graphics::Cut) -> bool {
            false
        }
        fn finish_decode(&mut self, _place: bool) -> bool {
            true
        }
        fn abandon_decode(&mut self) {}
    }

    #[test]
    fn a_busy_terminal_after_a_mark_does_not_make_the_loop_spin() {
        let mutex = Arc::new(FairMutex::new(()));
        let held = mutex.lock();
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let thread = {
            let (mutex, reads) = (mutex.clone(), reads.clone());
            std::thread::spawn(move || {
                // `EventLoop::pty_read` in the core, reduced to what matters here.
                let pipe = Pipe(VecDeque::from([b"abc\x1b]133;A\x07held back".to_vec()]));
                let mut reader = TapReader::new(pipe, LockSink(mutex.clone()));
                let _lease = mutex.lease();
                let mut buf = [0u8; FULL];
                let mut unprocessed = 0;
                let mut terminal = None;
                loop {
                    reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match reader.read(&mut buf[unprocessed..]) {
                        Ok(0) if unprocessed == 0 => break,
                        Ok(got) => unprocessed += got,
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                            if unprocessed == 0 {
                                break;
                            }
                        }
                        Err(err) => panic!("{err}"),
                    }
                    if terminal.is_none() {
                        match mutex.try_lock_unfair() {
                            Some(guard) => terminal = Some(guard),
                            None => continue,
                        }
                    }
                    unprocessed = 0;
                }
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        let during = reads.load(std::sync::atomic::Ordering::Relaxed);
        drop(held);
        thread.join().unwrap();
        assert!(
            during < 20,
            "the loop tried to read {during} times while the terminal was busy"
        );
    }

    /// A writer into memory that the test can look into.
    #[derive(Clone, Default)]
    struct Buffer(Arc<std::sync::Mutex<Vec<u8>>>);

    impl recorder::Output for Buffer {}

    impl Buffer {
        /// The records written, without their stamps; the file must have its footer.
        fn records(&self) -> Vec<String> {
            let text = String::from_utf8(self.0.lock().unwrap().clone()).unwrap();
            assert!(text.contains("\n# Ended: "), "{text:?}");
            text.lines()
                .filter(|line| !line.starts_with('#'))
                .map(|line| line.get(25..).unwrap_or(line).to_owned())
                .collect()
        }
    }

    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_recorder_gets_exactly_what_the_terminal_gets_and_nothing_changes() {
        let stream: &[u8] = b"plain \x1b[1mbold\x1b[0m\x1b]133;A\x07$ \x1b]133;B\x07ls\r\nout\r\n\x1b]133;D;0\x07tail\r\n";
        for chunk in [1, 5, stream.len()] {
            let world = Rc::new(RefCell::new(World::default()));
            let slot = recorder::Slot::new(|| {});
            let buffer = Buffer::default();
            let recording = recorder::start(
                &slot,
                Box::new(buffer.clone()),
                crate::modules::case::evidence::format::Header::default(),
                false,
            )
            .unwrap();
            let pipe = Pipe(stream.chunks(chunk).map(<[u8]>::to_vec).collect());
            let mut reader =
                TapReader::new(pipe, TestSink(world.clone())).with_recorder(slot.clone());
            for _ in 0..10_000 {
                if reader.inner.0.is_empty() && !world.borrow().wake_requested {
                    break;
                }
                pass(&mut reader, &world, 1);
            }
            // The terminal got the stream unchanged, the marks were found as before ...
            assert_eq!(world.borrow().parsed, stream, "chunk {chunk}");
            assert_eq!(world.borrow().marks.len(), 3);
            // ... and the recording is its plain text (this sink hands no marks on).
            assert_eq!(recording.stop(), None);
            assert_eq!(
                buffer.records(),
                ["| plain bold$ ls", "| out", "| tail"],
                "chunk {chunk}"
            );
        }
    }

    /// A tmux pane's captured screen and a kept shell's replay are shown, but they are old
    /// output: a running recording gets only what comes after them.
    #[test]
    fn restored_and_replayed_output_is_shown_but_never_recorded() {
        let old: &[u8] = b"\x1bc\x1b[3Jold command\r\nold output\r\n";
        let live: &[u8] = b"new output\r\n";
        let stream = [old, live].concat();
        let recorded = |restored: usize, replay: bool, chunk: usize| {
            let world = Rc::new(RefCell::new(World::default()));
            let slot = recorder::Slot::new(|| {});
            let buffer = Buffer::default();
            let recording = recorder::start(
                &slot,
                Box::new(buffer.clone()),
                crate::modules::case::evidence::format::Header::default(),
                false,
            )
            .unwrap();
            let count = Arc::new(AtomicUsize::new(restored));
            let first = if replay { old } else { &stream[..] };
            let pipe = Pipe(first.chunks(chunk).map(<[u8]>::to_vec).collect());
            let mut reader = TapReader::new(pipe, TestSink(world.clone()))
                .with_recorder(slot.clone())
                .with_restored(Some(count.clone()));
            let drain = |reader: &mut TapReader<Pipe, TestSink>| {
                for _ in 0..10_000 {
                    if reader.inner.0.is_empty() && !world.borrow().wake_requested {
                        break;
                    }
                    pass(reader, &world, 1);
                }
            };
            world.borrow_mut().replaying = replay;
            drain(&mut reader);
            if replay {
                world.borrow_mut().replaying = false;
                reader
                    .inner
                    .0
                    .extend(live.chunks(chunk).map(<[u8]>::to_vec));
                drain(&mut reader);
            }
            assert_eq!(world.borrow().parsed, stream, "shown unchanged");
            assert_eq!(count.load(Ordering::Acquire), 0);
            assert_eq!(recording.stop(), None);
            buffer.records()
        };
        for chunk in [1, 7, stream.len()] {
            assert_eq!(
                recorded(old.len(), false, chunk),
                ["| new output"],
                "chunk {chunk}"
            );
            assert_eq!(recorded(0, true, chunk), ["| new output"], "chunk {chunk}");
        }
        // Without either, everything is recorded.
        assert_eq!(
            recorded(0, false, 5),
            ["| old command", "| old output", "| new output"]
        );
    }

    #[test]
    fn the_comparison_capture_gets_exactly_what_the_terminal_gets() {
        let mut stream = b"\x1b[?2026hx".to_vec();
        stream.extend_from_slice(b"\x1b_Ga=T,f=24,s=1,v=1,i=3;AQID\x1b\\");
        stream.extend_from_slice(b"y\x1b[?2026l\r\n\x1b]133;D;0\x07$ ");
        let world = Rc::new(RefCell::new(World::default()));
        let slot = recorder::Slot::new(|| {});
        slot.capture.arm(1, 1 << 16, std::time::Instant::now());
        let shared = graphics::Shared::with_limits(
            graphics::PolicySetting::default(),
            graphics::Limits::DEFAULT,
            graphics::tests::counter(),
        );
        let mut reader = TapReader::new(
            Pipe(VecDeque::from([stream.clone()])),
            TestSink(world.clone()),
        )
        .with_scanner(Scanner::with_images(shared))
        .with_recorder(slot.clone());
        for _ in 0..100 {
            pass(&mut reader, &world, 0);
        }
        // The terminal got the added sequences too; the capture only what the PTY delivered.
        assert_eq!(
            world.borrow().parsed.len(),
            stream.len() + SYNC_END.len() + SYNC_BEGIN.len()
        );
        assert_eq!(slot.capture.take(1).unwrap().bytes, stream);
    }

    #[test]
    fn without_a_recording_the_reader_is_unchanged() {
        let world = Rc::new(RefCell::new(World::default()));
        let slot = recorder::Slot::new(|| {});
        let pipe = Pipe(VecDeque::from([b"abc\x1b]133;A\x07def".to_vec()]));
        let mut reader = TapReader::new(pipe, TestSink(world.clone())).with_recorder(slot);
        for _ in 0..10 {
            pass(&mut reader, &world, 0);
        }
        assert_eq!(world.borrow().parsed, b"abc\x1b]133;A\x07def");
    }

    #[test]
    fn the_end_of_the_loop_sets_the_flag_and_wakes_once() {
        let ended = Arc::new(AtomicBool::new(false));
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = wakes.clone();
        let flag = ended.clone();
        let end = LoopEnd::new(ended.clone(), move || {
            assert!(
                flag.load(Ordering::Acquire),
                "the flag is set before the wake-up"
            );
            counter.fetch_add(1, Ordering::Relaxed);
        });
        assert!(!ended.load(Ordering::Acquire));
        // A regular end deregisters, and the PTY is dropped afterwards: one report.
        end.signal();
        drop(end);
        assert!(ended.load(Ordering::Acquire));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        // A panic or a failed registration only drops it.
        let ended = Arc::new(AtomicBool::new(false));
        let counter = wakes.clone();
        drop(LoopEnd::new(ended.clone(), move || {
            counter.fetch_add(1, Ordering::Relaxed);
        }));
        assert!(ended.load(Ordering::Acquire));
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
    }

    /// Like `run`, with a scanner that finds image commands.
    fn run_images(pieces: &[&[u8]], busy: usize) -> World {
        run_images_with(pieces, busy, 0)
    }

    /// `decode_waits`: passes per image that find the decoder still busy.
    fn run_images_with(pieces: &[&[u8]], busy: usize, decode_waits: usize) -> World {
        let world = Rc::new(RefCell::new(World {
            decode_waits,
            ..World::default()
        }));
        let pipe = Pipe(pieces.iter().map(|piece| piece.to_vec()).collect());
        let shared = graphics::Shared::with_limits(
            graphics::PolicySetting::default(),
            graphics::Limits::DEFAULT,
            graphics::tests::counter(),
        );
        let mut reader = TapReader::new(pipe, TestSink(world.clone()))
            .with_scanner(Scanner::with_images(shared));
        for _ in 0..10_000 {
            if reader.inner.0.is_empty() && !world.borrow().wake_requested {
                break;
            }
            pass(&mut reader, &world, busy);
        }
        assert!(reader.inner.0.is_empty() && reader.pending.is_empty());
        let result = std::mem::take(&mut *world.borrow_mut());
        result
    }

    #[test]
    fn after_the_child_ended_an_image_ending_at_a_read_boundary_leaves_nothing_behind() {
        // The ESC that ends the Sixel image is the last byte of a read; the next read starts
        // with the byte after it, where the image ends. Without a child no image is placed,
        // and the one last pass must still bring everything.
        let stream: &[u8] = b"a\x1bPq#1~\x1b]7;x\x07tail\r\n\x1b]133;A\x07$ ";
        let esc = stream.iter().rposition(|&b| b == 0x1b).unwrap();
        let sixel_end = stream[..esc].iter().rposition(|&b| b == 0x1b).unwrap();
        for busy in [0, 1] {
            let pieces = [&stream[..=sixel_end], &stream[sixel_end + 1..]];
            let world = run_images_exited(&pieces, busy);
            assert_eq!(world.parsed, stream, "busy {busy}");
            assert!(world.cuts.is_empty(), "nothing is placed after the exit");
            // Every split, also into single bytes.
            for split in 1..stream.len() {
                let world = run_images_exited(&[&stream[..split], &stream[split..]], busy);
                assert_eq!(world.parsed, stream, "split {split}, busy {busy}");
            }
            let singles: Vec<&[u8]> = stream.chunks(1).collect();
            assert_eq!(run_images_exited(&singles, busy).parsed, stream);
        }
    }

    /// Like `run_images`, after the child has ended: one pass must bring everything.
    fn run_images_exited(pieces: &[&[u8]], busy: usize) -> World {
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(pieces.iter().map(|piece| piece.to_vec()).collect());
        let shared = graphics::Shared::with_limits(
            graphics::PolicySetting::default(),
            graphics::Limits::DEFAULT,
            graphics::tests::counter(),
        );
        let mut reader = TapReader::new(pipe, TestSink(world.clone()))
            .with_scanner(Scanner::with_images(shared));
        reader.finish();
        pass(&mut reader, &world, busy);
        assert!(
            reader.inner.0.is_empty() && reader.pending.is_empty(),
            "the pass of an ended child left data behind"
        );
        assert!(
            !world.borrow().wake_requested,
            "no further pass is asked for"
        );
        let result = std::mem::take(&mut *world.borrow_mut());
        result
    }

    /// A kitty command, a Sixel image and a mark, with text in between.
    const IMAGES: &[u8] =
        b"a\x1b_Ga=T,f=24,s=1,v=1,i=3;AQID\x1b\\b\x1bPq#1~\x1b\\c\x1b]133;A\x07d\x1b_Ga=d\x1b\\e";

    #[test]
    fn image_commands_are_cut_exactly_after_their_sequence_wherever_the_stream_is_split() {
        let whole = run_images(&[IMAGES], 0);
        assert_eq!(whole.parsed, IMAGES);
        let offsets: Vec<usize> = whole.cuts.iter().map(|(_, at, _)| *at).collect();
        let first = IMAGES.windows(2).position(|w| w == b"\x1b\\").unwrap() + 2;
        assert_eq!(offsets[0], first);
        assert_eq!(offsets.len(), 3, "kitty, sixel, delete");
        assert!(matches!(whole.cuts[1].0, graphics::Cut::Sixel(ref body) if body == b"#1~"));
        assert!(whole.cuts.iter().all(|(_, _, place)| *place));
        assert_eq!(whole.marks.len(), 1);
        for split in 1..IMAGES.len() {
            for busy in [0, 1] {
                let world = run_images(&[&IMAGES[..split], &IMAGES[split..]], busy);
                assert_eq!(world.parsed, IMAGES, "split at {split}");
                assert_eq!(world.cuts, whole.cuts, "split at {split}");
                assert_eq!(world.marks, whole.marks, "split at {split}");
            }
        }
        let singles: Vec<&[u8]> = IMAGES.chunks(1).collect();
        let world = run_images(&singles, 1);
        assert_eq!(world.cuts, whole.cuts);
        // A slow decoder changes nothing either.
        for waits in [1, 5] {
            let world = run_images_with(&[IMAGES], 1, waits);
            assert_eq!(world.parsed, IMAGES, "waits {waits}");
            assert_eq!(world.cuts, whole.cuts, "waits {waits}");
            assert_eq!(world.marks, whole.marks, "waits {waits}");
        }
    }

    #[test]
    fn while_an_image_decodes_nothing_is_handed_out_and_nothing_is_waited_for() {
        let world = Rc::new(RefCell::new(World {
            decode_waits: 3,
            ..World::default()
        }));
        let shared = graphics::Shared::with_limits(
            graphics::PolicySetting::default(),
            graphics::Limits::DEFAULT,
            graphics::tests::counter(),
        );
        let stream = b"a\x1bPq#1~\x1b\\after";
        let mut reader = TapReader::new(
            Pipe(VecDeque::from([stream.to_vec()])),
            TestSink(world.clone()),
        )
        .with_scanner(Scanner::with_images(shared));
        let cut_at = stream.len() - b"after".len();
        // The pass that parses the command, and the one that starts decoding it.
        pass(&mut reader, &world, 0);
        pass(&mut reader, &world, 0);
        assert!(world.borrow().decoding.is_some());
        for _ in 0..3 {
            assert_eq!(world.borrow().parsed.len(), cut_at);
            // Each read while decoding ends the pass at once.
            let mut buf = [0u8; FULL];
            assert_eq!(
                reader.read(&mut buf).unwrap_err().kind(),
                io::ErrorKind::WouldBlock
            );
        }
        for _ in 0..10 {
            pass(&mut reader, &world, 0);
        }
        let world = world.borrow();
        assert_eq!(world.parsed, stream);
        assert_eq!(world.cuts.len(), 1);
        assert_eq!(world.cuts[0].1, cut_at);
        assert_eq!(world.waits, 0, "the reader never waited for the terminal");
    }

    /// A sink whose "decoding" runs on another thread, as the real decoder's does, and ends
    /// only when the test releases it.
    struct GatedSink {
        started: std::sync::mpsc::Sender<()>,
        release: Option<std::sync::mpsc::Receiver<()>>,
        done: Arc<AtomicBool>,
        wake: Arc<AtomicBool>,
    }

    impl Sink for GatedSink {
        fn resolve(&mut self, _found: Found, _at: Instant, _place: bool) {}
        fn request_pass(&mut self) {
            self.wake.store(true, Ordering::SeqCst);
        }
        fn pass_started(&mut self) {
            self.wake.store(false, Ordering::SeqCst);
        }
        fn try_resolve(&mut self, _found: Found, _at: Instant, _place: bool) -> bool {
            true
        }
        fn wait_for_terminal(&mut self) {}
        fn start_decode(&mut self, _cut: graphics::Cut) -> bool {
            let release = self.release.take().expect("one image");
            let (done, wake) = (self.done.clone(), self.wake.clone());
            std::thread::spawn(move || {
                // Released by the test (or its sender is dropped when the test fails).
                let _ = release.recv();
                done.store(true, Ordering::SeqCst);
                wake.store(true, Ordering::SeqCst);
            });
            let _ = self.started.send(());
            true
        }
        fn finish_decode(&mut self, _place: bool) -> bool {
            self.done.load(Ordering::SeqCst)
        }
        fn abandon_decode(&mut self) {}
    }

    #[test]
    fn the_gui_gets_the_terminal_while_an_image_decodes() {
        // Only a loop that keeps its lease runs into this; no timing is measured.
        const PATIENCE: Duration = Duration::from_secs(20);
        let mutex = Arc::new(FairMutex::new(()));
        let done = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let event_loop = {
            let (mutex, done) = (mutex.clone(), done.clone());
            std::thread::spawn(move || {
                let shared = graphics::Shared::with_limits(
                    graphics::PolicySetting::default(),
                    graphics::Limits::DEFAULT,
                    graphics::tests::counter(),
                );
                let wake = Arc::new(AtomicBool::new(false));
                let sink = GatedSink {
                    started: started_tx,
                    release: Some(release_rx),
                    done,
                    wake: wake.clone(),
                };
                let pipe = Pipe(VecDeque::from([b"\x1bPq#1~\x1b\\rest".to_vec()]));
                let mut reader =
                    TapReader::new(pipe, sink).with_scanner(Scanner::with_images(shared));
                // `EventLoop` in the core, reduced: a pass whenever the PTY or a wake-up asks.
                let begun = Instant::now();
                while !reader.inner.0.is_empty()
                    || !reader.pending.is_empty()
                    || reader.gate != Gate::Open
                    || wake.load(Ordering::SeqCst)
                {
                    assert!(begun.elapsed() < 4 * PATIENCE, "the loop never ended");
                    let lease = mutex.lease();
                    // The terminal is always free here, so every read is parsed at once.
                    let mut buf = [0u8; FULL];
                    let mut terminal = None;
                    loop {
                        match reader.read(&mut buf) {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                            Err(err) => panic!("{err}"),
                        }
                        if terminal.is_none() {
                            terminal = Some(mutex.lock_unfair());
                        }
                    }
                    drop(terminal);
                    drop(lease);
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        started_rx
            .recv_timeout(PATIENCE)
            .expect("the image started decoding");
        // The decode cannot end before `release_tx` sends, so every lock below happens while
        // it is pending. A loop that kept its lease meanwhile would make `lock` wait forever.
        for _ in 0..5 {
            let (locked_tx, locked_rx) = std::sync::mpsc::channel();
            let gui = {
                let mutex = mutex.clone();
                std::thread::spawn(move || {
                    drop(mutex.lock());
                    let _ = locked_tx.send(());
                })
            };
            assert!(
                locked_rx.recv_timeout(PATIENCE).is_ok(),
                "the GUI did not get the terminal while the image decoded"
            );
            gui.join().unwrap();
        }
        assert!(!done.load(Ordering::SeqCst), "still decoding meanwhile");
        release_tx.send(()).unwrap();
        event_loop.join().unwrap();
        assert!(done.load(Ordering::SeqCst));
    }

    #[test]
    fn reading_the_pty_is_paused_while_an_image_decodes() {
        let poller = Arc::new(Poller::new().unwrap());
        let (pty, program) = UnixStream::pair().unwrap();
        // SAFETY: `pty` lives until the end of the test, after the poller's last use.
        unsafe {
            poller
                .add_with_mode(&pty, PollEvent::readable(READ_KEY), PollMode::Level)
                .unwrap();
        }
        (&program).write_all(b"more output").unwrap();
        let mut registration = Registration {
            poll: Some(poller.clone()),
            interest: Some((PollEvent::readable(READ_KEY), PollMode::Level)),
            paused: false,
        };
        let readable = || {
            let mut events = polling::Events::new();
            poller
                .wait(&mut events, Some(Duration::from_millis(20)))
                .unwrap();
            let readable = events.iter().any(|event| event.readable);
            readable
        };
        assert!(readable());
        registration.set_reading(pty.as_fd(), false);
        assert!(!readable(), "paused");
        // The loop asking for write interest meanwhile keeps it paused.
        assert!(!registration.effective(PollEvent::all(READ_KEY)).readable);
        registration.set_reading(pty.as_fd(), true);
        assert!(readable(), "resumed");
        poller.delete(&pty).unwrap();
    }

    #[test]
    fn without_images_the_commands_are_just_bytes() {
        let world = run(&[IMAGES], 0);
        assert_eq!(world.parsed, IMAGES);
        assert!(world.cuts.is_empty());
        assert_eq!(world.marks.len(), 1);
    }

    #[test]
    fn an_image_inside_a_synchronized_update_splits_it() {
        let image = b"\x1b_Ga=T,f=24,s=1,v=1,i=3;AQID\x1b\\";
        let mut stream = b"\x1b[?2026hframe ".to_vec();
        stream.extend_from_slice(image);
        stream.extend_from_slice(b" rest\x1b[?2026l");
        let at = stream.len() - b" rest\x1b[?2026l".len();
        let mut expected = stream[..at].to_vec();
        expected.extend_from_slice(SYNC_END);
        expected.extend_from_slice(SYNC_BEGIN);
        expected.extend_from_slice(&stream[at..]);
        for busy in [0, 2] {
            let world = run_images(&[&stream], busy);
            assert_eq!(world.parsed, expected, "busy {busy}");
            // Placed with the end of the update parsed, so the core applied the frame.
            assert_eq!(world.cuts.len(), 1);
            assert_eq!(
                (world.cuts[0].1, world.cuts[0].2),
                (at + SYNC_END.len(), true)
            );
        }
        // Marks inside the update are still dropped.
        let mut with_mark = b"\x1b[?2026h\x1b]133;A\x07".to_vec();
        with_mark.extend_from_slice(image);
        with_mark.extend_from_slice(b"\x1b[?2026l");
        let world = run_images(&[&with_mark], 0);
        assert!(world.marks.is_empty());
        assert_eq!(world.cuts.len(), 1);
    }

    #[test]
    fn an_osc_string_past_the_limit_loses_the_rest_but_not_its_end() {
        use crate::osc133::MAX_OSC;
        let mut stream = b"x\x1b]2;".to_vec();
        stream.resize(stream.len() + MAX_OSC + 1000, b't');
        stream.extend_from_slice(b"\x07\x1b]133;A\x07$ ");
        // The string after `ESC ]` (from index 3) keeps its first MAX_OSC bytes; the BEL that
        // ends it and everything after come through.
        let cut = 3 + MAX_OSC;
        let bel = stream.len() - b"\x07\x1b]133;A\x07$ ".len();
        assert_eq!(stream[bel], 0x07);
        let mut expected = stream[..cut].to_vec();
        expected.extend_from_slice(&stream[bel..]);
        let whole = vec![stream.as_slice()];
        let pieces: Vec<&[u8]> = stream.chunks(1000).collect();
        for (pieces, busy) in [(&whole, 0), (&pieces, 0), (&pieces, 1)] {
            let world = run(pieces, busy);
            assert_eq!(world.parsed.len(), expected.len(), "busy {busy}");
            assert!(world.parsed == expected, "busy {busy}");
            assert_eq!(world.marks, [(Mark::PromptStart, expected.len() - 2)]);
        }
        // Reads that hold nothing but the dropped part are not handed out as empty reads,
        // also not in the last pass after the child ended.
        let mut pieces: Vec<&[u8]> = vec![&stream[..cut + 10]];
        pieces.extend(stream[cut + 10..bel].chunks(100));
        pieces.push(&stream[bel..]);
        for exited in [false, true] {
            let world = run_with(&pieces, 0, exited);
            assert!(world.parsed == expected, "exited {exited}");
        }
        // A string within the limit is left alone.
        let short: &[u8] = b"\x1b]2;title\x07rest";
        assert_eq!(run(&[short], 0).parsed, short);
    }

    #[test]
    fn a_long_dropped_osc_string_still_ends_the_pass() {
        use crate::osc133::MAX_OSC;
        let mut stream = b"x\x1b]2;".to_vec();
        stream.resize(stream.len() + MAX_OSC + 3 * MAX_DROPPED_READ, b't');
        stream.extend_from_slice(b"\x07end");
        let cut = 3 + MAX_OSC;
        let bel = stream.len() - b"\x07end".len();
        let mut expected = stream[..cut].to_vec();
        expected.extend_from_slice(&stream[bel..]);
        let pieces: Vec<&[u8]> = stream.chunks(FULL).collect();
        // One read call leaves out a bounded amount and then gives up ("would block") while
        // the PTY still has data, so the loop gets to its input between the passes.
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(pieces.iter().map(|piece| piece.to_vec()).collect());
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        let left =
            |reader: &TapReader<Pipe, TestSink>| reader.inner.0.iter().map(Vec::len).sum::<usize>();
        let mut buf = [0u8; FULL];
        let mut gave_up = 0;
        while left(&reader) > 0 {
            let before = left(&reader);
            if let Err(err) = reader.read(&mut buf) {
                assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
                gave_up += 1;
            }
            assert!(before - left(&reader) <= MAX_DROPPED_READ + FULL);
        }
        assert!(gave_up >= 2, "gave up {gave_up} times");
        // Over the passes nothing else is lost: the terminator and what follows come through.
        for busy in [0, 1] {
            let world = run(&pieces, busy);
            assert!(world.parsed == expected, "busy {busy}");
        }
    }

    #[test]
    fn a_sixel_image_ended_by_a_bare_esc_does_not_split_the_update() {
        // The ESC of the next CSI ends the image: an end and begin of the update added after it
        // would take that ESC away from `[?25h`, which the core would then print as text.
        let stream: &[u8] = b"\x1b[?2026h\x1bPq#1~\x1b[?25h\x1b[?2026l";
        let esc = 8 + b"\x1bPq#1~".len();
        assert_eq!(&stream[esc..esc + 2], b"\x1b[");
        for busy in [0, 2] {
            // In one piece, and with the ESC as the last byte of a read.
            for pieces in [vec![stream], vec![&stream[..=esc], &stream[esc + 1..]]] {
                let world = run_images(&pieces, busy);
                assert_eq!(world.parsed, stream, "busy {busy}: nothing is added");
                assert_eq!(world.cuts.len(), 1);
                assert!(
                    matches!(world.cuts[0].0, graphics::Cut::Sixel(ref body) if body == b"#1~")
                );
                // Inside the update and not split: stored, not shown.
                assert!(!world.cuts[0].2, "busy {busy}");
            }
        }
        // Ended by `ESC \`, the same image still splits the update.
        let stream: &[u8] = b"\x1b[?2026h\x1bPq#1~\x1b\\\x1b[?25h\x1b[?2026l";
        let world = run_images(&[stream], 0);
        assert_eq!(
            world.parsed.len(),
            stream.len() + SYNC_END.len() + SYNC_BEGIN.len()
        );
        assert!(world.cuts[0].2);
    }

    #[test]
    fn the_recorder_never_gets_the_added_sequences() {
        let mut stream = b"\x1b[?2026hx".to_vec();
        stream.extend_from_slice(b"\x1b_Ga=T,f=24,s=1,v=1,i=3;AQID\x1b\\");
        stream.extend_from_slice(b"y\x1b[?2026l\r\n");
        let world = Rc::new(RefCell::new(World::default()));
        let slot = recorder::Slot::new(|| {});
        let buffer = Buffer::default();
        let recording = recorder::start(
            &slot,
            Box::new(buffer.clone()),
            crate::modules::case::evidence::format::Header::default(),
            false,
        )
        .unwrap();
        let shared = graphics::Shared::with_limits(
            graphics::PolicySetting::default(),
            graphics::Limits::DEFAULT,
            graphics::tests::counter(),
        );
        let mut reader = TapReader::new(
            Pipe(VecDeque::from([stream.clone()])),
            TestSink(world.clone()),
        )
        .with_scanner(Scanner::with_images(shared))
        .with_recorder(slot.clone());
        for _ in 0..100 {
            pass(&mut reader, &world, 0);
        }
        assert_eq!(
            world.borrow().parsed.len(),
            stream.len() + SYNC_END.len() + SYNC_BEGIN.len()
        );
        assert_eq!(recording.stop(), None);
        assert_eq!(buffer.records(), ["| xy"]);
    }

    use crate::search::tests::{Quiet, Size};
    use alacritty_terminal::term::{Config, TermMode};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    /// The `n`th push of a keyboard mode in [`kitty_pushes`] (flags 1 to 31 in turn).
    fn kitty_push(n: usize) -> Vec<u8> {
        format!("\x1b[>{}u", n % 31 + 1).into_bytes()
    }

    /// `count` pushes of keyboard modes, with changing flags.
    fn kitty_pushes(count: usize) -> Vec<u8> {
        (0..count).flat_map(kitty_push).collect()
    }

    /// A terminal core with the kitty keyboard protocol on.
    fn kitty_term() -> Term<Quiet> {
        let config = Config {
            kitty_keyboard: true,
            ..Config::default()
        };
        Term::new(config, &Size::new(5, 20), Quiet)
    }

    #[test]
    fn the_core_alone_panics_on_too_many_keyboard_modes() {
        // Why the guard exists (alacritty_terminal 0.26 trims the title stack instead). If this
        // fails, the core was fixed: the guard may go, the tests below stay.
        let result = std::panic::catch_unwind(|| {
            let mut term = kitty_term();
            let mut parser: Processor<StdSyncHandler> = Processor::new();
            parser.advance(&mut term, &kitty_pushes(4097));
        });
        assert!(result.is_err());
    }

    #[test]
    fn pushes_past_the_keyboard_mode_limit_are_undone_before_the_core_sees_them() {
        let count = 5000;
        let limit = usize::from(kbd_guard::MAX_DEPTH);
        let stream = kitty_pushes(count);
        // Every push past the limit is followed by one pop, nothing else changes.
        let mut expected = Vec::new();
        for n in 0..count {
            expected.extend_from_slice(&kitty_push(n));
            if n >= limit {
                expected.extend_from_slice(kbd_guard::POP);
            }
        }
        for (chunk, busy) in [(stream.len(), 0), (64, 2), (7, 1), (1, 0)] {
            let pieces: Vec<&[u8]> = stream.chunks(chunk).collect();
            let world = run(&pieces, busy);
            assert!(world.parsed == expected, "chunk {chunk} busy {busy}");
            // The core takes it without a panic, and the newest mode within the limit is active.
            let mut term = kitty_term();
            let mut parser: Processor<StdSyncHandler> = Processor::new();
            parser.advance(&mut term, &world.parsed);
            let flags = (limit - 1) % 31 + 1;
            assert_eq!(flags, 8);
            assert_eq!(
                *term.mode() & TermMode::KITTY_KEYBOARD_PROTOCOL,
                TermMode::REPORT_ALL_KEYS_AS_ESC
            );
        }
    }

    #[test]
    fn the_recorder_never_gets_the_added_pops() {
        let stream = kitty_pushes(300);
        let world = Rc::new(RefCell::new(World::default()));
        let slot = recorder::Slot::new(|| {});
        slot.capture.arm(1, 1 << 16, std::time::Instant::now());
        let mut reader = TapReader::new(
            Pipe(stream.chunks(10).map(<[u8]>::to_vec).collect()),
            TestSink(world.clone()),
        )
        .with_recorder(slot.clone());
        for _ in 0..100 {
            pass(&mut reader, &world, 1);
        }
        let excess = 300 - usize::from(kbd_guard::MAX_DEPTH);
        assert_eq!(
            world.borrow().parsed.len(),
            stream.len() + excess * kbd_guard::POP.len()
        );
        assert_eq!(slot.capture.take(1).unwrap().bytes, stream);
    }

    #[test]
    fn a_mark_right_after_a_push_past_the_limit_is_recorded_after_the_pop() {
        let mut stream = kitty_pushes(usize::from(kbd_guard::MAX_DEPTH) + 1);
        let before = stream.len();
        stream.extend_from_slice(b"\x1b]133;A\x07$ ");
        for busy in [0, 3] {
            let world = run(&[&stream], busy);
            let mut expected = stream[..before].to_vec();
            expected.extend_from_slice(kbd_guard::POP);
            expected.extend_from_slice(&stream[before..]);
            assert_eq!(world.parsed, expected, "busy {busy}");
            assert_eq!(
                world.marks,
                [(Mark::PromptStart, before + kbd_guard::POP.len() + 8)],
                "busy {busy}"
            );
        }
    }

    #[test]
    fn a_pass_that_ends_right_after_a_push_past_the_limit_still_gets_another_one() {
        // The core's loop stops after a large read without asking for more: the pop and the
        // rest of the read are held back, the PTY is empty, and nothing else would wake it.
        let mut stream = kitty_pushes(usize::from(kbd_guard::MAX_DEPTH) + 1);
        let before = stream.len();
        stream.extend_from_slice(b"tail");
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(VecDeque::from([stream.clone()]));
        let mut reader = TapReader::new(pipe, TestSink(world.clone()));
        let mut buf = vec![0u8; stream.len() + FULL];
        let got = reader.read(&mut buf).unwrap();
        world.borrow_mut().parsed.extend_from_slice(&buf[..got]);
        assert_eq!(got, before, "the read was cut after the push");
        assert!(
            world.borrow().wake_requested,
            "a wake-up was requested for what is held back"
        );
        // The pop alone may end the pass as well: the rest of the read is still held back.
        let mut next = [0u8; FULL];
        let got = reader.read(&mut next).unwrap();
        assert_eq!(&next[..got], kbd_guard::POP);
        world.borrow_mut().parsed.extend_from_slice(&next[..got]);
        assert!(world.borrow().wake_requested, "asked again after the pop");
        pass(&mut reader, &world, 0);
        let mut expected = stream[..before].to_vec();
        expected.extend_from_slice(kbd_guard::POP);
        expected.extend_from_slice(b"tail");
        assert_eq!(world.borrow().parsed, expected);
        assert!(reader.pending.is_empty());
        // The wake-up was taken (it is level-triggered): the loop does not spin.
        assert!(!world.borrow().wake_requested);

        // Held-back bytes that do not fit into the loop's buffer ask for a pass as well.
        let world = Rc::new(RefCell::new(World::default()));
        let mut reader = TapReader::new(Pipe(VecDeque::new()), TestSink(world.clone()));
        reader.pending = b"more output".to_vec();
        let mut small = [0u8; 4];
        assert_eq!(reader.read(&mut small).unwrap(), 4);
        assert!(world.borrow().wake_requested);
        let mut rest = [0u8; FULL];
        assert_eq!(reader.read(&mut rest).unwrap(), 7);
        assert!(
            !world.borrow().wake_requested,
            "the wake-up was taken and nothing is held back any more"
        );
    }

    #[test]
    fn streams_within_the_keyboard_mode_limit_are_unchanged() {
        // Push and pop in turn, also across the screens and a reset: never past the limit.
        let mut stream = Vec::new();
        for _ in 0..50 {
            stream.extend_from_slice(&kitty_pushes(200));
            stream.extend_from_slice(b"\x1b[?1049h");
            stream.extend_from_slice(&kitty_pushes(200));
            stream.extend_from_slice(b"\x1b[<200u\x1b[?1049l\x1b[<100u\x1b[<100u");
        }
        stream.extend_from_slice(&kitty_pushes(250));
        stream.extend_from_slice(b"\x1bc");
        stream.extend_from_slice(&kitty_pushes(250));
        let world = run(&[&stream], 1);
        assert!(world.parsed == stream);
    }

    /// Sends `stream` in reads of `piece` bytes through a tap with `scanner` into a real
    /// terminal core of `lines` by `columns` cells, as the event loop does, and returns the core.
    fn through_the_core(
        stream: &[u8],
        piece: usize,
        scanner: Scanner,
        lines: usize,
        columns: usize,
    ) -> Term<Quiet> {
        let world = Rc::new(RefCell::new(World::default()));
        let pipe = Pipe(stream.chunks(piece).map(<[u8]>::to_vec).collect());
        let mut reader = TapReader::new(pipe, TestSink(world)).with_scanner(scanner);
        let mut term = Term::new(Config::default(), &Size::new(lines, columns), Quiet);
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(got) => parser.advance(&mut term, &buf[..got]),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                    if reader.inner.0.is_empty() && reader.pending.is_empty() {
                        break;
                    }
                }
                Err(err) => panic!("{err}"),
            }
        }
        term
    }

    fn marks_on(term: &Term<Quiet>, column: usize) -> usize {
        use alacritty_terminal::index::{Column, Line, Point};
        term.grid()[Point::new(Line(0), Column(column))]
            .zerowidth()
            .map_or(0, <[char]>::len)
    }

    #[test]
    fn a_flood_of_combining_marks_reaches_the_core_as_a_bounded_row() {
        use crate::osc133::MAX_MARKS;
        // Two and three bytes per mark: a megabyte and a half would be a million marks.
        let mut stream = b"e".to_vec();
        stream.extend("\u{301}".repeat(500_000).bytes());
        stream.extend_from_slice(b"a");
        stream.extend("\u{200d}".repeat(200_000).bytes());
        // Text with marks within the limit, in other scripts too.
        stream.extend_from_slice("\u{1}x\u{301} क\u{901} ก\u{e49}".as_bytes());
        for piece in [1 << 20, 4096, 999, 3, 1] {
            // (Reads of one byte: 2 MB of them take a while in a test build.)
            let stream = if piece < 10 {
                &stream[..20_000]
            } else {
                &stream[..]
            };
            let term = through_the_core(stream, piece, Scanner::new(), 5, 200);
            assert_eq!(marks_on(&term, 0), MAX_MARKS, "reads of {piece}");
            assert_eq!(marks_on(&term, 1), if piece < 10 { 0 } else { MAX_MARKS });
            if piece >= 10 {
                // Marks within the limit are all there.
                assert_eq!(cell_char(&term, 1), 'a', "reads of {piece}");
                assert_eq!(cell_char(&term, 2), 'x', "reads of {piece}");
                assert_eq!(marks_on(&term, 2), 1, "reads of {piece}");
                assert_eq!(marks_on(&term, 4), 1, "reads of {piece}");
                assert_eq!(marks_on(&term, 6), 1, "reads of {piece}");
            }
        }
    }

    fn cell_char(term: &Term<Quiet>, column: usize) -> char {
        use alacritty_terminal::index::{Column, Line, Point};
        term.grid()[Point::new(Line(0), Column(column))].c
    }

    /// The bytes of all addresses of links in the visible grid of `term`, and how many cells
    /// carry a link.
    fn live_links(term: &Term<Quiet>, columns: usize) -> (usize, usize) {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line, Point};
        let (mut bytes, mut cells) = (0, 0);
        let mut last = None;
        for line in 0..term.screen_lines() {
            for column in 0..columns {
                let cell = &term.grid()[Point::new(Line(line as i32), Column(column))];
                match cell.hyperlink() {
                    Some(link) => {
                        cells += 1;
                        // A link over several cells is kept once.
                        if last.as_ref() != Some(&link) {
                            bytes += link.uri().len() + link.id().len();
                        }
                        last = Some(link);
                    }
                    None => last = None,
                }
            }
        }
        (bytes, cells)
    }

    #[test]
    fn a_flood_of_unique_links_uses_a_bounded_amount_in_the_core_and_keeps_the_text() {
        let budget = 1 << 20;
        let mut stream = Vec::new();
        for n in 0..3000 {
            stream.extend_from_slice(format!("\x1b]8;id={n};https://example.org/{n}/").as_bytes());
            stream.resize(stream.len() + 1000, b'p');
            stream.extend_from_slice(b"\x1b\\x\x1b]8;;\x1b\\");
        }
        let (lines, columns) = (40, 100);
        for piece in [1 << 20, 4096, 77] {
            let scanner = Scanner::new().with_link_budget(budget);
            let term = through_the_core(&stream, piece, scanner, lines, columns);
            let (bytes, cells) = live_links(&term, columns);
            assert!(
                cells > 500 && cells < 1500,
                "reads of {piece}: {cells} links"
            );
            assert!(bytes <= budget, "reads of {piece}: {bytes} bytes");
            // All the text is there (3000 cells on 30 lines); the links after the budget are
            // plain text.
            let text = (0..3000)
                .filter(|n| {
                    use alacritty_terminal::index::{Column, Line, Point};
                    let at = Point::new(Line((n / columns) as i32), Column(n % columns));
                    term.grid()[at].c == 'x'
                })
                .count();
            assert_eq!(text, 3000, "reads of {piece}");
        }
    }

    #[test]
    fn erasing_the_history_on_the_alternate_screen_does_not_renew_the_link_budget() {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::index::{Column, Line, Point};
        let budget = 1 << 18;
        let links = |from: usize| -> Vec<u8> {
            let mut stream = Vec::new();
            for n in from..from + 600 {
                stream.extend_from_slice(
                    format!("\x1b]8;id={n};https://example.org/{n}/").as_bytes(),
                );
                stream.resize(stream.len() + 1000, b'p');
                stream.extend_from_slice(b"\x1b\\x\x1b]8;;\x1b\\\r\n");
            }
            stream
        };
        // Links into the history, `CSI 3 J` on the alternate screen, and more links.
        let mut stream = links(0);
        stream.extend_from_slice(b"\x1b[?1049h\x1b[3J\x1b[?1049l");
        stream.extend(links(600));
        let scanner = Scanner::new().with_link_budget(budget);
        let term = through_the_core(&stream, 4096, scanner, 10, 20);
        // Every link the core holds, on the screen and in the history.
        let (mut bytes, mut first_kept) = (0, false);
        for line in term.topmost_line().0..=term.bottommost_line().0 {
            let cell = &term.grid()[Point::new(Line(line), Column(0))];
            if let Some(link) = cell.hyperlink() {
                bytes += link.uri().len() + link.id().len();
                first_kept |= link.id() == "0";
            }
        }
        // The first links are still in the history (the core cleared none of it).
        assert!(first_kept);
        assert!(bytes <= budget, "{bytes} bytes of links");
    }

    #[test]
    fn normal_links_and_long_ones_behave_in_the_core() {
        use alacritty_terminal::index::{Column, Line, Point};
        let mut stream = b"\x1b]8;id=a1;https://example.org/p?q=1;2\x1b\\click\x1b]8;;\x1b\\ no \
                           \x1b]8;;file:///home/u/f.txt\x07f\x1b]8;;\x07 \x1b]8;;"
            .to_vec();
        stream.extend_from_slice(b"https://example.org/");
        stream.resize(stream.len() + 6000, b'l');
        stream.extend_from_slice(b"\x1b\\L\x1b]8;;\x1b\\z");
        let term = through_the_core(&stream, 1 << 16, Scanner::new(), 5, 40);
        let at = |column: usize| term.grid()[Point::new(Line(0), Column(column))].hyperlink();
        let first = at(0).unwrap();
        assert_eq!(first.uri(), "https://example.org/p?q=1;2");
        assert_eq!(first.id(), "a1");
        assert_eq!(at(4).unwrap().uri(), first.uri());
        assert!(at(5).is_none() && at(7).is_none());
        assert_eq!(at(9).unwrap().uri(), "file:///home/u/f.txt");
        assert!(at(10).is_none());
        // A very long address is cut; the text after it is plain again.
        let long = at(11).unwrap();
        assert_eq!(long.uri().len(), crate::osc133::MAX_LINK - 1);
        assert!(long.uri().starts_with("https://example.org/lll"));
        assert_eq!(term.grid()[Point::new(Line(0), Column(11))].c, 'L');
        assert!(at(12).is_none());
        assert_eq!(term.grid()[Point::new(Line(0), Column(12))].c, 'z');
    }
}
