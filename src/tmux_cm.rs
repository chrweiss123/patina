// SPDX-License-Identifier: GPL-3.0-or-later
//! tmux control mode (`tmux -C`): the protocol between Patina and a tmux server on a host.
//!
//! Pure code, no I/O: the incoming stream (`Parser`, notifications and the replies to our
//! commands), the reply lines Patina asks for (`parse_window_line`, `parse_pane_line`,
//! `version_ok`), the outgoing command lines (`Command::line`) and the bytes that put a
//! captured pane on a fresh terminal (`initial_screen`). The link that runs ssh and feeds
//! the panes is `tmux_link.rs`; the layout strings are `tmux_layout.rs`.
//!
//! The stream is untrusted (it comes from the host): lines, reply blocks and names are
//! bounded, unknown lines are ignored, and nothing read here ever goes back into a command.
//! Outgoing lines carry only fixed words, ids, numbers and hex digits.

use std::fmt::Write as _;

/// A longer line ends the link (`Event::Overflow`).
pub const MAX_LINE: usize = 1 << 20;
/// Reply lines kept per block; the rest is dropped (`truncated`).
pub const MAX_BLOCK_LINES: usize = 20_000;
/// Reply bytes kept per block; the rest is dropped (`truncated`).
pub const MAX_BLOCK_BYTES: usize = 8 << 20;
/// Characters kept of a window or session name.
pub const MAX_NAME_CHARS: usize = 256;
/// Typed bytes per `send-keys` line.
pub const KEYS_PER_COMMAND: usize = 256;
/// Lines of history fetched when a pane is attached.
pub const CAPTURE_LINES: u32 = 2000;
/// The oldest tmux the integration works with (`send-keys -H`, `refresh-client -C WxH` and
/// the reply flags).
pub const MIN_VERSION: (u32, u32) = (3, 2);

/// Something the tmux server told us.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Output of a pane (unescaped: the raw bytes the program wrote).
    Output {
        pane: u32,
        data: Vec<u8>,
    },
    /// A `%begin`…`%end`/`%error` block answering a command this client sent.
    Reply {
        ok: bool,
        lines: Vec<Vec<u8>>,
        truncated: bool,
    },
    /// The layout of a window changed (the full, unzoomed layout string).
    LayoutChange {
        window: u32,
        layout: String,
    },
    WindowAdd {
        window: u32,
    },
    WindowClose {
        window: u32,
    },
    WindowRenamed {
        window: u32,
        name: String,
    },
    SessionChanged {
        session: u32,
        name: String,
    },
    /// The control client is leaving (detached, the session ended, or an error).
    Exit {
        reason: Option<String>,
    },
    /// A line longer than `MAX_LINE`: the stream is dropped from here on.
    Overflow,
}

/// A reply block being read.
struct Block {
    /// The time, number and flags of its `%begin`: only an `%end`/`%error` with all three
    /// ends it (a captured line can look like the end of a block, but it cannot know the
    /// time the capture ran).
    guard: Vec<u8>,
    client: bool,
    lines: Vec<Vec<u8>>,
    bytes: usize,
    truncated: bool,
}

