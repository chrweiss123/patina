// SPDX-License-Identifier: GPL-3.0-or-later
//! A limit on the keyboard-mode stack of the kitty keyboard protocol, kept by the PTY reader
//! (see `tap.rs`) in front of the terminal core.
//!
//! A program that uses the protocol pushes its keyboard flags (`CSI > flags u`) and pops them
//! again when it ends (`CSI < n u`); the core keeps one stack for the main screen and one for
//! the alternate screen. The core's own limit is broken: when a stack reaches 4096 entries it
//! trims the stack of window titles instead, and with no title saved that panics in the
//! event-loop thread, which ends the pane. Any program (or `cat` of a file, or a remote host)
//! could do that with 4096 pushes.
//!
//! So the reader follows the depth of both stacks with this guard and stops a push that would
//! go past [`MAX_DEPTH`]: the bytes handed out end right after that push, and the next read
//! begins with a pop of one mode ([`POP`]). The push is undone at once, the stack stays as it
//! was (the protocol would evict the oldest entry instead; the core cannot do that).
//!
//! The guard only has to be on the safe side: its depth is never below the core's. It follows
//! the core's parser (vte) where that matters: an escape sequence starts with ESC from any
//! state, CAN and SUB abort one, other C0 controls inside it are carried out without ending it,
//! bytes from 0x80 on never end it, and strings (OSC, DCS, APC …) end with ESC, CAN or SUB like
//! the ground state. Then:
//! * every CSI with the private marker `>` and the final byte `u` counts as a push (even forms
//!   the core ignores: counting too many is safe);
//! * only the plain `CSI < digits u` counts as a pop (anything odder is not counted);
//! * only `CSI ? … 1049 h/l` switches the screen (the core keeps the stacks per screen and
//!   swaps them only for mode 1049). An odd form that mentions 1049 leaves the screen unknown:
//!   pushes then count on both screens and pops on none, until the next reset;
//! * a reset (RIS, `ESC c`) empties both stacks and returns to the main screen.
//!
//! A CSI without the markers `<`, `>` or `?` (colours, cursor moves: most of what programs
//! write) can be none of these, so the guard skips it to its end without looking at it.

/// Most keyboard modes a program may push on one screen: far more than nested programs need
/// (one each), far below the core's broken limit.
pub const MAX_DEPTH: u16 = 256;

/// What the reader hands out right after a push over the limit: a pop of one mode.
pub const POP: &[u8] = b"\x1b[<u";

/// Parameters a `CSI ? … h/l` may have and still count as a plain one (the core's parser takes
/// up to 32).
const PLAIN_PARAMS: u8 = 16;

/// Where the guard is in the byte stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    /// Text, or inside a string: only ESC (and CAN/SUB, which change nothing here) matter.
    #[default]
    Ground,
    /// After ESC.
    Escape,
    /// After ESC and an intermediate byte (no reset, no CSI any more).
    EscIntermediate,
    /// Inside a CSI.
    Csi,
    /// Inside a CSI that cannot matter (no marker `<`, `>` or `?`): only its end counts.
    CsiSkip,
}

/// What the CSI being read looks like so far.
#[derive(Clone, Copy, Debug, Default)]
struct Csi {
    /// Bytes of the sequence seen so far (from 0x20 to 0x3F; capped).
    len: u8,
    /// The private marker right after `CSI` (`<`, `=`, `>` or `?`), or 0.
    marker: u8,
    /// Anything besides the marker, digits and `;` (sub-parameters, more markers,
    /// intermediates).
    odd: bool,
    /// Parameters so far (`;` plus one; capped).
    params: u8,
    /// The value of the current run of digits, saturating like the core's.
    value: u16,
    /// The current parameter has digits.
    digits: bool,
    /// The value of the first parameter.
    first: u16,
    /// Some run of digits was 1049.
    has_1049: bool,
}

