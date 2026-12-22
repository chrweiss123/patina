// SPDX-License-Identifier: GPL-3.0-or-later
//! Scanner for the shell-integration marks (OSC 133) in the byte stream of a PTY.
//!
//! The terminal core does not expose these sequences, so the stream is looked at
//! on its way to it (see `tap.rs`); the bytes themselves are never changed.
//!
//! The marks only ever say *where* something happened: `A` a prompt starts, `B`
//! the prompt ends (the command is typed after it), `C` the command's output
//! starts, `D;<exit code>` the command finished. Nothing in the sequence is ever
//! executed or shown. The only payload that is used is the exit code, and only
//! when it consists of digits; the command's text is read from the terminal
//! grid later, never from the sequence. Anything else (other kinds, parameters
//! such as `aid=` or `cl=`, malformed or oversized sequences) is ignored.
//!
//! The scanner also follows synchronized updates (DEC mode 2026, exactly `CSI ? 2026 h` and
//! `CSI ? 2026 l`, the forms the terminal core's parser acts on inside an update): while one is
//! open, the core holds the bytes back, so the tap must not record a mark there (see `tap.rs`).

/// Longest sequence body (after `ESC ] 133 ;`) that is looked at; longer ones are ignored.
pub const MAX_BODY: usize = 96;

/// The largest exit code that is recorded (shells report 0..=255).
pub const MAX_EXIT: i32 = 255;

/// One mark of the shell integration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `A`: the prompt starts.
    PromptStart,
    /// `B`: the prompt ends; what the user types follows.
    PromptEnd,
    /// `C`: the command's output starts.
    OutputStart,
    /// `D`: the command finished, with its exit code if the sequence carried one.
    Finished(Option<i32>),
}

/// What has been seen of a sequence so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Outside of a sequence.
    Ground,
    /// After ESC.
    Esc,
    /// After `ESC ]`: this many bytes of `133;` matched.
    Prefix(u8),
    /// Inside the body of an OSC 133 sequence.
    Body,
    /// After an ESC inside the body (a string terminator `ESC \` may follow).
    BodyEsc,
    /// After `ESC [`: this many bytes of `?2026` matched.
    Sync(u8),
}

/// The bytes after `ESC ]` that make an OSC 133 sequence.
const PREFIX: &[u8; 4] = b"133;";

/// The bytes after `ESC [` that make a synchronized update's begin (`h`) or end (`l`).
const SYNC_PREFIX: &[u8; 5] = b"?2026";

/// Looks for OSC 133 sequences in a stream that arrives in arbitrary pieces.
#[derive(Debug)]
pub struct Scanner {
    state: State,
    body: Vec<u8>,
    /// Inside a synchronized update, as far as the bytes scanned tell.
    sync: bool,
    /// A `CSI ? 2026 h` was scanned since `take_sync_begun` was last called.
    sync_begun: bool,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            state: State::Ground,
            body: Vec::with_capacity(MAX_BODY),
            sync: false,
            sync_begun: false,
        }
    }
}

