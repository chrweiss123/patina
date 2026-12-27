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

/// The newest output, at most `cap` bytes; grows only as output comes.
pub struct Ring {
    buf: VecDeque<u8>,
    cap: usize,
    /// Bytes were dropped: while nothing is kept, the next output must not start with the
    /// continuation bytes of a character whose start went.
    cut: bool,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self {
            buf: VecDeque::new(),
            cap,
            cut: false,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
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
}
