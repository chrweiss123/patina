// SPDX-License-Identifier: GPL-3.0-or-later
//! The screen of a shared pane, both ways.
//!
//! * Sharer: [`snapshot`] reads what the pane shows (the rows on the screen, with the
//!   scrollback position the sharer has) into plain [`Line`]s: characters and their looks,
//!   with every cell presentation mode masks replaced by its mask character in its own cell
//!   (so the looks still line up), hidden text as blanks, and no control characters.
//!   [`updates`] turns the difference to what a viewer has into `Screen` messages that each fit
//!   one transport frame.
//! * Viewer: [`ViewerScreen`] keeps the rows it got and writes them into the read-only tab's
//!   terminal as a handful of fixed sequences (cursor position, colours, erase): nothing of the
//!   remote text can act as a control sequence. [`InputSplitter`] tells pastes from typed keys
//!   in what that terminal sends (it always asks for bracketed paste).

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line as GridLine};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color as TermColor, NamedColor};

use super::proto::{self, Color, Line, Run, Screen};
use crate::present::{Masker, MASK};

/// What a shared pane shows at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub cols: u16,
    pub lines: Vec<Line>,
    /// Column and row of the cursor, while it is shown.
    pub cursor: Option<(u16, u16)>,
    pub modes: u8,
}

impl Snapshot {
    pub fn rows(&self) -> u16 {
        self.lines.len() as u16
    }
}