impl Csi {
    /// A CSI that just began: one (empty) parameter so far.
    fn new() -> Self {
        Self {
            params: 1,
            ..Self::default()
        }
    }

    /// A run of digits ended.
    fn end_run(&mut self) {
        if self.digits {
            if self.value == 1049 {
                self.has_1049 = true;
            }
            if self.params == 1 {
                self.first = self.value;
            }
        }
        self.digits = false;
        self.value = 0;
    }

    /// Takes one byte from 0x20 to 0x3F.
    fn collect(&mut self, byte: u8) {
        let first = self.len == 0;
        self.len = self.len.saturating_add(1);
        match byte {
            b'0'..=b'9' => {
                self.digits = true;
                self.value = self
                    .value
                    .saturating_mul(10)
                    .saturating_add(u16::from(byte - b'0'));
            }
            b';' => {
                self.end_run();
                self.params = self.params.saturating_add(1);
            }
            0x3C..=0x3F if first => self.marker = byte,
            _ => {
                self.end_run();
                self.odd = true;
            }
        }
    }
}

/// Follows the depth of the core's keyboard-mode stacks in the bytes it is handed out (see the
/// module description).
#[derive(Clone, Debug)]
pub struct KeyboardStackGuard {
    /// Depth of the main screen's stack and the alternate screen's, never below the core's.
    depth: [u16; 2],
    /// The alternate screen is active.
    alt: bool,
    /// The active screen is not known (an odd form of mode 1049).
    uncertain: bool,
    state: State,
    csi: Csi,
}

impl Default for KeyboardStackGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyboardStackGuard {
    pub fn new() -> Self {
        Self {
            depth: [0, 0],
            alt: false,
            uncertain: false,
            state: State::Ground,
            csi: Csi::new(),
        }
    }

    /// The depths followed for the main and the alternate screen.
    #[cfg(any(test, fuzzing))]
    pub fn depth(&self) -> [u16; 2] {
        self.depth
    }

    /// Reads `bytes` up to the first push that would go past [`MAX_DEPTH`] on the active
    /// screen and returns the offset just after it: the bytes handed out end there and [`POP`]
    /// comes next (the guard counts it already). `None`: all of `bytes` was read, no such push.
    pub fn scan(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut at = 0;
        while at < bytes.len() {
            match self.state {
                State::Ground => match memchr::memchr(0x1B, &bytes[at..]) {
                    Some(esc) => {
                        at += esc + 1;
                        self.state = State::Escape;
                        continue;
                    }
                    None => return None,
                },
                // The end of the sequence (a final byte), or CAN, SUB or ESC; nothing else
                // ends it (see `step`).
                State::CsiSkip => {
                    match bytes[at..]
                        .iter()
                        .position(|&byte| matches!(byte, 0x18 | 0x1A | 0x1B | 0x40..=0x7E))
                    {
                        Some(end) => {
                            let byte = bytes[at + end];
                            at += end + 1;
                            self.state = if byte == 0x1B {
                                State::Escape
                            } else {
                                State::Ground
                            };
                            continue;
                        }
                        None => return None,
                    }
                }
                _ => {}
            }
            let byte = bytes[at];
            at += 1;
            if self.step(byte) {
                return Some(at);
            }
        }
        None
    }