impl Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a synchronized update is open after the bytes scanned so far (for a mark: right
    /// after its sequence, since `scan` stops there).
    pub fn in_sync(&self) -> bool {
        self.sync
    }

    /// Whether a synchronized update was begun or extended since the last call.
    pub fn take_sync_begun(&mut self) -> bool {
        std::mem::take(&mut self.sync_begun)
    }

    /// The terminal ended the open synchronized update on its own (after its timeout).
    pub fn end_sync(&mut self) {
        self.sync = false;
    }

    /// Scans `bytes` (the next piece of the stream) up to the end of the first
    /// valid mark. Returns the offset just after its terminator and the mark;
    /// the rest of `bytes` has not been looked at, call again with it. `None`:
    /// no complete mark in `bytes` (an unfinished sequence is remembered).
    pub fn scan(&mut self, bytes: &[u8]) -> Option<(usize, Mark)> {
        let mut i = 0;
        while i < bytes.len() {
            if self.state == State::Ground {
                // The common case: skip to the next ESC.
                i += memchr::memchr(0x1b, &bytes[i..])? + 1;
                self.state = State::Esc;
                continue;
            }
            let byte = bytes[i];
            i += 1;
            match self.state {
                State::Ground => unreachable!("handled above"),
                State::Esc => {
                    self.state = match byte {
                        b']' => State::Prefix(0),
                        b'[' => State::Sync(0),
                        0x1b => State::Esc,
                        _ => State::Ground,
                    }
                }
                State::Sync(matched) if usize::from(matched) == SYNC_PREFIX.len() => {
                    self.state = match byte {
                        b'h' => {
                            self.sync = true;
                            self.sync_begun = true;
                            State::Ground
                        }
                        b'l' => {
                            self.sync = false;
                            State::Ground
                        }
                        0x1b => State::Esc,
                        _ => State::Ground,
                    }
                }
                State::Sync(matched) => {
                    self.state = if byte == SYNC_PREFIX[usize::from(matched)] {
                        State::Sync(matched + 1)
                    } else if byte == 0x1b {
                        State::Esc
                    } else {
                        State::Ground
                    }
                }
                State::Prefix(matched) => {
                    self.state = if byte == PREFIX[usize::from(matched)] {
                        if usize::from(matched) + 1 == PREFIX.len() {
                            self.body.clear();
                            State::Body
                        } else {
                            State::Prefix(matched + 1)
                        }
                    } else if byte == 0x1b {
                        State::Esc
                    } else {
                        State::Ground
                    }
                }
                State::Body => match byte {
                    0x07 => {
                        self.state = State::Ground;
                        if let Some(mark) = parse(&self.body) {
                            return Some((i, mark));
                        }
                    }
                    0x1b => self.state = State::BodyEsc,
                    // Printable ASCII only; anything else (or too much) is no mark.
                    0x20..=0x7e if self.body.len() < MAX_BODY => self.body.push(byte),
                    _ => self.state = State::Ground,
                },
                State::BodyEsc => match byte {
                    b'\\' => {
                        self.state = State::Ground;
                        if let Some(mark) = parse(&self.body) {
                            return Some((i, mark));
                        }
                    }
                    0x1b => self.state = State::Esc,
                    // An ESC that ends the body may start a CSI sequence.
                    b'[' => self.state = State::Sync(0),
                    _ => self.state = State::Ground,
                },
            }
        }
        None
    }
}

/// The mark in a sequence body (what follows `133;`), `None` if it is none we use.
fn parse(body: &[u8]) -> Option<Mark> {
    let mut params = body.split(|&byte| byte == b';');
    let kind = params.next()?;
    let mark = match kind {
        b"A" => Mark::PromptStart,
        b"B" => Mark::PromptEnd,
        b"C" => Mark::OutputStart,
        b"D" => Mark::Finished(exit_code(params.next())?),
        _ => return None,
    };
    Some(mark)
}

