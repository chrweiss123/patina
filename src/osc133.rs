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
//! The scanner also follows synchronized updates (DEC mode 2026) by the core's rules: outside an
//! update any private mode set (`CSI ? … h`) whose parameters include 2026 begins one; inside
//! one only the exact forms `CSI ? 2026 h` (extend) and `CSI ? 2026 l` (end) count. While one is
//! open, the core holds the bytes back, so the tap must not record a mark there (see `tap.rs`).
//!
//! It is the one scanner of the PTY tap: it also finds image commands (kitty graphics in
//! `ESC _ G … ESC \`, Sixel in `ESC P … q … ESC \`) and hands their bodies to the pane's
//! `graphics::Receiver`; a finished command is a cut like a mark ([`Found::Graphics`]). The
//! boundaries follow the terminal core's parser (vte), so both agree where a sequence ends.
//!
//! On the side it notes the progress programs report (`OSC 9 ; 4 ; …`, see `progress.rs`):
//! that is no cut, since it needs no position in the terminal; [`Scanner::take_progress`]
//! hands out the last one. Likewise the folder a shell reports (`OSC 7 ; file://host/path`, see
//! `osc7.rs`): [`Scanner::take_cwd`] hands out the last one.

/// Longest sequence body (after `ESC ] 133 ;`) that is looked at; longer ones are ignored.
pub const MAX_BODY: usize = 96;

/// Longest OSC string (bytes after `ESC ]`) the terminal gets; the reader drops the rest up to
/// its end (see `tap.rs`). The core's parser keeps every byte of an OSC string until it ends,
/// so a string that never ends would otherwise use memory without limit. Nothing the core does
/// with an OSC string needs more (titles, colours, links).
pub const MAX_OSC: usize = 16 * 1024;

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

/// What the scanner found: a mark, or a finished image command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Mark(Mark),
    Graphics(crate::graphics::Cut),
}

/// What has been seen of a sequence so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Outside of a sequence.
    Ground,
    /// After ESC.
    Esc,
    /// After `ESC ]`: this many bytes of the prefix of `kind` matched.
    Prefix { matched: u8, kind: Kind },
    /// Inside the body of an OSC 133 sequence.
    Body,
    /// After an ESC inside the body (a string terminator `ESC \` may follow).
    BodyEsc,
    /// Inside another OSC string: this many bytes of it so far (at most [`MAX_OSC`]; the
    /// bytes past it are dropped, see [`Scanner::dropped`]).
    Osc { len: usize },
    /// After `ESC [`: a control sequence (only synchronized updates matter).
    Csi(Csi),
    /// After `ESC _` (an APC string; `G` makes it a kitty graphics command).
    ApcFirst,
    /// Inside the body of a kitty graphics command.
    Apc,
    /// After an ESC inside it.
    ApcEsc,
    /// After `ESC P`: the parameters of a DCS string (`q` makes it Sixel).
    DcsParams,
    /// Inside the data of a Sixel image.
    Sixel,
    /// After an ESC inside it.
    SixelEsc,
}

/// Which OSC sequence is being read: the sequences the scanner looks at begin differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A mark (`133;`).
    Mark,
    /// A progress report (`9;4;`).
    Progress,
    /// A reported folder (`7;`).
    Cwd,
}

impl Kind {
    /// The bytes after `ESC ]` that make the sequence.
    fn prefix(self) -> &'static [u8] {
        match self {
            Kind::Mark => PREFIX,
            Kind::Progress => PROGRESS_PREFIX,
            Kind::Cwd => CWD_PREFIX,
        }
    }
}

/// The bytes after `ESC ]` that make a reported folder.
const CWD_PREFIX: &[u8; 2] = b"7;";

/// The bytes after `ESC ]` that make an OSC 133 sequence.
const PREFIX: &[u8; 4] = b"133;";

/// The bytes after `ESC ]` that make a progress report.
const PROGRESS_PREFIX: &[u8; 4] = b"9;4;";

/// The bytes after `ESC [` that make a synchronized update's begin (`h`) or end (`l`).
const SYNC_PREFIX: &[u8; 5] = b"?2026";