    /// One byte outside the ground state; `true` for a push over the limit.
    fn step(&mut self, byte: u8) -> bool {
        match byte {
            0x18 | 0x1A => {
                self.state = State::Ground;
                return false;
            }
            0x1B => {
                self.state = State::Escape;
                return false;
            }
            _ => {}
        }
        match self.state {
            State::Ground | State::CsiSkip => {}
            State::Escape => match byte {
                0x20..=0x2F => self.state = State::EscIntermediate,
                b'[' => {
                    self.csi = Csi::new();
                    self.state = State::Csi;
                }
                b'c' => {
                    self.reset();
                    self.state = State::Ground;
                }
                // Other finals; the strings (`]`, `P`, `X`, `^`, `_`) behave like the ground.
                0x30..=0x7E => self.state = State::Ground,
                // C0 controls are carried out, DEL and bytes from 0x80 on ignored.
                _ => {}
            },
            State::EscIntermediate => {
                if (0x30..=0x7E).contains(&byte) {
                    self.state = State::Ground;
                }
            }
            State::Csi => match byte {
                // No marker: nothing `dispatch` acts on, so the rest is skipped.
                0x20..=0x3F if self.csi.len == 0 && !matches!(byte, b'<' | b'>' | b'?') => {
                    self.state = State::CsiSkip;
                }
                0x20..=0x3F => self.csi.collect(byte),
                0x40..=0x7E => {
                    self.state = State::Ground;
                    self.csi.end_run();
                    return self.dispatch(byte);
                }
                _ => {}
            },
        }
        false
    }

    /// A CSI ended with `last`; `true` for a push over the limit.
    fn dispatch(&mut self, last: u8) -> bool {
        let csi = self.csi;
        match (csi.marker, last) {
            (b'>', b'u') => return self.push(),
            (b'<', b'u') if !csi.odd && csi.params == 1 => {
                if !self.uncertain {
                    let count = csi.first.max(1);
                    let depth = &mut self.depth[usize::from(self.alt)];
                    *depth = depth.saturating_sub(count);
                }
            }
            (b'?', b'h' | b'l') if csi.has_1049 => {
                if csi.odd || csi.params > PLAIN_PARAMS {
                    self.uncertain = true;
                } else {
                    self.alt = last == b'h';
                }
            }
            _ => {}
        }
        false
    }

    /// A push; `true` if it would go past the limit (then it is undone by [`POP`] and the
    /// depth stays).
    fn push(&mut self) -> bool {
        if self.uncertain {
            if self.depth.iter().any(|&depth| depth >= MAX_DEPTH) {
                return true;
            }
            for depth in &mut self.depth {
                *depth += 1;
            }
            return false;
        }
        let depth = &mut self.depth[usize::from(self.alt)];
        if *depth >= MAX_DEPTH {
            return true;
        }
        *depth += 1;
        false
    }

    /// RIS: both stacks empty, the main screen.
    fn reset(&mut self) {
        self.depth = [0, 0];
        self.alt = false;
        self.uncertain = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::vte::{Params, Parser, Perform};

    /// The pushes needed to reach the limit on one screen.
    fn pushes(count: usize) -> Vec<u8> {
        b"\x1b[>1u".repeat(count)
    }

    #[test]
    fn pushes_up_to_the_limit_pass_and_the_next_one_is_cut() {
        let mut guard = KeyboardStackGuard::new();
        assert_eq!(guard.scan(&pushes(usize::from(MAX_DEPTH))), None);
        assert_eq!(guard.depth(), [MAX_DEPTH, 0]);
        let stream = b"ab\x1b[>5uzz";
        assert_eq!(guard.scan(stream), Some(7));
        // The depth stays: the pop that follows undoes the push.
        assert_eq!(guard.depth(), [MAX_DEPTH, 0]);
        // The rest is read on from where the cut was.
        assert_eq!(guard.scan(b"zz"), None);
    }

    #[test]
    fn pops_lower_the_depth_with_the_core_s_defaults() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(&pushes(10));
        guard.scan(b"\x1b[<u");
        assert_eq!(guard.depth(), [9, 0]);
        guard.scan(b"\x1b[<0u");
        assert_eq!(guard.depth(), [8, 0], "0 pops one like no number");
        guard.scan(b"\x1b[<3u");
        assert_eq!(guard.depth(), [5, 0]);
        guard.scan(b"\x1b[<99999u");
        assert_eq!(guard.depth(), [0, 0], "saturates");
        guard.scan(b"\x1b[<u");
        assert_eq!(guard.depth(), [0, 0], "never below zero");
    }