/// The incoming control-mode stream, fed in pieces of any size.
#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    block: Option<Block>,
    overflow: bool,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds bytes in any cutting; the events are the same however the stream is cut.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Event>) {
        let mut rest = bytes;
        while !rest.is_empty() && !self.overflow {
            let (piece, end) = match memchr::memchr(b'\n', rest) {
                Some(at) => (&rest[..at], Some(at)),
                None => (rest, None),
            };
            if self.line.len() + piece.len() > MAX_LINE {
                self.overflow = true;
                self.line = Vec::new();
                self.block = None;
                out.push(Event::Overflow);
                return;
            }
            self.line.extend_from_slice(piece);
            match end {
                Some(at) => {
                    let mut line = std::mem::take(&mut self.line);
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    self.line_done(line, out);
                    rest = &rest[at + 1..];
                }
                None => rest = &[],
            }
        }
    }

    fn line_done(&mut self, line: Vec<u8>, out: &mut Vec<Event>) {
        let end = self
            .block
            .as_ref()
            .and_then(|block| block_end(&line, &block.guard));
        if let Some(ok) = end {
            if let Some(block) = self.block.take().filter(|block| block.client) {
                out.push(Event::Reply {
                    ok,
                    lines: block.lines,
                    truncated: block.truncated,
                });
            }
            return;
        }
        if let Some(block) = self.block.as_mut() {
            if block.lines.len() < MAX_BLOCK_LINES && block.bytes + line.len() <= MAX_BLOCK_BYTES {
                block.bytes += line.len();
                block.lines.push(line);
            } else {
                block.truncated = true;
            }
            return;
        }
        if let Some(event) = self.notification(&line) {
            out.push(event);
        }
    }

    /// A line outside a block: starts a block or is a notification (else ignored).
    fn notification(&mut self, line: &[u8]) -> Option<Event> {
        let rest = line.strip_prefix(b"%")?;
        let (word, args) = split_word(rest);
        match word {
            b"begin" => {
                let fields: Vec<&[u8]> = args.split(|&b| b == b' ').collect();
                if fields.len() < 3 || !fields[..3].iter().all(|field| all_digits(field)) {
                    return None;
                }
                let flags = parse_number(fields[2]).unwrap_or(0);
                self.block = Some(Block {
                    guard: fields[..3].join(&b' '),
                    client: flags & 1 == 1,
                    lines: Vec::new(),
                    bytes: 0,
                    truncated: false,
                });
                None
            }
            b"output" => {
                let (pane, value) = split_word(args);
                Some(Event::Output {
                    pane: parse_id(pane, b'%')?,
                    data: unescape_output(value),
                })
            }
            b"extended-output" => {
                let (pane, rest) = split_word(args);
                let pane = parse_id(pane, b'%')?;
                let at = memchr::memmem::find(rest, b" : ")?;
                Some(Event::Output {
                    pane,
                    data: unescape_output(&rest[at + 3..]),
                })
            }
            b"layout-change" => {
                let (window, rest) = split_word(args);
                let window = parse_id(window, b'@')?;
                let (layout, _) = split_word(rest);
                let layout = std::str::from_utf8(layout).ok()?;
                if layout.is_empty() {
                    return None;
                }
                Some(Event::LayoutChange {
                    window,
                    layout: layout.to_string(),
                })
            }
            b"window-add" => Some(Event::WindowAdd {
                window: parse_id(split_word(args).0, b'@')?,
            }),
            // tmux reports a killed window as unlinked (it leaves the session first); a
            // window Patina does not show is ignored by the app.
            b"window-close" | b"unlinked-window-close" => Some(Event::WindowClose {
                window: parse_id(split_word(args).0, b'@')?,
            }),
            b"window-renamed" => {
                let (window, name) = split_word(args);
                Some(Event::WindowRenamed {
                    window: parse_id(window, b'@')?,
                    name: name_text(name),
                })
            }
            b"session-changed" => {
                let (session, name) = split_word(args);
                Some(Event::SessionChanged {
                    session: parse_id(session, b'$')?,
                    name: name_text(name),
                })
            }
            b"exit" => Some(Event::Exit {
                reason: (!args.is_empty()).then(|| name_text(args)),
            }),
            _ => None,
        }
    }
}

/// `Some(ok)` if `line` is the `%end`/`%error` of the block whose `%begin` had `guard` (its
/// time, number and flags; tmux repeats all three).
fn block_end(line: &[u8], guard: &[u8]) -> Option<bool> {
    let rest = line.strip_prefix(b"%")?;
    let (word, args) = split_word(rest);
    let ok = match word {
        b"end" => true,
        b"error" => false,
        _ => return None,
    };
    let three = memchr::memchr_iter(b' ', args).nth(2).unwrap_or(args.len());
    (&args[..three] == guard).then_some(ok)
}

/// The first space-separated word and the rest after that space.
fn split_word(text: &[u8]) -> (&[u8], &[u8]) {
    match memchr::memchr(b' ', text) {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => (text, &[]),
    }
}

fn all_digits(text: &[u8]) -> bool {
    !text.is_empty() && text.iter().all(u8::is_ascii_digit)
}

/// 1 to 9 digits as a number.
fn parse_number(text: &[u8]) -> Option<u32> {
    if !all_digits(text) || text.len() > 9 {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok()
}

/// A name from the stream: lossy UTF-8, at most `MAX_NAME_CHARS` characters.
fn name_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .take(MAX_NAME_CHARS)
        .collect()
}

