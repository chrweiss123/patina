// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of live sharing inside an end-to-end session (`patina-link`): tags 0x20–0x3F
//! of the session payload, which `docs/protocol.md` reserves for sessions and sharing (0x01–0x1F
//! are the access messages of `patina_link::grants`).
//!
//! The sharer never sends raw PTY bytes: it sends what its screen shows, row by row, after
//! presentation mode masked it (see `screen.rs`), so a viewer cannot get more than the sharer
//! sees, and no escape sequence of a program ever reaches the viewer's terminal. The viewer
//! sends keys and pastes, which the sharer only takes while it allowed that viewer to type.
//!
//! | Tag  | Message | Direction | Fields |
//! |------|---------|-----------|--------|
//! | 0x20 | Offer   | sharer → viewer | share u32, title str |
//! | 0x21 | Accept  | viewer → sharer | share u32 |
//! | 0x22 | Decline | viewer → sharer | share u32 |
//! | 0x23 | Screen  | sharer → viewer | share u32, flags u8, cols u16, rows u16, cursor (u16, u16), modes u8, n u16, n × (row u16, line) |
//! | 0x24 | Keys    | viewer → sharer | share u32, bytes |
//! | 0x25 | Paste   | viewer → sharer | share u32, str |
//! | 0x26 | Typing  | sharer → viewer | share u32, allowed u8 |
//! | 0x27 | End     | sharer → viewer | share u32 |
//! | 0x28 | Leave   | viewer → sharer | share u32 |
//!
//! A line is `text str | n u16 | n × run`, a run `len u16 | fg colour | bg colour | flags u8`
//! (its length in characters of the text), a colour `0` (default), `1 index u8` or
//! `2 r g b`. All integers are big-endian, variable fields carry a `u32` length that is checked
//! against a limit before anything is allocated, and trailing bytes are refused (as everywhere
//! in `patina-link`).

/// First and last tag of this module (`docs/protocol.md`: sessions and sharing).
pub const FIRST_TAG: u8 = 0x20;
pub const LAST_TAG: u8 = 0x3f;

/// Longest shared title (bytes).
pub const MAX_TITLE: usize = 256;
/// Most columns and rows of a shared screen.
pub const MAX_COLS: u16 = 1000;
pub const MAX_ROWS: u16 = 500;
/// Longest text of one row (bytes): four bytes per cell and room for combining marks.
pub const MAX_LINE: usize = 8 * MAX_COLS as usize;
/// Most keys in one message (bytes).
pub const MAX_KEYS: usize = 4096;
/// Longest paste in one message (bytes); the transport carries 64 KiB per frame.
pub const MAX_PASTE: usize = 48 * 1024;
/// What a screen message may grow to before the next one starts (the transport's frame holds
/// 64 KiB of plaintext; the rest is headroom).
pub const SCREEN_BUDGET: usize = 56 * 1024;

/// `Screen` flag: the viewer clears its screen first (a new size, the first frame).
pub const SCREEN_RESET: u8 = 1;
/// `Screen` flag: the cursor is shown.
pub const SCREEN_CURSOR: u8 = 2;

/// Terminal modes a viewer's terminal copies so its keys arrive as the program expects them.
pub const MODE_APP_CURSOR: u8 = 1;
pub const MODE_APP_KEYPAD: u8 = 2;
pub const MODES: u8 = MODE_APP_CURSOR | MODE_APP_KEYPAD;

/// Run flags.
pub const BOLD: u8 = 1;
pub const DIM: u8 = 2;
pub const ITALIC: u8 = 4;
pub const UNDERLINE: u8 = 8;
pub const INVERSE: u8 = 16;
pub const STRIKE: u8 = 32;
pub const FLAGS: u8 = 63;

/// A colour as the terminal named it: the viewer's own scheme draws it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Color {
    #[default]
    Default,
    /// One of the 256 indexed colours (0–15: the scheme's named ones).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// A stretch of a line with one look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Run {
    /// Characters of the line's text it covers.
    pub len: u16,
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