/// The exit code parameter of `D`. `Some(None)`: none given (empty, absent, or
/// a `key=value` option); `Some(Some(code))`: digits only, clamped to `0..=255`;
/// `None`: malformed, the whole sequence is ignored.
fn exit_code(param: Option<&[u8]>) -> Option<Option<i32>> {
    let Some(param) = param.filter(|param| !param.is_empty()) else {
        return Some(None);
    };
    if param.iter().all(u8::is_ascii_digit) {
        let mut value: i32 = 0;
        for digit in param {
            // Saturate instead of overflowing on absurdly long numbers.
            value = value
                .saturating_mul(10)
                .saturating_add(i32::from(digit - b'0'))
                .min(MAX_EXIT);
        }
        return Some(Some(value));
    }
    // Options such as `aid=1`: not an exit code, but not malformed either.
    let is_option = param
        .iter()
        .position(|&byte| byte == b'=')
        .is_some_and(|eq| {
            eq > 0
                && param[..eq]
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        });
    is_option.then_some(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All marks in `input`, fed in one piece.
    fn marks(input: &[u8]) -> Vec<Mark> {
        let mut scanner = Scanner::new();
        let mut out = Vec::new();
        let mut rest = input;
        while let Some((end, mark)) = scanner.scan(rest) {
            out.push(mark);
            rest = &rest[end..];
        }
        out
    }

    #[test]
    fn finds_the_four_marks_with_bel_and_st() {
        assert_eq!(marks(b"\x1b]133;A\x07"), [Mark::PromptStart]);
        assert_eq!(marks(b"\x1b]133;B\x1b\\"), [Mark::PromptEnd]);
        assert_eq!(marks(b"x\x1b]133;C\x07y"), [Mark::OutputStart]);
        assert_eq!(marks(b"\x1b]133;D\x07"), [Mark::Finished(None)]);
        assert_eq!(marks(b"\x1b]133;D;0\x07"), [Mark::Finished(Some(0))]);
        assert_eq!(marks(b"\x1b]133;D;127\x1b\\"), [Mark::Finished(Some(127))]);
    }

    #[test]
    fn several_marks_come_out_in_order_with_text_in_between() {
        let stream = b"$ \x1b]133;A\x07\x1b[32mprompt\x1b[0m\x1b]133;B\x07ls\r\n\x1b]133;C\x07file\r\n\x1b]133;D;2\x07";
        assert_eq!(
            marks(stream),
            [
                Mark::PromptStart,
                Mark::PromptEnd,
                Mark::OutputStart,
                Mark::Finished(Some(2))
            ]
        );
    }

    #[test]
    fn reports_where_the_sequence_ends() {
        let mut scanner = Scanner::new();
        let stream = b"ab\x1b]133;A\x07cd\x1b]133;B\x07";
        assert_eq!(scanner.scan(stream), Some((10, Mark::PromptStart)));
        assert_eq!(&stream[10..], b"cd\x1b]133;B\x07");
        assert_eq!(scanner.scan(&stream[10..]), Some((10, Mark::PromptEnd)));
        assert_eq!(scanner.scan(b"more"), None);
    }

    #[test]
    fn sequences_split_across_reads_are_found() {
        let stream: &[u8] = b"x\x1b]133;D;42\x1b\\y\x1b]133;A\x07";
        // Every possible split into two reads and into single bytes gives the same result.
        for split in 0..=stream.len() {
            let mut scanner = Scanner::new();
            let mut found = Vec::new();
            for piece in [&stream[..split], &stream[split..]] {
                let mut rest = piece;
                while let Some((end, mark)) = scanner.scan(rest) {
                    found.push(mark);
                    rest = &rest[end..];
                }
            }
            assert_eq!(
                found,
                [Mark::Finished(Some(42)), Mark::PromptStart],
                "split at {split}"
            );
        }
        let mut scanner = Scanner::new();
        let mut found = Vec::new();
        for byte in stream {
            if let Some((_, mark)) = scanner.scan(std::slice::from_ref(byte)) {
                found.push(mark);
            }
        }
        assert_eq!(found, [Mark::Finished(Some(42)), Mark::PromptStart]);
    }

    #[test]
    fn exit_codes_are_strict_and_clamped() {
        assert_eq!(marks(b"\x1b]133;D;255\x07"), [Mark::Finished(Some(255))]);
        assert_eq!(marks(b"\x1b]133;D;256\x07"), [Mark::Finished(Some(255))]);
        assert_eq!(
            marks(b"\x1b]133;D;99999999999999999999\x07"),
            [Mark::Finished(Some(255))]
        );
        assert_eq!(marks(b"\x1b]133;D;007\x07"), [Mark::Finished(Some(7))]);
        // Not digits: the sequence is ignored.
        for bad in [
            &b"D;-1"[..],
            b"D;+1",
            b"D;1x",
            b"D;0x10",
            b"D;abc",
            b"D;1.5",
            b"D; 1",
            b"D;=",
        ] {
            let mut stream = b"\x1b]133;".to_vec();
            stream.extend_from_slice(bad);
            stream.push(7);
            assert_eq!(marks(&stream), [], "{}", String::from_utf8_lossy(bad));
        }
        // Empty and option parameters: finished, exit code unknown.
        assert_eq!(marks(b"\x1b]133;D;\x07"), [Mark::Finished(None)]);
        assert_eq!(marks(b"\x1b]133;D;aid=5\x07"), [Mark::Finished(None)]);
        // Further parameters are ignored.
        assert_eq!(marks(b"\x1b]133;D;3;aid=5\x07"), [Mark::Finished(Some(3))]);
        assert_eq!(marks(b"\x1b]133;A;aid=5;cl=m\x07"), [Mark::PromptStart]);
        assert_eq!(marks(b"\x1b]133;C;ran=1\x07"), [Mark::OutputStart]);
    }

    #[test]
    fn garbage_and_other_sequences_are_ignored() {
        assert_eq!(marks(b""), []);
        assert_eq!(marks(b"plain text \x1b[31mred\x1b[0m\r\n"), []);
        // Other OSC numbers, other 133 kinds, no kind at all, lookalikes.
        for other in [
            &b"\x1b]0;title\x07"[..],
            b"\x1b]1330;A\x07",
            b"\x1b]13;A\x07",
            b"\x1b]133A\x07",
            b"\x1b]133;\x07",
            b"\x1b]133;E;ls -l\x07",
            b"\x1b]133;P;k=v\x07",
            b"\x1b]133;AB\x07",
            b"\x1b]133;a\x07",
            b"\x1b]133;D;0;\xff\x07",
            b"\x1b[133;A\x07",
            b"\x1b]\x1b]133\x07",
        ] {
            assert_eq!(marks(other), [], "{:?}", String::from_utf8_lossy(other));
        }
        // A sequence that is cut short by something else does not leave the scanner confused.
        assert_eq!(marks(b"\x1b]133;A\x1b[0m\x1b]133;B\x07"), [Mark::PromptEnd]);
        assert_eq!(marks(b"\x1b]133;\x01\x1b]133;C\x07"), [Mark::OutputStart]);
        assert_eq!(
            marks(b"\x1b]133;D;1\r\n\x1b]133;D;2\x07"),
            [Mark::Finished(Some(2))]
        );
        assert_eq!(marks(b"\x1b\x1b]133;A\x07"), [Mark::PromptStart]);
    }

    #[test]
    fn oversized_bodies_are_ignored_and_the_scanner_recovers() {
        let mut long = b"\x1b]133;D;aid=".to_vec();
        long.extend(std::iter::repeat_n(b'x', MAX_BODY * 4));
        long.push(7);
        long.extend_from_slice(b"\x1b]133;B\x07");
        assert_eq!(marks(&long), [Mark::PromptEnd]);
        // A sequence that never ends does not grow anything and later marks still work.
        let mut endless = b"\x1b]133;A".to_vec();
        endless.extend(std::iter::repeat_n(b'1', 100_000));
        let mut scanner = Scanner::new();
        assert_eq!(scanner.scan(&endless), None);
        assert!(scanner.body.len() <= MAX_BODY);
        assert_eq!(
            scanner.scan(b"\r\n\x1b]133;C\x07"),
            Some((10, Mark::OutputStart))
        );
    }

    #[test]
    fn the_longest_allowed_body_still_parses() {
        let mut stream = b"\x1b]133;D;5;aid=".to_vec();
        stream.extend(std::iter::repeat_n(b'x', MAX_BODY - "D;5;aid=".len()));
        stream.push(7);
        assert_eq!(marks(&stream), [Mark::Finished(Some(5))]);
    }

    #[test]
    fn synchronized_updates_are_followed() {
        let mut scanner = Scanner::new();
        assert!(!scanner.in_sync());
        assert_eq!(scanner.scan(b"a\x1b[?2026hb"), None);
        assert!(scanner.in_sync());
        assert!(scanner.take_sync_begun());
        assert!(!scanner.take_sync_begun());
        // A mark inside is still found (the tap decides); the scan stops right after it.
        assert_eq!(
            scanner.scan(b"\x1b]133;A\x07\x1b[?2026l"),
            Some((8, Mark::PromptStart))
        );
        assert!(scanner.in_sync());
        assert_eq!(scanner.scan(b"\x1b[?2026l"), None);
        assert!(!scanner.in_sync());
        // An ESC that cuts a mark's body short may begin the update.
        assert_eq!(scanner.scan(b"\x1b]133;A\x1b[?2026h"), None);
        assert!(scanner.in_sync());
        // The terminal's timeout ends it too.
        scanner.end_sync();
        assert!(!scanner.in_sync());
        // Only the exact forms count.
        for other in [
            &b"\x1b[?2026;1h"[..],
            b"\x1b[2026h",
            b"\x1b[?20261h",
            b"\x1b[?202h",
            b"\x1b]?2026h",
        ] {
            let mut scanner = Scanner::new();
            assert_eq!(scanner.scan(other), None);
            assert!(!scanner.in_sync(), "{:?}", String::from_utf8_lossy(other));
        }
        // Split anywhere.
        let stream: &[u8] = b"\x1b[?2026h";
        for split in 0..=stream.len() {
            let mut scanner = Scanner::new();
            assert_eq!(scanner.scan(&stream[..split]), None);
            assert_eq!(scanner.scan(&stream[split..]), None);
            assert!(scanner.in_sync(), "split at {split}");
        }
    }

    /// Inputs of the fuzz target `terminal` (see `fuzz/README.md`) stay here as raw bytes once
    /// a problem they showed is fixed, without the target's three set-up bytes. The first
    /// entries are hand-written ones of the same kind: cut-off, nested and oversized sequences.
    const FUZZ_INPUTS: &[&[u8]] = &[
        b"\x1b]133;D;99999999999999999999999999\x07",
        b"\x1b]133;\x1b\x1b]133;A\x1b\\",
        b"\x1b]\x1b]133;B\x07\x1b]133;D;=1\x07\x1b]133",
    ];

    #[test]
    fn fuzz_inputs_scan_the_same_in_any_two_pieces() {
        for input in FUZZ_INPUTS {
            let whole = marks(input);
            for cut in 0..=input.len() {
                let mut scanner = Scanner::new();
                let mut found = Vec::new();
                for piece in [&input[..cut], &input[cut..]] {
                    let mut rest = piece;
                    while let Some((end, mark)) = scanner.scan(rest) {
                        assert!(
                            (1..=rest.len()).contains(&end),
                            "offset {end} outside the piece"
                        );
                        found.push(mark);
                        rest = &rest[end..];
                    }
                }
                assert_eq!(found, whole, "cut at {cut} of {input:?}");
            }
        }
    }
}