/// Control characters the core's parser carries out (or ignores, for DEL and bytes past
/// ASCII) without leaving the sequence it is in: everything below 0x20 except CAN, SUB and
/// ESC, plus 0x7f..=0xff.
const fn is_executed_or_ignored(byte: u8) -> bool {
    matches!(byte, 0x00..=0x17 | 0x19 | 0x1c..=0x1f | 0x7f..=0xff)
}

/// What the bytes of a control sequence so far say about a synchronized update, read the
/// way the core's parser (vte) reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Csi {
    /// Bytes of [`SYNC_PREFIX`] matched exactly, with nothing else (`None`: not exact).
    exact: Option<u8>,
    /// A byte other than a control character came after `ESC [`.
    started: bool,
    /// It is a private mode sequence (`?` first) that the core does not ignore.
    private: bool,
    /// The value being read, and whether it is the first of its parameter (not after `:`).
    value: u16,
    subparameter: bool,
    /// `;` and `:` so far (the core ignores a sequence with more than 32 values).
    separators: u8,
    /// The first value of a parameter was 2026.
    mode_2026: bool,
}

impl Csi {
    fn new() -> Self {
        Self {
            exact: Some(0),
            ..Self::default()
        }
    }

    /// Neither `CSI ? 2026` exactly nor a private mode sequence: whatever follows, the sequence
    /// can neither begin nor end a synchronized update, so only where it ends matters.
    fn is_plain(&self) -> bool {
        self.started && !self.private && self.exact.is_none()
    }

    fn end_value(&mut self) {
        if !self.subparameter && self.value == 2026 {
            self.mode_2026 = true;
        }
        self.value = 0;
    }

    /// The next byte of the sequence; `Err` with how it ended once it has.
    fn byte(mut self, byte: u8) -> Result<Self, CsiEnd> {
        let exact = self.exact.and_then(|matched| {
            (SYNC_PREFIX.get(usize::from(matched)) == Some(&byte)).then_some(matched + 1)
        });
        match byte {
            0x1b => return Err(CsiEnd::Esc),
            0x18 | 0x1a => return Err(CsiEnd::Cancelled),
            // Control characters are carried out without ending the sequence; DEL and bytes
            // past ASCII are ignored.
            _ if is_executed_or_ignored(byte) => {}
            b'0'..=b'9' => {
                self.value = self
                    .value
                    .saturating_mul(10)
                    .saturating_add(u16::from(byte - b'0'));
            }
            b';' | b':' => {
                self.end_value();
                self.subparameter = byte == b':';
                self.separators = self.separators.saturating_add(1);
            }
            b'<'..=b'?' if !self.started => self.private = byte == b'?',
            0x40..=0x7e => {
                self.end_value();
                return Err(CsiEnd::Final {
                    byte,
                    exact: self.exact == Some(SYNC_PREFIX.len() as u8),
                    begins: byte == b'h' && self.private && self.separators < 32 && self.mode_2026,
                });
            }
            // Intermediates, or a private marker after the start: not a plain private mode.
            _ => self.private = false,
        }
        if !is_executed_or_ignored(byte) {
            self.started = true;
        }
        self.exact = exact;
        Ok(self)
    }
}

/// How a control sequence ended.
enum CsiEnd {
    /// An ESC begins another escape.
    Esc,
    Cancelled,
    /// With its final byte: whether it was exactly `CSI ? 2026` and whether the core begins
    /// a synchronized update with it (outside of one).
    Final {
        byte: u8,
        exact: bool,
        begins: bool,
    },
}