/// One row of the screen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Line {
    /// The row's characters (masked, without control characters).
    pub text: String,
    /// Its looks; characters after the last run have the default look.
    pub runs: Vec<Run>,
}

/// A part of a screen update: rows that changed, with the size, cursor and modes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Screen {
    pub share: u32,
    pub flags: u8,
    pub cols: u16,
    pub rows: u16,
    /// Column and row of the cursor.
    pub cursor: (u16, u16),
    pub modes: u8,
    /// Changed rows, by number.
    pub lines: Vec<(u16, Line)>,
}

/// A message of live sharing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareMsg {
    /// The sharer offers a pane; the viewer's user decides.
    Offer {
        share: u32,
        title: String,
    },
    Accept {
        share: u32,
    },
    Decline {
        share: u32,
    },
    Screen(Screen),
    /// Typed keys (as the viewer's terminal encodes them).
    Keys {
        share: u32,
        bytes: Vec<u8>,
    },
    /// A paste (the sharer prepares it for its own terminal, with its own checks).
    Paste {
        share: u32,
        text: String,
    },
    /// The sharer allowed or stopped the viewer's typing (takes effect at once).
    Typing {
        share: u32,
        allowed: bool,
    },
    /// The sharer ended the share (for this viewer or for all).
    End {
        share: u32,
    },
    /// The viewer left.
    Leave {
        share: u32,
    },
}

/// Why a message was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed(pub &'static str);

impl ShareMsg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            ShareMsg::Offer { share, title } => {
                w.u8(0x20).u32(*share).str(title);
            }
            ShareMsg::Accept { share } => {
                w.u8(0x21).u32(*share);
            }
            ShareMsg::Decline { share } => {
                w.u8(0x22).u32(*share);
            }
            ShareMsg::Screen(screen) => {
                w.u8(0x23).u32(screen.share).u8(screen.flags);
                w.u16(screen.cols).u16(screen.rows);
                w.u16(screen.cursor.0).u16(screen.cursor.1).u8(screen.modes);
                w.u16(screen.lines.len() as u16);
                for (row, line) in &screen.lines {
                    w.u16(*row);
                    write_line(&mut w, line);
                }
            }
            ShareMsg::Keys { share, bytes } => {
                w.u8(0x24).u32(*share).bytes(bytes);
            }
            ShareMsg::Paste { share, text } => {
                w.u8(0x25).u32(*share).str(text);
            }
            ShareMsg::Typing { share, allowed } => {
                w.u8(0x26).u32(*share).u8(u8::from(*allowed));
            }
            ShareMsg::End { share } => {
                w.u8(0x27).u32(*share);
            }
            ShareMsg::Leave { share } => {
                w.u8(0x28).u32(*share);
            }
        }
        w.0
    }

    /// Decodes a session payload: `Ok(None)` for a tag outside this module's range (another
    /// module's message), an error for anything malformed or past a limit.
    pub fn decode(bytes: &[u8]) -> Result<Option<ShareMsg>, Malformed> {
        let mut r = Reader(bytes);
        let tag = r.u8("tag")?;
        if !(FIRST_TAG..=LAST_TAG).contains(&tag) {
            return Ok(None);
        }
        let share = r.u32("share")?;
        let msg = match tag {
            0x20 => ShareMsg::Offer {
                share,
                title: r.str(MAX_TITLE, "title")?.to_owned(),
            },
            0x21 => ShareMsg::Accept { share },
            0x22 => ShareMsg::Decline { share },
            0x23 => ShareMsg::Screen(read_screen(&mut r, share)?),
            0x24 => ShareMsg::Keys {
                share,
                bytes: r.bytes(MAX_KEYS, "keys")?.to_vec(),
            },
            0x25 => ShareMsg::Paste {
                share,
                text: r.str(MAX_PASTE, "paste")?.to_owned(),
            },
            0x26 => ShareMsg::Typing {
                share,
                allowed: match r.u8("allowed")? {
                    0 => false,
                    1 => true,
                    _ => return Err(Malformed("allowed")),
                },
            },
            0x27 => ShareMsg::End { share },
            0x28 => ShareMsg::Leave { share },
            _ => return Err(Malformed("tag")),
        };
        if !r.0.is_empty() {
            return Err(Malformed("trailing bytes"));
        }
        Ok(Some(msg))
    }
}