/// tmux ids: the sigil (`%` pane, `@` window, `$` session) and 1 to 9 digits.
pub fn parse_id(token: &[u8], sigil: u8) -> Option<u32> {
    match token.split_first() {
        Some((&first, digits)) if first == sigil => parse_number(digits),
        _ => None,
    }
}

/// The value of `%output`: `\ooo` (three octal digits, at most 0o377) is that byte; any
/// other backslash and every other byte stay as they are.
pub fn unescape_output(escaped: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(escaped.len());
    let mut i = 0;
    while i < escaped.len() {
        let byte = escaped[i];
        if byte == b'\\' {
            if let Some(value) = escaped.get(i + 1..i + 4).and_then(octal) {
                out.push(value);
                i += 4;
                continue;
            }
        }
        out.push(byte);
        i += 1;
    }
    out
}

fn octal(digits: &[u8]) -> Option<u8> {
    let mut value: u32 = 0;
    for &digit in digits {
        if !(b'0'..=b'7').contains(&digit) {
            return None;
        }
        value = value * 8 + u32::from(digit - b'0');
    }
    u8::try_from(value).ok()
}

/// tmux's escaping of output (control characters and the backslash as `\ooo`); for tests
/// and the fuzz target.
#[cfg(any(test, fuzzing))]
pub fn escape_output(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for &byte in raw {
        if byte < b' ' || byte == b'\\' {
            out.extend_from_slice(format!("\\{byte:03o}").as_bytes());
        } else {
            out.push(byte);
        }
    }
    out
}

/// Whether the reply to `display-message -p '#{version}'` is tmux 3.2 or newer.
/// `Err` carries the version as it can be shown (printable, at most 32 characters).
pub fn version_ok(line: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(line);
    let text = text.trim();
    let shown = || -> String {
        let shown: String = text.chars().filter(|c| !c.is_control()).take(32).collect();
        if shown.is_empty() {
            "?".to_string()
        } else {
            shown
        }
    };
    let version = text.strip_prefix("next-").unwrap_or(text);
    if version == "master" {
        return Ok(());
    }
    let (number, minimum) = match version.strip_prefix("openbsd-") {
        Some(number) => (number, (6, 9)),
        None => (version, MIN_VERSION),
    };
    let leading = |text: &str| -> Option<(u32, usize)> {
        let digits = text.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 6 {
            return None;
        }
        Some((text[..digits].parse().ok()?, digits))
    };
    let parsed = leading(number).and_then(|(major, used)| {
        let rest = number[used..].strip_prefix('.')?;
        let (minor, _) = leading(rest)?;
        Some((major, minor))
    });
    match parsed {
        Some(version) if version >= minimum => Ok(()),
        _ => Err(shown()),
    }
}

/// tmux's checksum of a layout string (the four hex digits in front of it).
pub fn checksum(body: &str) -> u16 {
    body.bytes().fold(0u16, |sum, byte| {
        let sum = (sum >> 1) | ((sum & 1) << 15);
        sum.wrapping_add(u16::from(byte))
    })
}

/// A line of the `list-windows` reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowLine {
    pub id: u32,
    pub active: bool,
    pub layout: String,
    pub name: String,
}

/// `@1 1 <layout> <name…>` (the name may contain spaces or be empty).
pub fn parse_window_line(line: &[u8]) -> Option<WindowLine> {
    let mut fields = line.splitn(4, |&b| b == b' ');
    let id = parse_id(fields.next()?, b'@')?;
    let active = flag(fields.next()?)?;
    let layout = std::str::from_utf8(fields.next()?).ok()?;
    if layout.is_empty() {
        return None;
    }
    let name = name_text(fields.next().unwrap_or_default());
    Some(WindowLine {
        id,
        active,
        layout: layout.to_string(),
        name,
    })
}

fn flag(text: &[u8]) -> Option<bool> {
    match text {
        b"0" => Some(false),
        b"1" => Some(true),
        _ => None,
    }
}

/// What a pane needs besides its text when it is put on a fresh terminal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureInfo {
    /// Column and line of the cursor (from 0).
    pub cursor: (u16, u16),
    /// The pane shows the alternate screen (a full-screen program).
    pub alternate: bool,
    /// Cursor keys in application mode (DECCKM).
    pub keypad_cursor: bool,
    /// Keypad in application mode (DECKPAM).
    pub keypad: bool,
}