/// Looks for OSC 133 sequences in a stream that arrives in arbitrary pieces.
#[derive(Debug)]
pub struct Scanner {
    state: State,
    body: Vec<u8>,
    /// Where image commands go (images are never accepted without a pane's settings).
    images: crate::graphics::Receiver,
    /// Inside a synchronized update, as far as the bytes scanned tell.
    sync: bool,
    /// A `CSI ? 2026 h` was scanned since `take_sync_begun` was last called.
    sync_begun: bool,
    /// What the body being read is.
    body_kind: Kind,
    /// The last progress report since `take_progress` was called.
    progress: Option<crate::progress::Update>,
    /// The last folder reported since `take_cwd` was called.
    cwd: Option<crate::osc7::Cwd>,
    /// The image command found by the last `scan_found` was a Sixel image ended by a bare
    /// ESC (not `ESC \`): its cut lies after that ESC, which already began the next escape
    /// sequence.
    cut_after_esc: bool,
    /// The bytes of the last `scan_found` the terminal must not get (see `dropped`).
    dropped: Vec<std::ops::Range<usize>>,
}

impl Default for Scanner {
    fn default() -> Self {
        Self {
            state: State::Ground,
            body: Vec::with_capacity(MAX_BODY),
            images: crate::graphics::Receiver::new(None),
            sync: false,
            sync_begun: false,
            body_kind: Kind::Mark,
            progress: None,
            cwd: None,
            cut_after_esc: false,
            dropped: Vec::new(),
        }
    }
}