    #[test]
    fn odd_pops_are_not_counted_and_odd_pushes_are() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(&pushes(5));
        for odd in [
            &b"\x1b[<1;2u"[..],
            b"\x1b[<1:2u",
            b"\x1b[<<u",
            b"\x1b[< u",
            b"\x1b[1<u",
        ] {
            guard.scan(odd);
            assert_eq!(guard.depth(), [5, 0], "{odd:?}");
        }
        for odd in [&b"\x1b[>1;2u"[..], b"\x1b[>1:2u", b"\x1b[>>u", b"\x1b[> u"] {
            guard.scan(odd);
        }
        assert_eq!(guard.depth(), [9, 0]);
        // Not pushes at all.
        for other in [
            &b"\x1b[u"[..],
            b"\x1b[=5u",
            b"\x1b[?u",
            b"\x1b[1>u",
            b"\x1b[>1t",
        ] {
            guard.scan(other);
        }
        assert_eq!(guard.depth(), [9, 0]);
    }

    #[test]
    fn the_screens_have_separate_stacks() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(&pushes(3));
        guard.scan(b"\x1b[?1049h");
        guard.scan(&pushes(2));
        assert_eq!(guard.depth(), [3, 2]);
        guard.scan(b"\x1b[<u\x1b[?1049l\x1b[<u");
        assert_eq!(guard.depth(), [2, 1]);
        // 1049 among other modes, with leading zeros.
        guard.scan(b"\x1b[?1;25;01049h\x1b[>1u");
        assert_eq!(guard.depth(), [2, 2]);
        // Other alternate-screen modes do not switch in the core.
        guard.scan(b"\x1b[?1049l\x1b[?47h\x1b[?1047h\x1b[>1u");
        assert_eq!(guard.depth(), [3, 2]);
    }

    #[test]
    fn each_screen_has_its_own_limit() {
        let mut guard = KeyboardStackGuard::new();
        let full = pushes(usize::from(MAX_DEPTH));
        assert_eq!(guard.scan(&full), None);
        guard.scan(b"\x1b[?1049h");
        assert_eq!(guard.scan(&full), None);
        assert_eq!(guard.depth(), [MAX_DEPTH, MAX_DEPTH]);
        assert_eq!(guard.scan(b"\x1b[>1u"), Some(5));
    }

    #[test]
    fn an_odd_screen_switch_makes_pushes_count_on_both_screens_until_a_reset() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(&pushes(4));
        guard.scan(b"\x1b[?1049:2h");
        guard.scan(&pushes(2));
        assert_eq!(guard.depth(), [6, 2]);
        // Pops count on neither, switches change nothing.
        guard.scan(b"\x1b[<u\x1b[?1049l\x1b[<5u");
        assert_eq!(guard.depth(), [6, 2]);
        guard.scan(b"\x1bc");
        assert_eq!(guard.depth(), [0, 0]);
        guard.scan(b"\x1b[>1u\x1b[<u");
        assert_eq!(guard.depth(), [0, 0], "certain again");
        // Too many parameters or an intermediate are odd too.
        let many = format!("\x1b[?{}1049h", "1;".repeat(20));
        guard.scan(many.as_bytes());
        guard.scan(b"\x1b[>1u");
        assert_eq!(guard.depth(), [1, 1]);
        guard.scan(b"\x1bc\x1b[?1049$h\x1b[>1u");
        assert_eq!(guard.depth(), [1, 1]);
    }

    #[test]
    fn a_reset_empties_both_stacks_and_returns_to_the_main_screen() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(b"\x1b[>1u\x1b[?1049h\x1b[>1u");
        guard.scan(b"\x1b\x05c");
        assert_eq!(guard.depth(), [0, 0], "controls inside are carried out");
        guard.scan(b"\x1b[>1u");
        assert_eq!(guard.depth(), [1, 0]);
        // Not a reset: with an intermediate, or as part of a CSI.
        guard.scan(b"\x1b c\x1b[c\x1b[>c");
        assert_eq!(guard.depth(), [1, 0]);
    }

    #[test]
    fn controls_inside_a_sequence_do_not_end_it_but_can_sub_and_esc_do() {
        let mut guard = KeyboardStackGuard::new();
        guard.scan(b"\x1b[\x05>\x7f1\xc3u");
        assert_eq!(
            guard.depth(),
            [1, 0],
            "C0, DEL and high bytes are passed over"
        );
        guard.scan(b"\x1b[>\x181u\x1b[>\x1a1u");
        assert_eq!(guard.depth(), [1, 0], "CAN and SUB abort");
        guard.scan(b"\x1b[>1\x1b[>1u");
        assert_eq!(guard.depth(), [2, 0], "ESC starts over");
        // Strings end with ESC: a push right after one counts.
        guard.scan(b"\x1b]0;title\x1b[>1u\x1bP1$q\x1b[>1u\x1b_Gx\x1b[>1u");
        assert_eq!(guard.depth(), [5, 0]);
    }

    #[test]
    fn sequences_without_a_marker_are_skipped_to_their_end() {
        let mut guard = KeyboardStackGuard::new();
        // Colours and cursor moves around pushes, as a program writes them.
        guard.scan(b"\x1b[0;31mred\x1b[m\x1b[>1u\x1b[12;40H\x1b[2J\x1b[>1u\x1b[38:2:1:2:3m");
        assert_eq!(guard.depth(), [2, 0]);
        // C0, DEL and high bytes inside do not end it; a final byte does.
        guard.scan(b"\x1b[1\x05;\x7f\xc3>u\x1b[>1u");
        assert_eq!(guard.depth(), [3, 0], "the `>` inside was no marker");
        // ESC starts a new sequence, CAN and SUB abort it.
        guard.scan(b"\x1b[0;3\x1b[>1u");
        assert_eq!(guard.depth(), [4, 0]);
        guard.scan(b"\x1b[12\x18>1u\x1b[3\x1a>1u");
        assert_eq!(guard.depth(), [4, 0], "text after the abort");
        // `=` is a marker nothing acts on.
        guard.scan(b"\x1b[=5u\x1b[=1;1u");
        assert_eq!(guard.depth(), [4, 0]);
        // A skipped sequence split across reads.
        guard.scan(b"\x1b[38;5;");
        guard.scan(b"196");
        guard.scan(b"m\x1b[>1u");
        assert_eq!(guard.depth(), [5, 0]);
        assert_eq!(guard.state, State::Ground);
    }

    #[test]
    fn a_sequence_split_across_reads_is_followed() {
        let stream = [
            b"\x1b[0;1m".to_vec(),
            pushes(usize::from(MAX_DEPTH)),
            b"x\x1b[38;5;196my\x1b[>12u.".to_vec(),
        ]
        .concat();
        let whole = KeyboardStackGuard::new().scan(&stream);
        assert_eq!(whole, Some(stream.len() - 1));
        for split in 1..stream.len() {
            let mut guard = KeyboardStackGuard::new();
            let first = guard.scan(&stream[..split]);
            let found = match first {
                Some(at) => Some(at),
                None => guard.scan(&stream[split..]).map(|at| at + split),
            };
            assert_eq!(found, whole, "split at {split}");
        }
    }

    /// Follows the stacks like the core does, from the core's own parser.
    #[derive(Default)]
    struct Reference {
        depth: [u32; 2],
        alt: bool,
    }

    impl Perform for Reference {
        fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, c: char) {
            // As the core's handler: ignored sequences and more than two intermediates do nothing.
            if ignore || intermediates.len() > 2 {
                return;
            }
            let first = params.iter().next().map_or(0, |param| param[0]);
            match (c, intermediates) {
                ('u', [b'>']) => self.depth[usize::from(self.alt)] += 1,
                ('u', [b'<']) => {
                    let count = u32::from(if first == 0 { 1 } else { first });
                    let depth = &mut self.depth[usize::from(self.alt)];
                    *depth = depth.saturating_sub(count);
                }
                ('h' | 'l', [b'?']) => {
                    if params.iter().any(|param| param[0] == 1049) {
                        self.alt = c == 'h';
                    }
                }
                _ => {}
            }
        }

        fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
            if byte == b'c' && intermediates.is_empty() {
                self.depth = [0, 0];
                self.alt = false;
            }
        }
    }

    /// A small deterministic generator (xorshift), so failures can be replayed.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// Pieces the random streams are made of: mostly pushes, so the limit is reached.
    const PIECES: &[&[u8]] = &[
        b"\x1b[>1u",
        b"\x1b[>1u",
        b"\x1b[>1u",
        b"\x1b[>31u",
        b"\x1b[>1u\x1b[>1u\x1b[>1u\x1b[>1u",
        b"\x1b[<u",
        b"\x1b[<3u",
        b"\x1b[<0u",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[?1;1049h",
        b"\x1b[?1049:1h",
        b"\x1b[0;31m",
        b"\x1b[38;5;",
        b"\x1b[12;40H",
        b"\x1bc",
        b"\x1b",
        b"\x1b[",
        b"[",
        b">",
        b"<",
        b"?",
        b"u",
        b"1049",
        b";",
        b":",
        b"h",
        b"l",
        b"c",
        b" ",
        b"\x05",
        b"\x18",
        b"\x1a",
        b"\x7f",
        b"\xc3\xa4",
        b"\xe2",
        b"\x1b]0;t",
        b"\x07",
        b"\x1bP",
        b"\x1b\\",
        b"text",
    ];

    #[test]
    fn the_guard_never_counts_less_than_the_core_and_keeps_it_within_the_limit() {
        for seed in 1..=60u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut guard = KeyboardStackGuard::new();
            let mut parser: Parser = Parser::new();
            let mut reference = Reference::default();
            for step in 0..4000 {
                let piece: Vec<u8> = if rng.below(10) == 0 {
                    (0..rng.below(6) + 1)
                        .map(|_| rng.next_u64() as u8)
                        .collect()
                } else {
                    PIECES[rng.below(PIECES.len())].to_vec()
                };
                // Byte by byte through both; the pop goes to the core right after a cut push.
                let mut rest = &piece[..];
                while !rest.is_empty() {
                    match guard.scan(rest) {
                        Some(at) => {
                            parser.advance(&mut reference, &rest[..at]);
                            parser.advance(&mut reference, POP);
                            rest = &rest[at..];
                        }
                        None => {
                            parser.advance(&mut reference, rest);
                            rest = &[];
                        }
                    }
                    for (guarded, core) in guard.depth.iter().zip(reference.depth) {
                        assert!(
                            u32::from(*guarded) >= core,
                            "seed {seed} step {step}: guard {:?} below core {:?}",
                            guard.depth,
                            reference.depth
                        );
                        assert!(core <= u32::from(MAX_DEPTH));
                    }
                    if !guard.uncertain {
                        assert_eq!(guard.alt, reference.alt, "seed {seed} step {step}");
                    }
                }
            }
        }
    }

    #[test]
    fn plain_use_is_followed_exactly() {
        // A shell, an editor in the alternate screen, back: the depths are the core's.
        let mut guard = KeyboardStackGuard::new();
        let stream = b"$ \x1b[>1u\x1b[=1;1u\x1b[?1049h\x1b[>11u\x1b[?u\x1b[<u\x1b[?1049l\x1b[<1u$ ";
        assert_eq!(guard.scan(stream), None);
        assert_eq!(guard.depth(), [0, 0]);
        assert!(!guard.uncertain);
    }
}
