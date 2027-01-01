// SPDX-License-Identifier: GPL-3.0-or-later
//! The newest output of a kept shell (see `persist_daemon.rs`): a bounded byte ring that the
//! session service replays into a fresh terminal when a window attaches again.
//!
//! When it is full, the oldest bytes go, then the rest of the line they cut (if its end is near)
//! and any UTF-8 continuation bytes at the front, so a replay starts at a clean place. Plain
//! Rust: the fuzz crate compiles this file as it is.

use std::collections::VecDeque;

/// Bytes kept per shell.
pub const RING_BYTES: usize = 4 << 20;

/// How far after the cut a line end is looked for.
const LINE_LOOKAHEAD: usize = 4096;

/// The terminal modes a replay sets again once the output that set them is gone: the alternate
/// screen (47, 1047 and 1049 count as one), application cursor keys (1), autowrap (7), the
/// cursor (25), the mouse (1000, 1002, 1003, 1005, 1006, 1015), focus reports (1004) and
/// bracketed paste (2004); each with the value it has in a fresh terminal.
const MODES: [(u16, bool); 12] = [
    (1049, false),
    (1, false),
    (7, true),
    (25, true),
    (1000, false),
    (1002, false),
    (1003, false),
    (1004, false),
    (1005, false),
    (1006, false),
    (1015, false),
    (2004, false),
];

/// Where the scanner of [`Modes`] is in an escape sequence.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scan {
    #[default]
    Ground,
    Escape,
    /// After `ESC [`.
    Csi,
    /// After `ESC [ ?`: the parameters of a private mode sequence.
    Private,
}

/// The modes the output set, as the last `CSI ? n h` or `CSI ? n l` for each said (also in the
/// part of the output that is gone). It follows the core's parser where that matters: ESC starts
/// a sequence from any state, CAN and SUB end one, other C0 controls do not.
#[derive(Clone, Copy, Default)]
struct Modes {
    /// The value set last, per entry of [`MODES`].
    value: [Option<bool>; MODES.len()],
    state: Scan,
    /// The parameter being read, and those of the sequence so far.
    number: u32,
    params: [u16; 8],
    count: usize,
}

impl Modes {
    fn scan(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.state = match (self.state, byte) {
                (_, 0x1b) => Scan::Escape,
                (_, 0x18 | 0x1a) => Scan::Ground,
                (Scan::Escape, b'[') => Scan::Csi,
                // RIS: a fresh terminal.
                (Scan::Escape, b'c') => {
                    self.value = [None; MODES.len()];
                    Scan::Ground
                }
                (Scan::Csi, b'?') => {
                    self.number = 0;
                    self.count = 0;
                    Scan::Private
                }
                (Scan::Private, b'0'..=b'9') => {
                    self.number =
                        (self.number * 10 + u32::from(byte - b'0')).min(u32::from(u16::MAX));
                    Scan::Private
                }
                (Scan::Private, b';') => {
                    self.push_number();
                    Scan::Private
                }
                (Scan::Private, b'h' | b'l') => {
                    self.push_number();
                    for &number in &self.params[..self.count] {
                        let number = if matches!(number, 47 | 1047) {
                            1049
                        } else {
                            number
                        };
                        if let Some(slot) = MODES.iter().position(|&(mode, _)| mode == number) {
                            self.value[slot] = Some(byte == b'h');
                        }
                    }
                    Scan::Ground
                }
                (state @ (Scan::Escape | Scan::Csi | Scan::Private), 0..=0x1f) => state,
                _ => Scan::Ground,
            };
        }
    }

    fn push_number(&mut self) {
        if self.count < self.params.len() {
            self.params[self.count] = self.number as u16;
            self.count += 1;
        }
        self.number = 0;
    }

    /// The sequences that put a fresh terminal into the modes the output left.
    fn restore(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (&(mode, fresh), value) in MODES.iter().zip(self.value) {
            if let Some(value) = value.filter(|&value| value != fresh) {
                let last = if value { 'h' } else { 'l' };
                out.extend_from_slice(format!("\x1b[?{mode}{last}").as_bytes());
            }
        }
        out
    }
}

