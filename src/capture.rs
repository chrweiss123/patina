// SPDX-License-Identifier: GPL-3.0-or-later
//! Output capture for the broadcast comparison: after a command of the broadcast input line,
//! each target pane's output is collected for a short while, only in memory, to group equal
//! outputs (see `compare.rs`).
//!
//! The PTY reader hands every chunk to the pane's recorder slot (`recorder::Slot::feed`),
//! which hands it here first: exactly the bytes the terminal gets, without the sequences
//! Patina adds itself. Unarmed, that costs one relaxed atomic load per read. Armed, the bytes
//! are appended up to a cap (beyond it they are dropped and the capture is marked as cut);
//! the time of the last chunk and the last 4 KiB are kept even then, so "quiet" and "a prompt
//! came" still work. Nothing is ever written anywhere: `take` hands the bytes over and forgets
//! them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

/// Most bytes kept per pane.
pub const PANE_CAP: usize = 64 * 1024;
/// Most memory for one run, over all its panes (the bytes kept and the tails).
pub const RUN_CAP: usize = 16 * 1024 * 1024;
/// The end of the output `progress` shows (to see whether a prompt came).
pub const TAIL_BYTES: usize = 4096;

/// The cap per pane for a run over `targets` panes: its share of the run's memory, less its
/// tail.
pub fn cap_for(targets: usize) -> usize {
    PANE_CAP.min((RUN_CAP / targets.max(1)).saturating_sub(2 * TAIL_BYTES))
}

/// How far a pane's capture got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    /// When the capture was armed.
    pub started: Instant,
    /// When the last chunk came (`started` before the first one).
    pub last: Instant,
    /// Bytes kept.
    pub len: usize,
    /// Bytes were dropped at the cap.
    pub truncated: bool,
    /// The last bytes that came (at most `TAIL_BYTES`), also beyond the cap.
    pub tail: Vec<u8>,
    /// The shell integration's marks said the command ended: an `OSC 133;C` (its output
    /// starts) and after it an `OSC 133;D` (it ended) or `OSC 133;A` (the next prompt).
    pub marked_end: bool,
}

/// What a pane's capture collected.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub bytes: Vec<u8>,
    pub truncated: bool,
}

#[derive(Debug)]
struct Buf {
    run: u64,
    bytes: Vec<u8>,
    cap: usize,
    truncated: bool,
    started: Instant,
    last: Instant,
    /// The newest bytes; between `TAIL_BYTES` and twice that once enough came (never more:
    /// its memory is reserved once).
    tail: Vec<u8>,
    marks: MarkScan,
}

/// Finds the shell integration's marks of a command's output and end in the captured
/// stream, also when a mark is split over two reads (it keeps how much of the mark's start
/// it has seen, byte by byte, instead of the bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MarkScan {
    /// Bytes of `MARK_START` matched at the end of the last read.
    matched: usize,
    /// An `OSC 133;C` came.
    output: bool,
    /// After it, an `OSC 133;D` or `OSC 133;A`.
    ended: bool,
}

/// How every mark starts; the letter after it says which one it is.
const MARK_START: &[u8] = b"\x1b]133;";

impl MarkScan {
    fn feed(&mut self, bytes: &[u8]) {
        if self.ended {
            return;
        }
        for &byte in bytes {
            if self.matched == MARK_START.len() {
                self.matched = 0;
                match byte {
                    b'C' => self.output = true,
                    b'D' | b'A' if self.output => {
                        self.ended = true;
                        return;
                    }
                    _ => {}
                }
            }
            if byte == MARK_START[self.matched] {
                self.matched += 1;
            } else {
                // Only ESC starts the pattern again (it occurs nowhere else in it).
                self.matched = usize::from(byte == MARK_START[0]);
            }
        }
    }
}

/// One pane's capture (in its recorder slot, shared with the PTY reader).
#[derive(Debug, Default)]
pub struct Tap {
    armed: AtomicBool,
    buf: Mutex<Option<Buf>>,
}

impl Tap {
    fn lock(&self) -> MutexGuard<'_, Option<Buf>> {
        self.buf
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts collecting for `run`, at most `cap` bytes; an older run's bytes are dropped.
    pub fn arm(&self, run: u64, cap: usize, now: Instant) {
        let mut guard = self.lock();
        *guard = Some(Buf {
            run,
            bytes: Vec::new(),
            cap,
            truncated: false,
            started: now,
            last: now,
            tail: Vec::new(),
            marks: MarkScan::default(),
        });
        self.armed.store(true, Ordering::Release);
    }