impl Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// A scanner that also finds image commands for the pane `images` belongs to.
    pub fn with_images(images: crate::graphics::Shared) -> Self {
        Self {
            images: crate::graphics::Receiver::new(Some(images)),
            ..Self::default()
        }
    }

    #[cfg(any(test, fuzzing))]
    /// Bytes held for image commands in progress (for tests and measurements).
    pub fn pending_image_bytes(&self) -> usize {
        self.images.pending_bytes()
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

    /// The longest body of the sequence being read.
    fn body_limit(&self) -> usize {
        match self.body_kind {
            Kind::Mark => MAX_BODY,
            Kind::Progress => crate::progress::MAX_BODY,
            Kind::Cwd => crate::osc7::MAX_BODY,
        }
    }

    /// Whether the image command found by the last [`Scanner::scan_found`] ends with a bare
    /// ESC that begins the next escape sequence (a Sixel image without `ESC \`). Nothing may
    /// be inserted at such a cut: the core's parser is inside that escape sequence there.
    pub fn cut_after_esc(&self) -> bool {
        self.cut_after_esc
    }

    /// The ranges of the bytes given to the last [`Scanner::scan_found`] (before its cut) that
    /// must not reach the terminal: the part of an OSC string past [`MAX_OSC`]. The reader
    /// leaves them out (see `tap.rs`); the core then ends the string at its terminator as usual.
    pub fn dropped(&self) -> &[std::ops::Range<usize>] {
        &self.dropped
    }

    /// The last progress report scanned since the last call (see `progress.rs`).
    pub fn take_progress(&mut self) -> Option<crate::progress::Update> {
        self.progress.take()
    }

    /// The last folder a shell reported since the last call (see `osc7.rs`).
    pub fn take_cwd(&mut self) -> Option<crate::osc7::Cwd> {
        self.cwd.take()
    }

    /// The body of a sequence has ended: the mark it is, if any. A progress report or a
    /// folder is noted on the side.
    fn end_body(&mut self) -> Option<Mark> {
        match self.body_kind {
            Kind::Mark => parse(&self.body),
            Kind::Progress => {
                if let Some(update) = crate::progress::parse(&self.body) {
                    self.progress = Some(update);
                }
                None
            }
            Kind::Cwd => {
                if let Some(cwd) = crate::osc7::parse(&self.body) {
                    self.cwd = Some(cwd);
                }
                None
            }
        }
    }

    /// Scans `bytes` (the next piece of the stream) up to the end of the first
    /// valid mark. Returns the offset just after its terminator and the mark;
    /// the rest of `bytes` has not been looked at, call again with it. `None`:
    /// no complete mark in `bytes` (an unfinished sequence is remembered).
    /// Image commands are passed over (a scanner made by `new` never finds any).
    #[cfg(test)]
    pub fn scan(&mut self, bytes: &[u8]) -> Option<(usize, Mark)> {
        let mut offset = 0;
        loop {
            let (end, found) = self.scan_found(&bytes[offset..])?;
            offset += end;
            if let Found::Mark(mark) = found {
                return Some((offset, mark));
            }
        }
    }

    /// Like `scan`, for marks and finished image commands.
    pub fn scan_found(&mut self, bytes: &[u8]) -> Option<(usize, Found)> {
        self.cut_after_esc = false;
        self.dropped.clear();
        let mut i = 0;
        while i < bytes.len() {
            match self.state {
                State::Ground => {
                    // The common case: skip to the next ESC.
                    i += memchr::memchr(0x1b, &bytes[i..])? + 1;
                    self.state = State::Esc;
                    continue;
                }
                State::Apc => {
                    let rest = &bytes[i..];
                    let end = memchr::memchr3(0x1b, 0x18, 0x1a, rest).unwrap_or(rest.len());
                    self.images.apc_data(&rest[..end]);
                    i += end;
                    let &byte = bytes.get(i)?;
                    i += 1;
                    if byte == 0x1b {
                        self.state = State::ApcEsc;
                    } else {
                        // CAN or SUB: the command is cancelled.
                        self.images.apc_abort();
                        self.state = State::Ground;
                    }
                    continue;
                }
                State::Sixel => {
                    let rest = &bytes[i..];
                    let end = rest
                        .iter()
                        .position(|&b| matches!(b, 0x18 | 0x1a | 0x1b | 0x9c))
                        .unwrap_or(rest.len());
                    self.images.sixel_data(&rest[..end]);
                    i += end;
                    let &byte = bytes.get(i)?;
                    i += 1;
                    match byte {
                        0x1b => self.state = State::SixelEsc,
                        0x9c => {
                            self.state = State::Ground;
                            if let Some(cut) = self.images.sixel_end() {
                                return Some((i, Found::Graphics(cut)));
                            }
                        }
                        _ => {
                            self.images.sixel_abort();
                            self.state = State::Ground;
                        }
                    }
                    continue;
                }
                State::Csi(csi) if csi.is_plain() => {
                    // Most control sequences (colours, cursor moves) only need their end: the
                    // final byte, or an ESC, CAN or SUB (what `Csi::byte` would do byte by byte).
                    let rest = &bytes[i..];
                    let end = rest
                        .iter()
                        .position(|&b| matches!(b, 0x18 | 0x1a | 0x1b | 0x40..=0x7e))?;
                    i += end + 1;
                    self.state = if rest[end] == 0x1b {
                        State::Esc
                    } else {
                        State::Ground
                    };
                    continue;
                }
                State::Osc { len } => {
                    // The core ends an OSC string at BEL, CAN, SUB or ESC; everything else is
                    // kept (or ignored), up to the limit.
                    let rest = &bytes[i..];
                    let end = rest
                        .iter()
                        .position(|&b| matches!(b, 0x07 | 0x18 | 0x1a | 0x1b))
                        .unwrap_or(rest.len());
                    let kept = end.min(MAX_OSC.saturating_sub(len));
                    if kept < end {
                        self.dropped.push(i + kept..i + end);
                    }
                    i += end;
                    let Some(&byte) = bytes.get(i) else {
                        self.state = State::Osc { len: len + kept };
                        return None;
                    };
                    i += 1;
                    self.state = if byte == 0x1b {
                        State::Esc
                    } else {
                        State::Ground
                    };
                    continue;
                }
                _ => {}
            }
            let byte = bytes[i];
            i += 1;
            match self.state {
                State::Ground | State::Apc | State::Sixel | State::Osc { .. } => {
                    unreachable!("handled above")
                }
                State::Esc => {
                    self.state = match byte {
                        b']' => State::Prefix {
                            matched: 0,
                            kind: Kind::Mark,
                        },
                        b'[' => State::Csi(Csi::new()),
                        b'_' => State::ApcFirst,
                        b'P' => State::DcsParams,
                        // The core's parser stays in the escape for these (and executes the
                        // control characters).
                        0x1b => State::Esc,
                        _ if is_executed_or_ignored(byte) => State::Esc,
                        _ => State::Ground,
                    }
                }
                State::ApcFirst => {
                    self.state = match byte {
                        b'G' if self.images.apc_start() => State::Apc,
                        0x1b => State::Esc,
                        // Any other APC string is skipped by the core up to the next ESC.
                        _ => State::Ground,
                    }
                }
                State::ApcEsc => {
                    if byte == b'\\' {
                        self.state = State::Ground;
                        if let Some(cut) = self.images.apc_end() {
                            return Some((i, Found::Graphics(cut)));
                        }
                    } else {
                        // No string terminator: the core takes it as a new escape sequence.
                        self.images.apc_abort();
                        self.state = State::Esc;
                        i -= 1;
                    }
                }
                State::DcsParams => {
                    self.state = match byte {
                        b'0'..=b'9' | b';' => State::DcsParams,
                        b'q' if self.images.sixel_start() => State::Sixel,
                        // Ignored by the core's parser here.
                        _ if is_executed_or_ignored(byte) => State::DcsParams,
                        0x1b => State::Esc,
                        // Another DCS string (with intermediates, such as DECRQSS and
                        // XTGETTCAP), or Sixel while images are off: skipped up to the next ESC.
                        _ => State::Ground,
                    }
                }
                State::SixelEsc => {
                    // The core ends the string at the ESC whatever follows.
                    let cut = self.images.sixel_end();
                    if byte == b'\\' {
                        self.state = State::Ground;
                    } else {
                        self.state = State::Esc;
                        i -= 1;
                        self.cut_after_esc = cut.is_some();
                    }
                    if let Some(cut) = cut {
                        return Some((i, Found::Graphics(cut)));
                    }
                }
                State::Csi(csi) => {
                    self.state = match csi.byte(byte) {
                        Ok(csi) => State::Csi(csi),
                        Err(CsiEnd::Esc) => State::Esc,
                        Err(CsiEnd::Cancelled) => State::Ground,
                        Err(CsiEnd::Final {
                            byte,
                            exact,
                            begins,
                        }) => {
                            if self.sync {
                                // Inside an update the core acts on the exact forms only.
                                match byte {
                                    b'h' if exact => self.sync_begun = true,
                                    b'l' if exact => self.sync = false,
                                    _ => {}
                                }
                            } else if begins {
                                self.sync = true;
                                self.sync_begun = true;
                            }
                            State::Ground
                        }
                    }
                }
                State::Prefix { matched, kind } => {
                    let pattern = kind.prefix();
                    self.state = if byte == pattern[usize::from(matched)] {
                        if usize::from(matched) + 1 == pattern.len() {
                            self.body.clear();
                            self.body_kind = kind;
                            State::Body
                        } else {
                            State::Prefix {
                                matched: matched + 1,
                                kind,
                            }
                        }
                    } else if kind == Kind::Mark && matched == 0 && byte == PROGRESS_PREFIX[0] {
                        State::Prefix {
                            matched: 1,
                            kind: Kind::Progress,
                        }
                    } else if kind == Kind::Mark && matched == 0 && byte == CWD_PREFIX[0] {
                        State::Prefix {
                            matched: 1,
                            kind: Kind::Cwd,
                        }
                    } else {
                        other_osc(byte, usize::from(matched) + 1)
                    }
                }
                State::Body => match byte {
                    0x07 => {
                        self.state = State::Ground;
                        if let Some(mark) = self.end_body() {
                            return Some((i, Found::Mark(mark)));
                        }
                    }
                    0x1b => self.state = State::BodyEsc,
                    // Printable ASCII only; anything else (or too much) is no mark.
                    0x20..=0x7e if self.body.len() < self.body_limit() => self.body.push(byte),
                    // A folder may come as UTF-8 that is not percent-encoded; `osc7::parse`
                    // checks it (the core keeps these bytes in the string as well).
                    0x80..=0xff
                        if self.body_kind == Kind::Cwd && self.body.len() < self.body_limit() =>
                    {
                        self.body.push(byte)
                    }
                    _ => {
                        let len = self.body_kind.prefix().len() + self.body.len() + 1;
                        self.state = other_osc(byte, len);
                    }
                },
                State::BodyEsc => {
                    if byte == b'\\' {
                        self.state = State::Ground;
                        if let Some(mark) = self.end_body() {
                            return Some((i, Found::Mark(mark)));
                        }
                    } else {
                        // An ESC that ends the body starts the next escape sequence.
                        self.state = State::Esc;
                        i -= 1;
                    }
                }
            }
        }
        None
    }
}