/// The screen of `term` as the sharer sees it, masked by `masker` (presentation mode).
pub fn snapshot<T>(term: &Term<T>, masker: Option<&Masker>) -> Snapshot {
    let grid = term.grid();
    let cols = grid.columns().min(usize::from(proto::MAX_COLS));
    let rows = grid.screen_lines().min(usize::from(proto::MAX_ROWS));
    let offset = grid.display_offset() as i32;
    let masked = masker.map(|masker| masker.rows(term)).unwrap_or_default();
    let mut lines = Vec::with_capacity(rows);
    for row in 0..rows {
        let cells = &grid[GridLine(row as i32 - offset)];
        let hidden = masked.get(row).map(Vec::as_slice).unwrap_or_default();
        let mut builder = LineBuilder::default();
        for col in 0..cols {
            let cell = &cells[Column(col)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let run = Run {
                len: 0,
                fg: color(cell.fg),
                bg: color(cell.bg),
                flags: flags(cell.flags, cell.fg),
            };
            if hidden.iter().any(|range| range.contains(&col)) {
                // A wide character keeps both of its cells.
                let width = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                for _ in 0..width {
                    builder.push(MASK, run);
                }
            } else if crate::search::not_shown(cell) {
                builder.push(' ', run);
            } else {
                builder.push(clean(cell.c), run);
                for &mark in cell
                    .zerowidth()
                    .unwrap_or_default()
                    .iter()
                    .take(crate::view::MAX_MARKS)
                {
                    if shown(mark) && !mark.is_control() {
                        builder.extend(mark);
                    }
                }
            }
        }
        lines.push(builder.finish());
    }
    let cursor = grid.cursor.point;
    let mode = *term.mode();
    let cursor = (offset == 0
        && mode.contains(TermMode::SHOW_CURSOR)
        && cursor.column.0 < cols
        && (cursor.line.0 as usize) < rows)
        .then_some((cursor.column.0 as u16, cursor.line.0 as u16));
    let mut modes = 0;
    if mode.contains(TermMode::APP_CURSOR) {
        modes |= proto::MODE_APP_CURSOR;
    }
    if mode.contains(TermMode::APP_KEYPAD) {
        modes |= proto::MODE_APP_KEYPAD;
    }
    Snapshot {
        cols: cols.max(1) as u16,
        lines,
        cursor,
        modes,
    }
}

/// Builds one line: characters and runs of equal looks; trailing default blanks are dropped.
#[derive(Default)]
struct LineBuilder {
    text: String,
    runs: Vec<Run>,
}

impl LineBuilder {
    fn push(&mut self, c: char, look: Run) {
        self.text.push(c);
        match self.runs.last_mut() {
            Some(last) if Run { len: 0, ..*last } == look => last.len += 1,
            _ => self.runs.push(Run { len: 1, ..look }),
        }
    }

    /// A combining mark on the character before (no cell of its own).
    fn extend(&mut self, mark: char) {
        if self.text.len() + mark.len_utf8() <= proto::MAX_LINE - 4 {
            self.text.push(mark);
            if let Some(last) = self.runs.last_mut() {
                last.len += 1;
            }
        }
    }

    fn finish(mut self) -> Line {
        // Blanks with the default look at the end say nothing (the viewer erases the rest).
        while let (Some(' '), Some(last)) = (self.text.chars().last(), self.runs.last_mut()) {
            if last.fg != Color::Default || last.bg != Color::Default || last.flags != 0 {
                break;
            }
            self.text.pop();
            last.len -= 1;
            if last.len == 0 {
                self.runs.pop();
            }
        }
        // Runs with the default look at the end are implied.
        while self
            .runs
            .last()
            .is_some_and(|last| Run { len: 0, ..*last } == Run::default())
        {
            self.runs.pop();
        }
        Line {
            text: self.text,
            runs: self.runs,
        }
    }
}

/// A character as it may be shown: control characters as blanks.
fn clean(c: char) -> char {
    if c.is_control() || !shown(c) {
        ' '
    } else {
        c
    }
}

/// Not a direction override or isolate (they would reorder the viewer's line).
fn shown(c: char) -> bool {
    !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn color(color: TermColor) -> Color {
    match color {
        TermColor::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        TermColor::Indexed(index) => Color::Indexed(index),
        TermColor::Named(named) => match named as usize {
            index @ 0..=15 => Color::Indexed(index as u8),
            _ => match named {
                // The dim variants of the eight colours: the colour, drawn dim (see `flags`).
                NamedColor::DimBlack
                | NamedColor::DimRed
                | NamedColor::DimGreen
                | NamedColor::DimYellow
                | NamedColor::DimBlue
                | NamedColor::DimMagenta
                | NamedColor::DimCyan
                | NamedColor::DimWhite => {
                    Color::Indexed((named as usize - NamedColor::DimBlack as usize) as u8)
                }
                _ => Color::Default,
            },
        },
    }
}

fn flags(cell: Flags, fg: TermColor) -> u8 {
    let mut out = 0;
    for (flag, bit) in [
        (Flags::BOLD, proto::BOLD),
        (Flags::DIM, proto::DIM),
        (Flags::ITALIC, proto::ITALIC),
        (Flags::INVERSE, proto::INVERSE),
        (Flags::STRIKEOUT, proto::STRIKE),
    ] {
        if cell.contains(flag) {
            out |= bit;
        }
    }
    if cell.intersects(Flags::ALL_UNDERLINES) {
        out |= proto::UNDERLINE;
    }
    if let TermColor::Named(named) = fg {
        let dim = NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize;
        if dim.contains(&(named as usize)) || named == NamedColor::DimForeground {
            out |= proto::DIM;
        }
    }
    out
}

/// The `Screen` messages that bring a viewer from `before` (`None`: nothing yet) to `now`, each
/// within [`proto::SCREEN_BUDGET`]; empty when nothing changed.
pub fn updates(share: u32, before: Option<&Snapshot>, now: &Snapshot) -> Vec<Screen> {
    let reset = before.is_none_or(|before| before.cols != now.cols || before.rows() != now.rows());
    let changed: Vec<u16> = (0..now.rows())
        .filter(|&row| {
            let line = &now.lines[usize::from(row)];
            match before.filter(|_| !reset) {
                Some(before) => before.lines.get(usize::from(row)) != Some(line),
                // A cleared screen needs only the rows with something on them.
                None => !line.text.is_empty() || !line.runs.is_empty(),
            }
        })
        .collect();
    let same_rest = before.is_some_and(|b| b.cursor == now.cursor && b.modes == now.modes);
    if !reset && changed.is_empty() && same_rest {
        return Vec::new();
    }
    let head = |flags: u8| Screen {
        share,
        flags: flags
            | if now.cursor.is_some() {
                proto::SCREEN_CURSOR
            } else {
                0
            },
        cols: now.cols,
        rows: now.rows().max(1),
        cursor: now.cursor.unwrap_or_default(),
        modes: now.modes,
        lines: Vec::new(),
    };
    let mut out = vec![head(if reset { proto::SCREEN_RESET } else { 0 })];
    let mut size = 0;
    for row in changed {
        let line = &now.lines[usize::from(row)];
        let cost = 8 + line.text.len() + 9 * line.runs.len();
        if size + cost > proto::SCREEN_BUDGET && !out.last().is_some_and(|s| s.lines.is_empty()) {
            out.push(head(0));
            size = 0;
        }
        size += cost;
        if let Some(last) = out.last_mut() {
            last.lines.push((row, line.clone()));
        }
    }
    out
}

/// What a viewer has of a shared screen, and the bytes that draw it in its terminal.
#[derive(Debug, Default)]
pub struct ViewerScreen {
    cols: u16,
    rows: u16,
    lines: Vec<Line>,
    cursor: Option<(u16, u16)>,
    modes: u8,
    /// The terminal's size when it was last drawn in full (it redraws after a change).
    drawn_for: Option<(u16, u16)>,
}

impl ViewerScreen {
    /// Takes a part of an update; the bytes to write into the tab's terminal.
    pub fn apply(&mut self, screen: &Screen) -> Vec<u8> {
        let mut out = Vec::new();
        if screen.flags & proto::SCREEN_RESET != 0
            || screen.cols != self.cols
            || screen.rows != self.rows
        {
            self.cols = screen.cols;
            self.rows = screen.rows;
            self.lines = vec![Line::default(); usize::from(screen.rows)];
            // Bracketed paste on, so a paste can be told from typing (see `InputSplitter`).
            out.extend_from_slice(b"\x1b[0m\x1b[2J\x1b[?2004h");
        }
        for (row, line) in &screen.lines {
            if let Some(slot) = self.lines.get_mut(usize::from(*row)) {
                *slot = line.clone();
                draw_line(&mut out, *row, line);
            }
        }
        self.cursor = (screen.flags & proto::SCREEN_CURSOR != 0).then_some(screen.cursor);
        self.modes = screen.modes;
        self.finish(&mut out);
        out
    }

    /// Everything again (the tab's terminal changed its size and may have rewrapped it).
    pub fn redraw(&mut self, size: (u16, u16)) -> Option<Vec<u8>> {
        if self.drawn_for == Some(size) || self.lines.is_empty() {
            self.drawn_for = Some(size);
            return None;
        }
        self.drawn_for = Some(size);
        let mut out = b"\x1b[0m\x1b[2J\x1b[?2004h".to_vec();
        for (row, line) in self.lines.iter().enumerate() {
            draw_line(&mut out, row as u16, line);
        }
        self.finish(&mut out);
        Some(out)
    }

    fn finish(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(if self.modes & proto::MODE_APP_CURSOR != 0 {
            b"\x1b[?1h"
        } else {
            b"\x1b[?1l"
        });
        out.extend_from_slice(if self.modes & proto::MODE_APP_KEYPAD != 0 {
            b"\x1b="
        } else {
            b"\x1b>"
        });
        match self.cursor {
            Some((col, row)) => {
                out.extend_from_slice(format!("\x1b[{};{}H\x1b[?25h", row + 1, col + 1).as_bytes())
            }
            None => out.extend_from_slice(b"\x1b[?25l"),
        }
    }
}

/// One row: position, then each run's look and its characters, then erase the rest.
fn draw_line(out: &mut Vec<u8>, row: u16, line: &Line) {
    out.extend_from_slice(format!("\x1b[{};1H\x1b[0m", row + 1).as_bytes());
    let mut chars = line.text.chars();
    for run in &line.runs {
        out.extend_from_slice(sgr(run).as_bytes());
        for c in chars.by_ref().take(usize::from(run.len)) {
            push_char(out, c);
        }
        out.extend_from_slice(b"\x1b[0m");
    }
    for c in chars {
        push_char(out, c);
    }
    out.extend_from_slice(b"\x1b[0m\x1b[K");
}

/// A character of remote text: never a control character (the sharer cleaned them; a hostile
/// one is cleaned here again).
fn push_char(out: &mut Vec<u8>, c: char) {
    let c = clean(c);
    let mut buffer = [0; 4];
    out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
}

fn sgr(run: &Run) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (bit, code) in [
        (proto::BOLD, "1"),
        (proto::DIM, "2"),
        (proto::ITALIC, "3"),
        (proto::UNDERLINE, "4"),
        (proto::INVERSE, "7"),
        (proto::STRIKE, "9"),
    ] {
        if run.flags & bit != 0 {
            parts.push(code.into());
        }
    }
    for (color, base) in [(run.fg, 38), (run.bg, 48)] {
        match color {
            Color::Default => {}
            Color::Indexed(index) => parts.push(format!("{base};5;{index}")),
            Color::Rgb(r, g, b) => parts.push(format!("{base};2;{r};{g};{b}")),
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("\x1b[{}m", parts.join(";"))
    }
}

/// What the viewer's terminal sent: typed keys or a paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Keys(Vec<u8>),
    Paste(String),
}

const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// Splits the bytes of the viewer's terminal into keys and pastes (bracketed paste markers,
/// also when they arrive in pieces).
#[derive(Debug, Default)]
pub struct InputSplitter {
    pending: Vec<u8>,
    in_paste: bool,
}

impl InputSplitter {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Typed> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            let marker = if self.in_paste {
                PASTE_END
            } else {
                PASTE_START
            };
            if let Some(at) = find(&self.pending, marker) {
                let before: Vec<u8> = self.pending.drain(..at).collect();
                self.pending.drain(..marker.len());
                self.emit(before, &mut out);
                self.in_paste = !self.in_paste;
                continue;
            }
            // Keep a tail that may be the start of a marker; a paste waits for its end.
            if self.in_paste {
                if self.pending.len() > proto::MAX_PASTE {
                    let text: Vec<u8> = self.pending.drain(..proto::MAX_PASTE).collect();
                    self.emit(text, &mut out);
                }
                break;
            }
            // A lone Escape is a key of its own and goes at once.
            let keep = (2..marker.len())
                .rev()
                .find(|&n| self.pending.ends_with(&marker[..n]))
                .unwrap_or(0);
            let ready: Vec<u8> = self.pending.drain(..self.pending.len() - keep).collect();
            self.emit(ready, &mut out);
            break;
        }
        out
    }

    fn emit(&self, bytes: Vec<u8>, out: &mut Vec<Typed>) {
        if bytes.is_empty() {
            return;
        }
        if self.in_paste {
            out.push(Typed::Paste(String::from_utf8_lossy(&bytes).into_owned()));
        } else {
            for chunk in bytes.chunks(proto::MAX_KEYS) {
                out.push(Typed::Keys(chunk.to_vec()));
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::case::evidence::redact::Category;

    fn term(bytes: &[u8]) -> Term<alacritty_terminal::event::VoidListener> {
        let size = crate::session::GridSize {
            columns: 40,
            lines: 5,
        };
        let mut term = Term::new(
            alacritty_terminal::term::Config::default(),
            &size,
            alacritty_terminal::event::VoidListener,
        );
        let mut parser: alacritty_terminal::vte::ansi::Processor =
            alacritty_terminal::vte::ansi::Processor::new();
        parser.advance(&mut term, bytes);
        term
    }

    #[test]
    fn a_snapshot_has_text_looks_and_cursor_and_no_controls() {
        let term =
            term(b"\x1b[1;31mred\x1b[0m plain \x1b[8msecret\x1b[0m end\r\nnext \xe2\x80\xaeltr");
        let snap = snapshot(&term, None);
        assert_eq!(snap.cols, 40);
        assert_eq!(snap.rows(), 5);
        let first = &snap.lines[0];
        // Hidden text goes as blanks.
        assert_eq!(first.text, "red plain        end", "{first:?}");
        assert_eq!(first.runs[0].fg, Color::Indexed(1));
        assert_eq!(first.runs[0].flags, proto::BOLD);
        assert_eq!(first.runs[0].len, 3);
        // A direction override is dropped.
        assert_eq!(snap.lines[1].text, "next ltr");
        assert_eq!(snap.cursor, Some((8, 1)));
        assert!(snap.lines[4].text.is_empty() && snap.lines[4].runs.is_empty());
    }

    #[test]
    fn a_character_with_countless_combining_marks_goes_with_a_few() {
        let mut bytes = b"a".to_vec();
        bytes.extend("\u{301}".repeat(100_000).as_bytes());
        bytes.extend(b"b");
        let term = term(&bytes);
        let text = &snapshot(&term, None).lines[0].text;
        assert_eq!(text.chars().count(), 2 + crate::view::MAX_MARKS);
        assert!(text.starts_with('a') && text.ends_with('b'));
    }

    #[test]
    fn text_in_the_colour_of_its_background_goes_as_blanks() {
        let term = term(b"a\x1b[38;2;5;5;5;48;2;5;5;5msecret\x1b[0m b \x1b[31;41mhidden\x1b[0m c");
        let text = &snapshot(&term, None).lines[0].text;
        assert_eq!(text, "a       b        c", "{text:?}");
    }

    #[test]
    fn presentation_mode_masks_what_viewers_get() {
        let term = term(b"ssh admin@10.20.30.40 -p 22");
        let masker = Masker::new(&[Category::Ip], &[], Vec::new(), Vec::new());
        let snap = snapshot(&term, Some(&masker));
        let text = &snap.lines[0].text;
        assert!(!text.contains("10.20.30.40"), "{text}");
        assert!(text.contains("•••••••••••"), "{text}");
        // The grid does not shift: the port stays where it was.
        // (11 cells of three-byte dots instead of one-byte digits and dots)
        assert_eq!(
            text.find("-p 22"),
            Some("ssh admin@10.20.30.40 ".len() + 2 * 11)
        );
        // The bytes of the screen messages hold no trace of the address either.
        let bytes: Vec<u8> = updates(1, None, &snap)
            .into_iter()
            .flat_map(|s| proto::ShareMsg::Screen(s).encode())
            .collect();
        assert!(!bytes.windows(5).any(|w| w == b"10.20"));
    }

    #[test]
    fn updates_send_only_what_changed_and_fit_a_frame() {
        let mut a = Snapshot {
            cols: 80,
            lines: vec![Line::default(); 24],
            cursor: Some((0, 0)),
            modes: 0,
        };
        a.lines[3].text = "hello".into();
        let first = updates(9, None, &a);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].flags & proto::SCREEN_RESET, proto::SCREEN_RESET);
        assert_eq!(
            first[0].lines.len(),
            1,
            "an empty screen needs only the row with text"
        );
        assert!(updates(9, Some(&a), &a).is_empty());
        let mut b = a.clone();
        b.lines[5].text = "x".into();
        let next = updates(9, Some(&a), &b);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].flags & proto::SCREEN_RESET, 0);
        assert_eq!(next[0].lines.iter().map(|l| l.0).collect::<Vec<_>>(), [5]);
        // A full screen of long lines is split; every part fits the transport's frame.
        let mut big = Snapshot {
            cols: 1000,
            lines: vec![
                Line {
                    text: "あ".repeat(1000),
                    runs: Vec::new()
                };
                100
            ],
            cursor: None,
            modes: 0,
        };
        big.lines[0].runs.push(Run {
            len: 1,
            ..Run::default()
        });
        let parts = updates(9, None, &big);
        assert!(parts.len() > 1);
        assert_eq!(parts.iter().map(|p| p.lines.len()).sum::<usize>(), 100);
        for part in &parts {
            let bytes = proto::ShareMsg::Screen(part.clone()).encode();
            assert!(bytes.len() <= 64 * 1024, "{}", bytes.len());
            assert!(proto::ShareMsg::decode(&bytes).is_ok());
        }
    }

    #[test]
    fn the_viewer_draws_with_fixed_sequences_only() {
        let mut view = ViewerScreen::default();
        let screen = Screen {
            share: 1,
            flags: proto::SCREEN_RESET | proto::SCREEN_CURSOR,
            cols: 10,
            rows: 2,
            cursor: (2, 1),
            modes: proto::MODE_APP_CURSOR,
            lines: vec![(
                0,
                Line {
                    // A hostile sharer's escape: it arrives as a blank.
                    text: "ab\u{1b}]52;c;x\u{7}".into(),
                    runs: vec![Run {
                        len: 2,
                        fg: Color::Indexed(4),
                        bg: Color::Rgb(1, 2, 3),
                        flags: proto::BOLD,
                    }],
                },
            )],
        };
        let bytes = view.apply(&screen);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text
            .starts_with("\x1b[0m\x1b[2J\x1b[?2004h\x1b[1;1H\x1b[0m\x1b[1;38;5;4;48;2;1;2;3mab"));
        assert!(!text.contains("\x1b]"), "{text:?}");
        assert!(!text.contains('\u{7}'));
        assert!(text.ends_with("\x1b[?1h\x1b>\x1b[2;3H\x1b[?25h"));
        // A resized tab is drawn again in full, once.
        assert!(view.redraw((30, 9)).is_some());
        assert!(view.redraw((30, 9)).is_none());
        // Drawn into a real terminal it shows the text.
        let shown = term(text.as_bytes());
        let snap = snapshot(&shown, None);
        assert!(snap.lines[0].text.starts_with("ab "), "{:?}", snap.lines[0]);
    }

    #[test]
    fn pastes_are_told_from_keys_also_in_pieces() {
        let mut split = InputSplitter::default();
        assert_eq!(split.feed(b"ls\r"), [Typed::Keys(b"ls\r".to_vec())]);
        assert_eq!(split.feed(b"a\x1b[20"), [Typed::Keys(b"a".to_vec())]);
        assert_eq!(split.feed(b"0~rm -rf /\n\x1b[2"), []);
        assert_eq!(
            split.feed(b"01~\x1b[A"),
            [
                Typed::Paste("rm -rf /\n".into()),
                Typed::Keys(b"\x1b[A".to_vec())
            ]
        );
    }
}