fn write_line(w: &mut Writer, line: &Line) {
    w.str(&line.text).u16(line.runs.len() as u16);
    for run in &line.runs {
        w.u16(run.len);
        write_color(w, run.fg);
        write_color(w, run.bg);
        w.u8(run.flags);
    }
}

fn write_color(w: &mut Writer, color: Color) {
    match color {
        Color::Default => w.u8(0),
        Color::Indexed(index) => w.u8(1).u8(index),
        Color::Rgb(r, g, b) => w.u8(2).u8(r).u8(g).u8(b),
    };
}

fn read_screen(r: &mut Reader<'_>, share: u32) -> Result<Screen, Malformed> {
    let flags = r.u8("flags")?;
    if flags & !(SCREEN_RESET | SCREEN_CURSOR) != 0 {
        return Err(Malformed("flags"));
    }
    let (cols, rows) = (r.u16("cols")?, r.u16("rows")?);
    if cols == 0 || rows == 0 || cols > MAX_COLS || rows > MAX_ROWS {
        return Err(Malformed("size"));
    }
    let cursor = (r.u16("cursor")?, r.u16("cursor")?);
    if cursor.0 >= cols || cursor.1 >= rows {
        return Err(Malformed("cursor"));
    }
    let modes = r.u8("modes")?;
    if modes & !MODES != 0 {
        return Err(Malformed("modes"));
    }
    let count = r.u16("rows")?;
    if count > rows {
        return Err(Malformed("rows"));
    }
    let mut lines = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let row = r.u16("row")?;
        if row >= rows {
            return Err(Malformed("row"));
        }
        let text = r.str(MAX_LINE, "line")?.to_owned();
        let chars = text.chars().count();
        let runs_count = r.u16("runs")?;
        if usize::from(runs_count) > chars {
            return Err(Malformed("runs"));
        }
        let mut runs = Vec::with_capacity(usize::from(runs_count));
        let mut covered = 0usize;
        for _ in 0..runs_count {
            let len = r.u16("run")?;
            covered += usize::from(len);
            let (fg, bg) = (read_color(r)?, read_color(r)?);
            let flags = r.u8("run flags")?;
            if len == 0 || covered > chars || flags & !FLAGS != 0 {
                return Err(Malformed("run"));
            }
            runs.push(Run { len, fg, bg, flags });
        }
        lines.push((row, Line { text, runs }));
    }
    Ok(Screen {
        share,
        flags,
        cols,
        rows,
        cursor,
        modes,
        lines,
    })
}