/// The state after `byte` in an OSC string that is no mark or progress report, with `len`
/// bytes of the string so far (`byte` included): its end, or the rest of it.
fn other_osc(byte: u8, len: usize) -> State {
    match byte {
        0x1b => State::Esc,
        0x07 | 0x18 | 0x1a => State::Ground,
        _ => State::Osc { len },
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

    /// Marks and the last progress report of `stream`, fed in two pieces split at `split`.
    fn marks_and_progress(
        stream: &[u8],
        split: usize,
    ) -> (Vec<Mark>, Option<crate::progress::Update>) {
        let mut scanner = Scanner::new();
        let (mut found, mut progress) = (Vec::new(), None);
        for piece in [&stream[..split], &stream[split..]] {
            let mut rest = piece;
            while let Some((end, mark)) = scanner.scan(rest) {
                found.push(mark);
                rest = &rest[end..];
                progress = scanner.take_progress().or(progress);
            }
            progress = scanner.take_progress().or(progress);
        }
        (found, progress)
    }

    #[test]
    fn progress_reports_are_noted_on_the_side_in_any_two_pieces() {
        use crate::progress::{State, Update};
        let stream: &[u8] = b"\x1b]133;C\x07x\x1b]9;4;1;42\x07y\x1b]133;D;0\x1b\\";
        for split in 0..=stream.len() {
            let (found, progress) = marks_and_progress(stream, split);
            assert_eq!(
                found,
                [Mark::OutputStart, Mark::Finished(Some(0))],
                "split {split}"
            );
            assert_eq!(
                progress,
                Some(Update::Set(State::Normal, Some(42))),
                "split {split}"
            );
        }
        // With ST, and the last one counts.
        let stream: &[u8] = b"\x1b]9;4;3\x1b\\\x1b]9;4;0\x07";
        for split in 0..=stream.len() {
            assert_eq!(marks_and_progress(stream, split).1, Some(Update::Clear));
        }
        // A notification (`OSC 9 ; text`), other OSC 9 kinds and oversized bodies are no
        // progress; marks after them are still found.
        for other in [
            &b"\x1b]9;hello\x07"[..],
            b"\x1b]9;4\x07",
            b"\x1b]9;5;1\x07",
            b"\x1b]9;4;1;50;1;1;1;1;1;1;1;1\x07",
            b"\x1b]9;4;1;\xe2\x80\x8b\x07",
        ] {
            let mut stream = other.to_vec();
            stream.extend_from_slice(b"\x1b]133;A\x07");
            let (found, progress) = marks_and_progress(&stream, 0);
            assert_eq!(found, [Mark::PromptStart], "{other:?}");
            assert_eq!(progress, None, "{other:?}");
        }
        // `9` does not start a mark (`ESC ] 1 9 …` is no progress either).
        assert_eq!(marks(b"\x1b]19;4;1;5\x07\x1b]133;B\x07"), [Mark::PromptEnd]);
    }

    /// The marks of `stream` fed in two pieces, and the last folder reported.
    fn marks_and_cwd(stream: &[u8], split: usize) -> (Vec<Mark>, Option<crate::osc7::Cwd>) {
        let mut scanner = Scanner::new();
        let (mut found, mut cwd) = (Vec::new(), None);
        for piece in [&stream[..split], &stream[split..]] {
            let mut rest = piece;
            while let Some((end, mark)) = scanner.scan(rest) {
                found.push(mark);
                rest = &rest[end..];
                cwd = scanner.take_cwd().or(cwd);
            }
            cwd = scanner.take_cwd().or(cwd);
        }
        (found, cwd)
    }

    #[test]
    fn reported_folders_are_noted_on_the_side_in_any_two_pieces() {
        let at = |host: &str, path: &str| {
            Some(crate::osc7::Cwd {
                host: host.to_owned(),
                path: path.to_owned(),
            })
        };
        let stream: &[u8] =
            b"\x1b]133;A\x07\x1b]7;file://box/home/ann/My%20Files\x07$ \x1b]133;B\x07";
        for split in 0..=stream.len() {
            let (found, cwd) = marks_and_cwd(stream, split);
            assert_eq!(found, [Mark::PromptStart, Mark::PromptEnd], "split {split}");
            assert_eq!(cwd, at("box", "/home/ann/My Files"), "split {split}");
        }
        // With ST, raw UTF-8, and the last one counts.
        let stream = "\x1b]7;file:///tmp\x1b\\\x1b]7;file://box/tmp/ä\x07".as_bytes();
        for split in 0..=stream.len() {
            assert_eq!(marks_and_cwd(stream, split).1, at("box", "/tmp/ä"));
        }
        // Broken, hostile and oversized ones are ignored; marks after them are still found.
        let mut oversized = b"\x1b]7;file://box/".to_vec();
        oversized.resize(crate::osc7::MAX_BODY + 20, b'a');
        oversized.push(0x07);
        for other in [
            &b"\x1b]7;http://box/tmp\x07"[..],
            b"\x1b]7;file://box/a%1b[2J\x07",
            b"\x1b]7;file://box/a\x01b\x07",
            b"\x1b]7;file://box/a\x18",
            b"\x1b]77;file://box/tmp\x07",
            b"\x1b]7\x07",
            &oversized,
        ] {
            let mut stream = other.to_vec();
            stream.extend_from_slice(b"\x1b]133;A\x07");
            let (found, cwd) = marks_and_cwd(&stream, 0);
            assert_eq!(found, [Mark::PromptStart], "{other:?}");
            assert_eq!(cwd, None, "{other:?}");
        }
        // `7` does not start a mark, and a title (`OSC 0`) or `OSC 133` is no folder.
        assert_eq!(
            marks(b"\x1b]7;file:///x\x07\x1b]133;C\x07"),
            [Mark::OutputStart]
        );
        assert_eq!(marks_and_cwd(b"\x1b]0;file:///x\x07", 0).1, None);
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
    fn plain_control_sequences_are_skipped_to_their_end() {
        // Colours and cursor moves around marks and updates, split at every byte.
        let stream: &[u8] = b"\x1b[38;2;1;2;3mred\x1b[0m\x1b[12;40H\x1b]133;A\x07\x1b[1;3\x1b]133;B\x07\
            \x1b[3\x18]133;C\x07\x1b[4\xc3\xa4\n2m\x1b[?2026h\x1b[31m\x1b[?2026l\x1b[2026h\x1b[?25h";
        let expected = [Mark::PromptStart, Mark::PromptEnd];
        assert_eq!(marks(stream), expected);
        for cut in 0..=stream.len() {
            let mut scanner = Scanner::new();
            let mut found = Vec::new();
            let mut begun = false;
            for part in [&stream[..cut], &stream[cut..]] {
                let mut rest = part;
                while let Some((end, mark)) = scanner.scan(rest) {
                    found.push(mark);
                    rest = &rest[end..];
                }
                begun |= scanner.take_sync_begun();
            }
            assert_eq!(found, expected, "cut at {cut}");
            assert!(begun, "cut at {cut}: the update began");
            assert!(!scanner.in_sync(), "cut at {cut}: and ended");
        }
        // A plain sequence before the update's own: still found inside a chunk.
        let mut scanner = Scanner::new();
        assert_eq!(scanner.scan(b"\x1b[1m\x1b[?2026h\x1b[0m"), None);
        assert!(scanner.in_sync());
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
        // Outside an update, any private mode set with 2026 among its parameters begins one,
        // as in the core.
        for begins in [
            &b"\x1b[?2026;1h"[..],
            b"\x1b[?1;2026h",
            b"\x1b[?1;2026:5;7h",
            b"\x1b[?02026h",
            b"\x1b[?20\n26h",
            b"\x1b[?;2026h",
        ] {
            let mut scanner = Scanner::new();
            assert_eq!(scanner.scan(begins), None);
            assert!(scanner.in_sync(), "{:?}", String::from_utf8_lossy(begins));
            assert!(scanner.take_sync_begun());
        }
        for other in [
            &b"\x1b[2026h"[..],
            b"\x1b[?20261h",
            b"\x1b[?202h",
            b"\x1b]?2026h",
            b"\x1b[?1:2026h",
            b"\x1b[?1;2026l",
            b"\x1b[?2026$h",
            b"\x1b[?1?2026h",
            b"\x1b[>2026h",
            b"\x1b[?20\x1826h",
        ] {
            let mut scanner = Scanner::new();
            assert_eq!(scanner.scan(other), None);
            assert!(!scanner.in_sync(), "{:?}", String::from_utf8_lossy(other));
        }
        // More than 32 values: the core ignores the sequence.
        let mut many = b"\x1b[?2026".to_vec();
        many.extend(b";1".repeat(32));
        many.push(b'h');
        let mut scanner = Scanner::new();
        assert_eq!(scanner.scan(&many), None);
        assert!(!scanner.in_sync());
        // Inside an update only the exact forms extend or end it.
        let mut scanner = Scanner::new();
        scanner.scan(b"\x1b[?2026h");
        scanner.take_sync_begun();
        scanner.scan(b"\x1b[?1;2026h\x1b[?1;2026l");
        assert!(scanner.in_sync() && !scanner.take_sync_begun());
        scanner.scan(b"\x1b[?2026h");
        assert!(scanner.take_sync_begun());
        scanner.scan(b"\x1b[?2026l");
        assert!(!scanner.in_sync());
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
    fn an_osc_string_keeps_at_most_the_limit() {
        // `ESC ] 0 ;` and then more than the limit, a BEL and a mark.
        let mut stream = b"\x1b]0;".to_vec();
        stream.resize(stream.len() + MAX_OSC + 100, b'a');
        stream.extend_from_slice(b"\x07\x1b]133;A\x07");
        let bel = stream.len() - 9;
        assert_eq!(stream[bel], 0x07);
        // In one piece: the string (from index 2) keeps MAX_OSC bytes, up to its BEL.
        let mut scanner = Scanner::new();
        assert_eq!(
            scanner.scan_found(&stream),
            Some((stream.len(), Found::Mark(Mark::PromptStart)))
        );
        assert_eq!(scanner.dropped().len(), 1);
        assert_eq!(scanner.dropped()[0], 2 + MAX_OSC..bel);
        // In pieces of any size the same bytes are dropped.
        for size in [1, 7, 1000, MAX_OSC] {
            let mut scanner = Scanner::new();
            let mut dropped = Vec::new();
            let mut marks = Vec::new();
            for (index, piece) in stream.chunks(size).enumerate() {
                let mut offset = 0;
                loop {
                    let found = scanner.scan_found(&piece[offset..]);
                    let base = index * size + offset;
                    dropped.extend(
                        scanner
                            .dropped()
                            .iter()
                            .flat_map(|range| range.start + base..range.end + base),
                    );
                    let Some((end, found)) = found else { break };
                    marks.push(found);
                    offset += end;
                }
            }
            assert_eq!(
                dropped,
                (2 + MAX_OSC..bel).collect::<Vec<_>>(),
                "size {size}"
            );
            assert_eq!(marks, [Found::Mark(Mark::PromptStart)], "size {size}");
        }
        // Each string counts on its own, and a short one loses nothing; ESC, CAN and SUB end
        // a string like BEL.
        let ends: [&[u8]; 4] = [b"\x07", b"\x1b\\", b"\x18", b"\x1a"];
        for end in ends {
            let mut scanner = Scanner::new();
            let mut stream = b"\x1b]2;".to_vec();
            stream.resize(MAX_OSC + 2, b'b');
            stream.extend_from_slice(end);
            stream.extend_from_slice(b"\x1b]8;;https://example.org/\x1b\\");
            assert_eq!(scanner.scan_found(&stream), None);
            assert!(scanner.dropped().is_empty(), "{end:?}");
        }
    }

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