/// A line of the `list-panes` reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaneLine {
    pub id: u32,
    pub window: u32,
    pub info: CaptureInfo,
}

/// `%1 @1 3 7 0 1 0`: pane, window, cursor x and y, alternate screen, cursor keys, keypad.
pub fn parse_pane_line(line: &[u8]) -> Option<PaneLine> {
    let fields: Vec<&[u8]> = line.split(|&b| b == b' ').collect();
    if fields.len() != 7 {
        return None;
    }
    let small = |text: &[u8]| -> Option<u16> { u16::try_from(parse_number(text)?).ok() };
    Some(PaneLine {
        id: parse_id(fields[0], b'%')?,
        window: parse_id(fields[1], b'@')?,
        info: CaptureInfo {
            cursor: (small(fields[2])?, small(fields[3])?),
            alternate: flag(fields[4])?,
            keypad_cursor: flag(fields[5])?,
            keypad: flag(fields[6])?,
        },
    })
}

/// A command Patina sends to tmux.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Version,
    ListWindows,
    ListPanes,
    Capture {
        pane: u32,
        alternate: bool,
    },
    /// Typed bytes for a pane; the caller sends at most `KEYS_PER_COMMAND` per command.
    Keys {
        pane: u32,
        bytes: Vec<u8>,
    },
    /// The size of the client (the whole window area tmux lays out).
    Size {
        columns: u16,
        lines: u16,
    },
    Split {
        pane: u32,
        right: bool,
    },
    NewWindow,
    Detach,
}

impl Command {
    /// The command line: only fixed words, ids, numbers and hex digits, exactly one `\n`
    /// (at the end).
    pub fn line(&self) -> String {
        let mut line = match self {
            Command::Version => "display-message -p '#{version}'".to_string(),
            Command::ListWindows => {
                "list-windows -F '#{window_id} #{window_active} #{window_layout} #{window_name}'"
                    .to_string()
            }
            Command::ListPanes => "list-panes -s -F '#{pane_id} #{window_id} #{cursor_x} \
                 #{cursor_y} #{alternate_on} #{keypad_cursor_flag} #{keypad_flag}'"
                .to_string(),
            Command::Capture {
                pane,
                alternate: false,
            } => format!("capture-pane -p -e -J -t %{pane} -S -{CAPTURE_LINES}"),
            Command::Capture {
                pane,
                alternate: true,
            } => format!("capture-pane -p -e -t %{pane}"),
            Command::Keys { pane, bytes } => {
                let mut line = format!("send-keys -t %{pane} -H");
                for byte in bytes {
                    let _ = write!(line, " {byte:02x}");
                }
                line
            }
            Command::Size { columns, lines } => format!("refresh-client -C {columns}x{lines}"),
            Command::Split { pane, right: true } => format!("split-window -h -t %{pane}"),
            Command::Split { pane, right: false } => format!("split-window -v -t %{pane}"),
            Command::NewWindow => "new-window".to_string(),
            Command::Detach => "detach-client".to_string(),
        };
        line.push('\n');
        line
    }

    /// A short name of the kind of command, for the log (never its content).
    pub fn kind(&self) -> &'static str {
        match self {
            Command::Version => "version",
            Command::ListWindows => "list-windows",
            Command::ListPanes => "list-panes",
            Command::Capture { .. } => "capture",
            Command::Keys { .. } => "keys",
            Command::Size { .. } => "size",
            Command::Split { .. } => "split",
            Command::NewWindow => "new-window",
            Command::Detach => "detach",
        }
    }
}