fn read_color(r: &mut Reader<'_>) -> Result<Color, Malformed> {
    Ok(match r.u8("colour")? {
        0 => Color::Default,
        1 => Color::Indexed(r.u8("colour")?),
        2 => Color::Rgb(r.u8("colour")?, r.u8("colour")?, r.u8("colour")?),
        _ => return Err(Malformed("colour")),
    })
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        // Every field is far below 4 GiB (the limits above).
        self.u32(v.len() as u32);
        self.0.extend_from_slice(v);
        self
    }
    fn str(&mut self, v: &str) -> &mut Self {
        self.bytes(v.as_bytes())
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8], Malformed> {
        if self.0.len() < n {
            return Err(Malformed(what));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn u8(&mut self, what: &'static str) -> Result<u8, Malformed> {
        Ok(self.take(1, what)?[0])
    }
    fn u16(&mut self, what: &'static str) -> Result<u16, Malformed> {
        let b = self.take(2, what)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self, what: &'static str) -> Result<u32, Malformed> {
        let b = self.take(4, what)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A variable field; its length is checked against `max` before anything is taken.
    fn bytes(&mut self, max: usize, what: &'static str) -> Result<&'a [u8], Malformed> {
        let len = self.u32(what)? as usize;
        if len > max {
            return Err(Malformed(what));
        }
        self.take(len, what)
    }
    fn str(&mut self, max: usize, what: &'static str) -> Result<&'a str, Malformed> {
        std::str::from_utf8(self.bytes(max, what)?).map_err(|_| Malformed(what))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Screen {
        Screen {
            share: 7,
            flags: SCREEN_RESET | SCREEN_CURSOR,
            cols: 80,
            rows: 24,
            cursor: (3, 1),
            modes: MODE_APP_CURSOR,
            lines: vec![
                (
                    0,
                    Line {
                        text: "$ ls •••".into(),
                        runs: vec![
                            Run {
                                len: 2,
                                fg: Color::Indexed(2),
                                bg: Color::Default,
                                flags: BOLD,
                            },
                            Run {
                                len: 6,
                                fg: Color::Rgb(1, 2, 3),
                                bg: Color::Indexed(200),
                                flags: INVERSE | UNDERLINE,
                            },
                        ],
                    },
                ),
                (23, Line::default()),
            ],
        }
    }

    #[test]
    fn every_message_reads_back_as_written() {
        for msg in [
            ShareMsg::Offer {
                share: 1,
                title: "build – ünïcode".into(),
            },
            ShareMsg::Accept { share: 2 },
            ShareMsg::Decline { share: 3 },
            ShareMsg::Screen(screen()),
            ShareMsg::Keys {
                share: 4,
                bytes: b"ls\r\x1b[A".to_vec(),
            },
            ShareMsg::Paste {
                share: 5,
                text: "echo hi\n".into(),
            },
            ShareMsg::Typing {
                share: 6,
                allowed: true,
            },
            ShareMsg::End { share: 8 },
            ShareMsg::Leave { share: 9 },
        ] {
            let bytes = msg.encode();
            assert_eq!(ShareMsg::decode(&bytes), Ok(Some(msg.clone())));
            // Every shorter prefix and any extra byte is refused, never a panic.
            for cut in 0..bytes.len() {
                assert!(
                    ShareMsg::decode(&bytes[..cut]).is_err(),
                    "{msg:?} cut {cut}"
                );
            }
            let mut longer = bytes.clone();
            longer.push(0);
            assert!(ShareMsg::decode(&longer).is_err());
        }
    }

    #[test]
    fn other_modules_messages_are_left_alone_and_limits_hold() {
        // An access message of patina-link (tag 0x05 Revoked) and the files range.
        assert_eq!(ShareMsg::decode(&[0x05]), Ok(None));
        assert_eq!(ShareMsg::decode(&[0x40, 1]), Ok(None));
        assert!(ShareMsg::decode(&[]).is_err());
        // An unknown tag in the range.
        assert!(ShareMsg::decode(&[0x3f, 0, 0, 0, 1]).is_err());
        // A paste past its limit is refused before anything is read.
        let mut big = vec![0x25, 0, 0, 0, 1];
        big.extend_from_slice(&(MAX_PASTE as u32 + 1).to_be_bytes());
        assert_eq!(ShareMsg::decode(&big), Err(Malformed("paste")));
        // Odd screens: a cursor outside, a row outside, runs past the text, a size of 0.
        let odd = |change: fn(&mut Screen)| {
            let mut s = screen();
            change(&mut s);
            ShareMsg::decode(&ShareMsg::Screen(s).encode())
        };
        assert!(odd(|s| s.cursor = (80, 0)).is_err());
        assert!(odd(|s| s.lines[1].0 = 24).is_err());
        assert!(odd(|s| s.lines[0].1.runs[1].len = 7).is_err());
        assert!(odd(|s| s.cols = 0).is_err());
        assert!(odd(|s| s.rows = MAX_ROWS + 1).is_err());
        assert!(odd(|s| s.modes = 4).is_err());
        assert!(odd(|s| s.flags = 4).is_err());
        assert!(odd(|s| s.lines[0].1.runs[0].flags = 64).is_err());
        assert!(odd(|s| s.lines[0].1.runs[0].len = 0).is_err());
        assert!(ShareMsg::decode(&[0x26, 0, 0, 0, 1, 2]).is_err());
    }
}