/// The newest output, at most `cap` bytes; grows only as output comes.
pub struct Ring {
    buf: VecDeque<u8>,
    cap: usize,
    /// Bytes were dropped: while nothing is kept, the next output must not start with the
    /// continuation bytes of a character whose start went.
    cut: bool,
    /// What the output set, also the part that was dropped.
    modes: Modes,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self {
            buf: VecDeque::new(),
            cap,
            cut: false,
            modes: Modes::default(),
        }
    }

    /// The sequences a replay starts with: the modes a program set in output that was dropped
    /// (nothing while everything is still kept). A program that entered the alternate screen
    /// and wrote on for a while would otherwise come back on the main screen, without its
    /// mouse and paste modes.
    pub fn restore_modes(&self) -> Vec<u8> {
        if self.cut {
            self.modes.restore()
        } else {
            Vec::new()
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.modes.scan(bytes);
        // A cut that left nothing (its line ended right at the end) starts the next output.
        let fresh = self.cut && self.buf.is_empty();
        let huge = bytes.len() > self.cap;
        let bytes = if huge {
            self.buf.clear();
            &bytes[bytes.len() - self.cap..]
        } else {
            bytes
        };
        let over = (self.buf.len() + bytes.len()).saturating_sub(self.cap);
        self.buf.drain(..over);
        self.buf.extend(bytes);
        if huge || over > 0 {
            self.cut = true;
            self.trim_front();
        } else if fresh {
            self.skip_continuation();
        }
    }

    /// After a cut: up to the next line end if it is near, then past continuation bytes.
    fn trim_front(&mut self) {
        let window = self.buf.len().min(LINE_LOOKAHEAD);
        if let Some(at) = self.buf.range(..window).position(|&byte| byte == b'\n') {
            self.buf.drain(..=at);
        }
        self.skip_continuation();
    }

    /// Drops UTF-8 continuation bytes at the front.
    fn skip_continuation(&mut self) {
        let continuation = self
            .buf
            .iter()
            .take_while(|&&byte| (0x80..=0xBF).contains(&byte))
            .count();
        self.buf.drain(..continuation);
    }

    pub fn as_slices(&self) -> (&[u8], &[u8]) {
        self.buf.as_slices()
    }

    #[cfg(any(test, fuzzing))]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[cfg(any(test, fuzzing))]
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// The kept bytes in one piece.
    #[cfg(any(test, fuzzing))]
    pub fn to_vec(&self) -> Vec<u8> {
        let (front, back) = self.as_slices();
        [front, back].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_output_is_kept_whole() {
        let mut ring = Ring::new(64);
        assert!(ring.is_empty());
        ring.push(b"hello ");
        ring.push(b"world\n");
        assert_eq!(ring.to_vec(), b"hello world\n");
        assert_eq!(ring.len(), 12);
    }

    #[test]
    fn a_full_ring_drops_the_oldest_lines() {
        let mut ring = Ring::new(16);
        ring.push(b"line1\nline2\n");
        ring.push(b"line3\nline4\n");
        // 24 bytes into 16: the first 8 go, then the rest of the cut line ("e2\n").
        assert_eq!(ring.to_vec(), b"line3\nline4\n");
        assert!(ring.len() <= 16);
    }

    #[test]
    fn no_continuation_byte_at_the_front() {
        let mut ring = Ring::new(8);
        // No line end: only the cut UTF-8 character is dropped.
        ring.push("aäääää".as_bytes());
        let kept = ring.to_vec();
        assert!(kept.len() <= 8);
        assert!(!(0x80..=0xBF).contains(&kept[0]));
        assert!(std::str::from_utf8(&kept).is_ok());
    }

    #[test]
    fn output_after_a_cut_that_left_nothing_starts_at_a_character() {
        let mut ring = Ring::new(8);
        ring.push(b"abcdefgh");
        // One more byte: the cut line ends at the very end, so nothing is kept.
        ring.push(b"\n");
        assert!(ring.is_empty());
        // Continuation bytes now (also in a later piece) are not kept at the front.
        ring.push(b"\x80");
        ring.push(b"\xA4y\xC3\xA4");
        assert_eq!(ring.to_vec(), "y\u{e4}".as_bytes());
        // A ring that never dropped anything keeps what it gets.
        let mut whole = Ring::new(8);
        whole.push(b"\x80z");
        assert_eq!(whole.to_vec(), b"\x80z");
    }

    #[test]
    fn one_huge_push_keeps_its_end() {
        let mut ring = Ring::new(10);
        ring.push(b"old");
        let big: Vec<u8> = (0..100u8).map(|i| b'a' + i % 26).collect();
        ring.push(&big);
        let kept = ring.to_vec();
        assert!(kept.len() <= 10);
        assert!(big.ends_with(&kept));
    }

    #[test]
    fn the_content_is_always_a_suffix_of_everything_pushed() {
        let mut all = Vec::new();
        let mut ring = Ring::new(100);
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..500 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let len = (seed % 40) as usize;
            let piece: Vec<u8> = (0..len)
                .map(|i| match (seed >> (i % 50)) % 7 {
                    0 => b'\n',
                    1 => 0xC3,
                    2 => 0xA4,
                    _ => b'x',
                })
                .collect();
            all.extend_from_slice(&piece);
            ring.push(&piece);
            let kept = ring.to_vec();
            assert!(kept.len() <= 100);
            assert!(all.ends_with(&kept));
            // Once something was dropped, the replay starts at a character boundary.
            if kept.len() < all.len() {
                if let Some(first) = kept.first() {
                    assert!(!(0x80..=0xBF).contains(first));
                }
            }
        }
    }

    #[test]
    fn the_modes_of_dropped_output_are_set_again_by_the_replay() {
        let mut ring = Ring::new(32);
        // Nothing is dropped yet: the replay has the sequences itself.
        ring.push(b"\x1b[?1049h\x1b[?1000;1006h\x1b[?25l");
        assert!(ring.restore_modes().is_empty());
        // A sequence split over two pushes counts; then enough output drops all of it.
        ring.push(b"\x1b[?20");
        ring.push(b"04h\x1b[?47l\x1b[?1049h");
        for _ in 0..10 {
            ring.push(b"0123456789\n");
        }
        assert!(!ring.to_vec().windows(2).any(|pair| pair == b"\x1b["));
        assert_eq!(
            ring.restore_modes(),
            b"\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[?2004h"
        );
        // What was reset is not set again: a mode back at its start value, the alternate
        // screen left by another form, and everything after RIS.
        ring.push(b"\x1b[?25h\x1b[?1000l\x1b[?1047l\n");
        assert_eq!(ring.restore_modes(), b"\x1b[?1006h\x1b[?2004h");
        ring.push(b"x\x1bc\x1b[?7l\n");
        assert_eq!(ring.restore_modes(), b"\x1b[?7l");
    }

    #[test]
    fn odd_sequences_change_no_mode() {
        let mut ring = Ring::new(8);
        // Not private, too few or too many digits, interrupted by CAN or by text, an unknown mode.
        ring.push(b"\x1b[1049h\x1b[?1049x\x1b[?10\x18\x1b[?1049z\x1b[?1049 h\x1b[?9999h\x1b[?1049");
        ring.push(b"0123456789abcdef\n");
        assert!(ring.restore_modes().is_empty());
        // C0 controls inside a sequence are carried out without ending it; a huge number is
        // no mode; more parameters than kept are ignored.
        ring.push(
            b"\x1b[?10\n00h\x1b[?99999999999999h\x1b[?1;2;3;4;5;6;7;8;9;2004h0123456789abcdef\n",
        );
        assert_eq!(ring.restore_modes(), b"\x1b[?1h\x1b[?1000h");
    }
}