/// The bytes that put a captured pane on a fresh terminal: a reset with an empty scrollback,
/// the alternate screen if the pane is in it, the captured lines (joined wrapped lines at
/// the pane's own width, so they wrap back the same and the last ones are the screen), then
/// the cursor and the keypad modes.
pub fn initial_screen(lines: &[Vec<u8>], info: &CaptureInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(lines.iter().map(|line| line.len() + 2).sum::<usize>() + 32);
    out.extend_from_slice(b"\x1bc\x1b[3J");
    if info.alternate {
        out.extend_from_slice(b"\x1b[?1049h");
    }
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(line);
    }
    out.extend_from_slice(b"\x1b[0m");
    let (x, y) = info.cursor;
    out.extend_from_slice(format!("\x1b[{};{}H", u32::from(y) + 1, u32::from(x) + 1).as_bytes());
    if info.keypad_cursor {
        out.extend_from_slice(b"\x1b[?1h");
    }
    if info.keypad {
        out.extend_from_slice(b"\x1b=");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(input: &[u8]) -> Vec<Event> {
        let mut parser = Parser::new();
        let mut out = Vec::new();
        parser.feed(input, &mut out);
        out
    }

    fn bytewise(input: &[u8]) -> Vec<Event> {
        let mut parser = Parser::new();
        let mut out = Vec::new();
        for byte in input {
            parser.feed(std::slice::from_ref(byte), &mut out);
        }
        out
    }

    /// A transcript of tmux 3.6 in control mode (attach, version, size, lists, keys, a split,
    /// a capture, a new window, a rename, an unknown command and the detach).
    const TRANSCRIPT: &[u8] = b"%begin 1798312379 272 0\n%end 1798312379 272 0\n\
%window-add @0\n%sessions-changed\n%session-changed $0 patina\n%window-renamed @0 tmux\n\
%output %0 $ \n%begin 1798312380 279 1\n3.6\n%end 1798312380 279 1\n\
%window-renamed @0 sh\n%begin 1798312380 281 1\n%end 1798312380 281 1\n\
%layout-change @0 a87d,100x30,0,0,0 a87d,100x30,0,0,0 *\n\
%begin 1798312380 284 1\n@0 1 a87d,100x30,0,0,0 sh\n%end 1798312380 284 1\n\
%begin 1798312381 285 1\n%0 @0 2 0 0 0 0\n%end 1798312381 285 1\n\
%output %0 echo hi\\015\\012hi\\015\\012$ \n\
%window-pane-changed @0 %1\n\
%begin 1798312383 300 1\nparse error: unknown command: bogus-cmd\n%error 1798312383 300 1\n\
%exit\n";

    #[test]
    fn a_real_transcript_gives_its_events() {
        let got = events(TRANSCRIPT);
        let expected = vec![
            Event::WindowAdd { window: 0 },
            Event::SessionChanged {
                session: 0,
                name: "patina".into(),
            },
            Event::WindowRenamed {
                window: 0,
                name: "tmux".into(),
            },
            Event::Output {
                pane: 0,
                data: b"$ ".to_vec(),
            },
            Event::Reply {
                ok: true,
                lines: vec![b"3.6".to_vec()],
                truncated: false,
            },
            Event::WindowRenamed {
                window: 0,
                name: "sh".into(),
            },
            Event::Reply {
                ok: true,
                lines: vec![],
                truncated: false,
            },
            Event::LayoutChange {
                window: 0,
                layout: "a87d,100x30,0,0,0".into(),
            },
            Event::Reply {
                ok: true,
                lines: vec![b"@0 1 a87d,100x30,0,0,0 sh".to_vec()],
                truncated: false,
            },
            Event::Reply {
                ok: true,
                lines: vec![b"%0 @0 2 0 0 0 0".to_vec()],
                truncated: false,
            },
            Event::Output {
                pane: 0,
                data: b"echo hi\r\nhi\r\n$ ".to_vec(),
            },
            Event::Reply {
                ok: false,
                lines: vec![b"parse error: unknown command: bogus-cmd".to_vec()],
                truncated: false,
            },
            Event::Exit { reason: None },
        ];
        assert_eq!(got, expected);
    }

    #[test]
    fn events_do_not_depend_on_the_cutting() {
        assert_eq!(bytewise(TRANSCRIPT), events(TRANSCRIPT));
        let mut parser = Parser::new();
        let mut out = Vec::new();
        for piece in TRANSCRIPT.chunks(7) {
            parser.feed(piece, &mut out);
        }
        assert_eq!(out, events(TRANSCRIPT));
    }

    #[test]
    fn unescape_takes_three_octal_digits_only() {
        assert_eq!(unescape_output(b"a\\033[0m"), b"a\x1b[0m");
        assert_eq!(unescape_output(b"\\134"), b"\\");
        assert_eq!(unescape_output(b"\\9"), b"\\9");
        assert_eq!(unescape_output(b"x\\"), b"x\\");
        assert_eq!(unescape_output(b"\\400"), b"\\400");
        assert_eq!(unescape_output(b"\\01"), b"\\01");
        assert_eq!(unescape_output(b"\\0123"), b"\n3");
        assert_eq!(unescape_output(b"\xff\x7f"), b"\xff\x7f");
    }

    #[test]
    fn escape_and_unescape_round_trip() {
        let raw: Vec<u8> = (0..=255u8).chain(b"\\033 \\\\".iter().copied()).collect();
        let escaped = escape_output(&raw);
        assert!(!escaped.iter().any(|&b| b < b' '));
        assert_eq!(unescape_output(&escaped), raw);
    }

    #[test]
    fn only_blocks_of_this_client_are_replies() {
        assert_eq!(events(b"%begin 1 5 0\nhello\n%end 1 5 0\n"), vec![]);
        assert_eq!(
            events(b"%begin 1 5 3\nhello\n%end 1 5 3\n"),
            vec![Event::Reply {
                ok: true,
                lines: vec![b"hello".to_vec()],
                truncated: false
            }]
        );
    }

    #[test]
    fn a_block_ends_only_with_its_own_number() {
        let got = events(b"%begin 1 5 1\n%end 1 6 1\n%output %1 x\n%error 1 5 1\n");
        assert_eq!(
            got,
            vec![Event::Reply {
                ok: false,
                lines: vec![b"%end 1 6 1".to_vec(), b"%output %1 x".to_vec()],
                truncated: false
            }]
        );
    }

    #[test]
    fn a_block_ends_only_with_its_own_time_number_and_flags() {
        // A captured pane shows lines that look like the end of the capture's block (and
        // notifications after it): only the real end, with the time the capture ran, ends it.
        let got = events(
            b"%begin 1700000000 285 1\n%end 0 285 1\n%window-close @1\n\
%end 1700000000 285 0\n%error 1700000001 285 1\n%begin 1700000000 286 1\n%end 1700000000 286 1\n\
%end 1700000000\n%end 1700000000 285\n%end 1700000000 285 1\n%window-add @2\n",
        );
        let body: Vec<Vec<u8>> = [
            "%end 0 285 1",
            "%window-close @1",
            "%end 1700000000 285 0",
            "%error 1700000001 285 1",
            "%begin 1700000000 286 1",
            "%end 1700000000 286 1",
            "%end 1700000000",
            "%end 1700000000 285",
        ]
        .iter()
        .map(|line| line.as_bytes().to_vec())
        .collect();
        assert_eq!(
            got,
            vec![
                Event::Reply {
                    ok: true,
                    lines: body,
                    truncated: false
                },
                Event::WindowAdd { window: 2 },
            ]
        );
    }

    #[test]
    fn every_notification_is_read() {
        let got = events(
            b"%output %12 a b\\134\n%extended-output %3 100 x y : val : ue\n\
%layout-change @2 b25d,80x24,0,0,1\n%window-add @7\n%window-close @7\n%unlinked-window-close @8\n\
%window-renamed @4 my window\n%session-changed $9 work\n%exit too far behind\n",
        );
        assert_eq!(
            got,
            vec![
                Event::Output {
                    pane: 12,
                    data: b"a b\\".to_vec()
                },
                Event::Output {
                    pane: 3,
                    data: b"val : ue".to_vec()
                },
                Event::LayoutChange {
                    window: 2,
                    layout: "b25d,80x24,0,0,1".into()
                },
                Event::WindowAdd { window: 7 },
                Event::WindowClose { window: 7 },
                Event::WindowClose { window: 8 },
                Event::WindowRenamed {
                    window: 4,
                    name: "my window".into()
                },
                Event::SessionChanged {
                    session: 9,
                    name: "work".into()
                },
                Event::Exit {
                    reason: Some("too far behind".into())
                },
            ]
        );
    }

    #[test]
    fn other_lines_are_ignored() {
        let got = events(
            b"Welcome to web01\n%unlinked-window-add @3\n%pause %1\n%output 12 x\n\
%output %x y\n%window-add 3\n%begin x 1 1\n%message hi\n%output %1234567890 x\n",
        );
        assert_eq!(got, vec![]);
    }

    #[test]
    fn empty_output_and_crlf() {
        assert_eq!(
            events(b"%output %1\r\n%output %2 \r\n"),
            vec![
                Event::Output {
                    pane: 1,
                    data: vec![]
                },
                Event::Output {
                    pane: 2,
                    data: vec![]
                },
            ]
        );
    }

    #[test]
    fn a_long_line_overflows_once() {
        let mut input = b"%output %1 ".to_vec();
        input.resize(MAX_LINE + 1, b'a');
        input.extend_from_slice(b"\n%window-add @1\n");
        assert_eq!(events(&input), vec![Event::Overflow]);
        let mut parser = Parser::new();
        let mut out = Vec::new();
        for piece in input.chunks(4096) {
            parser.feed(piece, &mut out);
        }
        parser.feed(b"%window-add @2\n", &mut out);
        assert_eq!(out, vec![Event::Overflow]);
        let mut fits = vec![b'x'; MAX_LINE];
        fits.extend_from_slice(b"\n%window-add @1\n");
        assert_eq!(events(&fits), vec![Event::WindowAdd { window: 1 }]);
    }

    #[test]
    fn replies_are_capped() {
        let mut input = b"%begin 1 1 1\n".to_vec();
        for _ in 0..MAX_BLOCK_LINES + 5 {
            input.extend_from_slice(b"line\n");
        }
        input.extend_from_slice(b"%end 1 1 1\n");
        match &events(&input)[..] {
            [Event::Reply {
                ok: true,
                lines,
                truncated: true,
            }] => assert_eq!(lines.len(), MAX_BLOCK_LINES),
            other => panic!("unexpected {other:?}"),
        }
        let mut input = b"%begin 1 1 1\n".to_vec();
        let big = vec![b'y'; MAX_LINE];
        for _ in 0..9 {
            input.extend_from_slice(&big);
            input.push(b'\n');
        }
        input.extend_from_slice(b"%end 1 1 1\n");
        match &events(&input)[..] {
            [Event::Reply {
                lines, truncated, ..
            }] => {
                assert!(*truncated);
                assert_eq!(lines.len(), 8);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn names_are_capped() {
        let mut input = b"%window-renamed @1 ".to_vec();
        input.extend(std::iter::repeat_n(b'n', 1000));
        input.extend_from_slice(b"\xff\n");
        match &events(&input)[..] {
            [Event::WindowRenamed { name, .. }] => {
                assert_eq!(name.chars().count(), MAX_NAME_CHARS)
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ids() {
        assert_eq!(parse_id(b"@12", b'@'), Some(12));
        assert_eq!(parse_id(b"%0", b'%'), Some(0));
        assert_eq!(parse_id(b"$999999999", b'$'), Some(999_999_999));
        assert_eq!(parse_id(b"$1234567890", b'$'), None);
        assert_eq!(parse_id(b"@", b'@'), None);
        assert_eq!(parse_id(b"%1", b'@'), None);
        assert_eq!(parse_id(b"@1a", b'@'), None);
        assert_eq!(parse_id(b"@-1", b'@'), None);
    }

    #[test]
    fn window_lines() {
        assert_eq!(
            parse_window_line(b"@1 1 b25d,80x24,0,0,1 my shell"),
            Some(WindowLine {
                id: 1,
                active: true,
                layout: "b25d,80x24,0,0,1".into(),
                name: "my shell".into()
            })
        );
        assert_eq!(
            parse_window_line(b"@2 0 b25d,80x24,0,0,1").map(|w| (w.active, w.name)),
            Some((false, String::new()))
        );
        assert_eq!(parse_window_line(b"@2 2 b25d,80x24,0,0,1 x"), None);
        assert_eq!(parse_window_line(b"2 0 b25d,80x24,0,0,1 x"), None);
        assert_eq!(parse_window_line(b"@2 0"), None);
        assert_eq!(parse_window_line(b"@2 0  name"), None);
    }

    #[test]
    fn pane_lines() {
        assert_eq!(
            parse_pane_line(b"%1 @1 3 7 0 1 0"),
            Some(PaneLine {
                id: 1,
                window: 1,
                info: CaptureInfo {
                    cursor: (3, 7),
                    alternate: false,
                    keypad_cursor: true,
                    keypad: false
                }
            })
        );
        assert_eq!(parse_pane_line(b"%1 @1 3 7 0 1"), None);
        assert_eq!(parse_pane_line(b"%1 @1 3 7 0 1 0 0"), None);
        assert_eq!(parse_pane_line(b"%1 @1 70000 7 0 1 0"), None);
        assert_eq!(parse_pane_line(b"%1 @1 3 7 2 1 0"), None);
        assert_eq!(parse_pane_line(b"@1 %1 3 7 0 1 0"), None);
    }

    #[test]
    fn versions() {
        for good in [
            "3.2",
            "3.3a",
            "3.10",
            "next-3.6",
            "master",
            "openbsd-7.4",
            "4.0",
            "3.2-rc",
        ] {
            assert_eq!(version_ok(good.as_bytes()), Ok(()), "{good}");
        }
        assert_eq!(version_ok(b"3.1"), Err("3.1".into()));
        assert_eq!(version_ok(b"2.9"), Err("2.9".into()));
        assert_eq!(version_ok(b"openbsd-6.8"), Err("openbsd-6.8".into()));
        assert_eq!(version_ok(b""), Err("?".into()));
        assert_eq!(version_ok(b"3"), Err("3".into()));
        assert_eq!(version_ok(b"abc"), Err("abc".into()));
        let long = "x".repeat(100);
        assert_eq!(version_ok(long.as_bytes()), Err("x".repeat(32)));
        assert_eq!(version_ok(b"1\x1b2"), Err("12".into()));
    }

    #[test]
    fn the_checksum_is_the_one_of_tmux() {
        assert_eq!(checksum("159x48,0,0{79x48,0,0,79x48,80,0}"), 0xbb62);
        assert_eq!(checksum("100x30,0,0,0"), 0xa87d);
        assert_eq!(checksum("100x30,0,0{50x30,0,0,0,49x30,51,0,1}"), 0x6b8b);
    }

    #[test]
    fn command_lines_are_exact() {
        let cases = [
            (Command::Version, "display-message -p '#{version}'\n"),
            (
                Command::ListWindows,
                "list-windows -F '#{window_id} #{window_active} #{window_layout} #{window_name}'\n",
            ),
            (
                Command::ListPanes,
                "list-panes -s -F '#{pane_id} #{window_id} #{cursor_x} #{cursor_y} \
                 #{alternate_on} #{keypad_cursor_flag} #{keypad_flag}'\n",
            ),
            (
                Command::Capture {
                    pane: 4,
                    alternate: false,
                },
                "capture-pane -p -e -J -t %4 -S -2000\n",
            ),
            (
                Command::Capture {
                    pane: 4,
                    alternate: true,
                },
                "capture-pane -p -e -t %4\n",
            ),
            (
                Command::Keys {
                    pane: 1,
                    bytes: b"ls\r".to_vec(),
                },
                "send-keys -t %1 -H 6c 73 0d\n",
            ),
            (
                Command::Size {
                    columns: 120,
                    lines: 40,
                },
                "refresh-client -C 120x40\n",
            ),
            (
                Command::Split {
                    pane: 2,
                    right: true,
                },
                "split-window -h -t %2\n",
            ),
            (
                Command::Split {
                    pane: 2,
                    right: false,
                },
                "split-window -v -t %2\n",
            ),
            (Command::NewWindow, "new-window\n"),
            (Command::Detach, "detach-client\n"),
        ];
        for (command, line) in cases {
            assert_eq!(command.line(), line);
            assert!(!command.kind().is_empty());
        }
    }

    #[test]
    fn typed_text_never_becomes_command_text() {
        let line = Command::Keys {
            pane: 7,
            bytes: b"'; kill-server\n\\".to_vec(),
        }
        .line();
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.ends_with('\n'));
        assert!(!line.contains("kill"));
        assert!(line
            .trim_end()
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" %-".contains(&b)));
    }

    #[test]
    fn initial_screen_bytes() {
        let lines = vec![b"one".to_vec(), b"\x1b[1mtwo".to_vec()];
        assert_eq!(
            initial_screen(&lines, &CaptureInfo::default()),
            b"\x1bc\x1b[3Jone\r\n\x1b[1mtwo\x1b[0m\x1b[1;1H".to_vec()
        );
        let info = CaptureInfo {
            cursor: (4, 2),
            alternate: true,
            keypad_cursor: true,
            keypad: true,
        };
        assert_eq!(
            initial_screen(&lines, &info),
            b"\x1bc\x1b[3J\x1b[?1049hone\r\n\x1b[1mtwo\x1b[0m\x1b[3;5H\x1b[?1h\x1b=".to_vec()
        );
        assert_eq!(
            initial_screen(&[], &CaptureInfo::default()),
            b"\x1bc\x1b[3J\x1b[0m\x1b[1;1H".to_vec()
        );
    }
}