    /// Bytes the PTY delivered (called by the reader for every read).
    pub fn feed(&self, bytes: &[u8]) {
        if bytes.is_empty() || !self.armed.load(Ordering::Relaxed) {
            return;
        }
        let Ok(mut guard) = self.buf.lock() else {
            return;
        };
        let Some(buf) = guard.as_mut() else {
            return;
        };
        let room = buf.cap.saturating_sub(buf.bytes.len());
        if bytes.len() > room {
            buf.truncated = true;
        }
        let kept = &bytes[..bytes.len().min(room)];
        // Grown by hand: the usual doubling could take almost twice the cap.
        let needed = buf.bytes.len() + kept.len();
        if needed > buf.bytes.capacity() {
            let target = (2 * buf.bytes.len()).max(needed).min(buf.cap);
            buf.bytes.reserve_exact(target - buf.bytes.len());
        }
        buf.bytes.extend_from_slice(kept);
        let keep = &bytes[bytes.len().saturating_sub(TAIL_BYTES)..];
        if buf.tail.capacity() == 0 {
            buf.tail.reserve_exact(2 * TAIL_BYTES);
        }
        if buf.tail.len() + keep.len() > 2 * TAIL_BYTES {
            let cut = (buf.tail.len() + keep.len() - TAIL_BYTES).min(buf.tail.len());
            buf.tail.drain(..cut);
        }
        buf.tail.extend_from_slice(keep);
        buf.marks.feed(bytes);
        buf.last = Instant::now();
    }

    /// How far the capture of `run` got; `None` if the tap collects for no run or another one.
    pub fn progress(&self, run: u64) -> Option<Progress> {
        let guard = self.lock();
        let buf = guard.as_ref().filter(|buf| buf.run == run)?;
        Some(Progress {
            started: buf.started,
            last: buf.last,
            len: buf.bytes.len(),
            truncated: buf.truncated,
            tail: buf.tail[buf.tail.len().saturating_sub(TAIL_BYTES)..].to_vec(),
            marked_end: buf.marks.ended,
        })
    }

    /// Hands over what `run` collected and stops collecting; `None` for another run (which
    /// keeps collecting).
    pub fn take(&self, run: u64) -> Option<Captured> {
        let mut guard = self.lock();
        if guard.as_ref().is_none_or(|buf| buf.run != run) {
            return None;
        }
        self.armed.store(false, Ordering::Release);
        guard.take().map(|buf| Captured {
            bytes: buf.bytes,
            truncated: buf.truncated,
        })
    }

    /// Stops collecting and forgets what was collected.
    pub fn disarm(&self) {
        let mut guard = self.lock();
        self.armed.store(false, Ordering::Release);
        *guard = None;
    }

    /// Whether the tap collects for a run.
    #[cfg(test)]
    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    /// The memory the collected bytes and the tail hold (for tests).
    #[cfg(test)]
    fn capacity(&self) -> usize {
        self.lock()
            .as_ref()
            .map_or(0, |buf| buf.bytes.capacity() + buf.tail.capacity())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unarmed_tap_keeps_nothing() {
        let tap = Tap::default();
        tap.feed(b"secret");
        assert!(!tap.armed());
        assert_eq!(tap.progress(0), None);
        assert_eq!(tap.take(0), None);
    }

    #[test]
    fn armed_it_collects_until_taken() {
        let tap = Tap::default();
        let now = Instant::now();
        tap.arm(7, 1024, now);
        assert!(tap.armed());
        let progress = tap.progress(7).unwrap();
        assert_eq!((progress.len, progress.last), (0, now));
        tap.feed(b"up 3 days\r\n");
        tap.feed(b"");
        tap.feed(b"$ ");
        let progress = tap.progress(7).unwrap();
        assert_eq!(progress.len, 13);
        assert!(progress.last >= now);
        assert_eq!(progress.tail, b"up 3 days\r\n$ ");
        assert!(!progress.truncated);
        // Another run's questions get nothing, and do not stop it.
        assert_eq!(tap.progress(6), None);
        assert_eq!(tap.take(6), None);
        assert!(tap.armed());
        let captured = tap.take(7).unwrap();
        assert_eq!(captured.bytes, b"up 3 days\r\n$ ");
        assert!(!captured.truncated);
        // Taken: nothing more is kept.
        assert!(!tap.armed());
        tap.feed(b"more");
        assert_eq!(tap.take(7), None);
    }

    #[test]
    fn the_end_marks_are_found_wherever_the_reads_split_them() {
        let stream: &[u8] = b"ls\r\n\x1b]133;C\x07a\r\nb\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ";
        let ended = |pieces: &[&[u8]]| {
            let tap = Tap::default();
            tap.arm(1, 1024, Instant::now());
            for piece in pieces {
                tap.feed(piece);
            }
            tap.progress(1).unwrap().marked_end
        };
        assert!(ended(&[stream]));
        for at in 0..=stream.len() {
            let (head, rest) = stream.split_at(at);
            assert!(ended(&[head, rest]), "split at {at}");
        }
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();
        assert!(ended(&bytes), "byte by byte");
        // Not ended: no output mark before the end, the end mark not complete, other OSCs.
        assert!(!ended(&[b"\x1b]133;D;0\x07\x1b]133;A\x07$ "]));
        assert!(!ended(&[b"\x1b]133;C\x07out\x1b]133"]));
        assert!(!ended(&[
            b"\x1b]133;C\x07\x1b]7;file://h/\x07\x1b]1337;D\x07"
        ]));
        assert!(!ended(&[b"\x1b]133;C\x07out\r\n"]));
        // An ESC inside a mark's start begins a new one.
        assert!(ended(&[b"\x1b]133;C\x07\x1b]1\x1b]133;D\x07"]));
    }

    #[test]
    fn the_cap_cuts_the_bytes_but_not_the_tail() {
        let tap = Tap::default();
        tap.arm(1, 10, Instant::now());
        tap.feed(b"0123456");
        tap.feed(b"789abc");
        let progress = tap.progress(1).unwrap();
        assert_eq!(progress.len, 10);
        assert!(progress.truncated);
        assert_eq!(progress.tail, b"0123456789abc");
        // The tail is the newest TAIL_BYTES, however much came.
        let big = vec![b'x'; 3 * TAIL_BYTES];
        tap.feed(&big);
        tap.feed(b"$ ");
        let tail = tap.progress(1).unwrap().tail;
        assert_eq!(tail.len(), TAIL_BYTES);
        assert!(tail.ends_with(b"x$ "));
        let captured = tap.take(1).unwrap();
        assert_eq!(captured.bytes, b"0123456789");
        assert!(captured.truncated);
    }

    #[test]
    fn a_new_run_replaces_the_old_one() {
        let tap = Tap::default();
        tap.arm(1, 100, Instant::now());
        tap.feed(b"old");
        tap.arm(2, 100, Instant::now());
        tap.feed(b"new");
        assert_eq!(tap.take(1), None, "a stale run");
        assert_eq!(tap.take(2).unwrap().bytes, b"new");
        tap.arm(3, 100, Instant::now());
        tap.feed(b"x");
        tap.disarm();
        assert!(!tap.armed());
        assert_eq!(tap.progress(3), None);
    }

    #[test]
    fn the_cap_per_pane_shares_the_run_cap() {
        assert_eq!(cap_for(0), PANE_CAP);
        assert_eq!(cap_for(2), PANE_CAP);
        assert_eq!(cap_for(200), PANE_CAP);
        assert_eq!(cap_for(1000), RUN_CAP / 1000 - 2 * TAIL_BYTES);
        assert!((cap_for(1000) + 2 * TAIL_BYTES) * 1000 <= RUN_CAP);
        assert_eq!(cap_for(10_000), 0);
    }

    #[test]
    fn the_memory_never_grows_past_the_cap_and_the_tail() {
        for cap in [1, 1000, 16_777, PANE_CAP] {
            let tap = Tap::default();
            tap.arm(1, cap, Instant::now());
            // Chunks of every size, as the reader delivers them.
            for size in [1, 7, 100, 999, 4096, 5000, 65_536, 3, 17_000] {
                tap.feed(&vec![b'x'; size]);
                assert!(
                    tap.capacity() <= cap + 2 * TAIL_BYTES,
                    "cap {cap}, chunk {size}: {}",
                    tap.capacity()
                );
            }
            assert_eq!(tap.progress(1).unwrap().len, cap);
            assert_eq!(tap.progress(1).unwrap().tail.len(), TAIL_BYTES);
        }
    }

    #[test]
    fn the_reader_thread_can_feed_while_the_gui_looks() {
        let tap = std::sync::Arc::new(Tap::default());
        tap.arm(1, PANE_CAP, Instant::now());
        let writer = {
            let tap = tap.clone();
            std::thread::spawn(move || {
                for _ in 0..1000 {
                    tap.feed(b"0123456789");
                }
            })
        };
        for _ in 0..100 {
            let _ = tap.progress(1);
        }
        writer.join().unwrap();
        assert_eq!(tap.take(1).unwrap().bytes.len(), 10_000);
    }
}
