// SPDX-License-Identifier: GPL-3.0-or-later
//! Command blocks (`blocks.rs`) built from the OSC 133 marks the scanner (`osc133.rs`) finds
//! in program output, and from the guesses without marks (`record_estimated`), on a small
//! terminal that scrolls, is resized and cleared. After every step the blocks must keep
//! what the lookups and the drawing rely on (`Blocks::check`), and the queries (what to draw,
//! the header, the jumps, the block under a line, the texts) must stay inside the viewport,
//! the caps and their promises. The scanner must find the same marks however the stream is
//! cut.
//!
//! Input: three bytes for the grid (lines, columns, history), then the stream. Bytes
//! `0xF0..=0xFC` are steps instead of output:
//!
//! | byte | step |
//! |---|---|
//! | F0 F1 F2 | the marks A, B, C |
//! | F3 n | the mark D with exit code n |
//! | F4 F5 | a guessed prompt / command start (no marks) |
//! | F6 l c | resize |
//! | F7 n | scroll the display (n as a signed byte) |
//! | F8 | clear the history (`CSI 3 J`) |
//! | F9 n | the clock moves on n × 100 ms |
//! | FA | the queries |
//! | FB | the stream is cut here (the scanner keeps its state) |
//! | FC | Enter: the output since the last step is the line the user submitted |

use std::time::{Duration, Instant};

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

use crate::blocks::{Blocks, Estimate, State};
use crate::osc133::{Found, Scanner};
use crate::session::GridSize;

/// A smaller limit than the program's, so that the fuzzer reaches it.
const MAX_BLOCKS: usize = 24;
/// The cap of the output texts asked for.
const TEXT_CAP: usize = 4096;

struct Harness {
    term: Term<VoidListener>,
    blocks: Blocks,
    scanner: Scanner,
    parser: Processor<StdSyncHandler>,
    clock: Instant,
    /// Everything the terminal got, in order (for the scanner's check).
    stream: Vec<u8>,
    /// The marks found, with their end in `stream`.
    marks: Vec<(usize, Found)>,
}

impl Harness {
    fn new(lines: usize, columns: usize, history: usize) -> Self {
        let config = Config {
            scrolling_history: history,
            ..Config::default()
        };
        let term = Term::new(config, &GridSize { columns, lines }, VoidListener);
        let mut blocks = Blocks::default();
        blocks.set_scrollback(history);
        blocks.set_max_blocks(MAX_BLOCKS);
        Self {
            term,
            blocks,
            scanner: Scanner::new(),
            parser: Processor::new(),
            clock: Instant::now(),
            stream: Vec::new(),
            marks: Vec::new(),
        }
    }

    /// Output as the PTY tap handles it: the bytes up to the end of each mark go to the
    /// terminal, then the mark is recorded.
    fn output(&mut self, bytes: &[u8]) {
        let start = self.stream.len();
        self.stream.extend_from_slice(bytes);
        let mut done = 0;
        while let Some((end, found)) = self.scanner.scan_found(&bytes[done..]) {
            self.parser
                .advance(&mut self.term, &bytes[done..done + end]);
            done += end;
            self.marks.push((start + done, found.clone()));
            if let Found::Mark(mark) = found {
                self.blocks.record(&self.term, mark, self.clock);
                self.check();
            }
        }
        self.parser.advance(&mut self.term, &bytes[done..]);
        self.check();
    }

    fn check(&mut self) {
        self.blocks.sync(&self.term);
        if let Err(problem) = self.blocks.check() {
            panic!("{problem}");
        }
    }

    /// What the GUI asks the blocks, with what each answer promises.
    fn queries(&mut self) {
        let rows = self.term.screen_lines();
        let plan = self.blocks.plan_for(&self.term, None, None);
        let mut last = None;
        for separator in &plan.separators {
            assert!(separator.row < rows, "separator below the viewport");
            assert!(last < Some(separator.row), "separators out of order");
            last = Some(separator.row);
        }
        for marker in &plan.markers {
            assert!(marker.first_row <= marker.last_row && marker.last_row < rows);
        }
        for (row, _) in &plan.labels {
            assert!(*row < rows, "label below the viewport");
        }
        let all: Vec<_> = self.blocks.iter().cloned().collect();
        for block in &all {
            if let Some(info) = self.blocks.header_info(&self.term, block.id) {
                assert_eq!(info.id, block.id);
                assert!(info.row < rows, "header below the viewport");
                assert!(!(info.estimated && info.exit.is_some()));
            }
            if let Some((text, cut)) = self.blocks.output_text(&self.term, block.id, TEXT_CAP) {
                assert!(text.len() <= TEXT_CAP + 4, "output text over the cap");
                assert!(cut || text.len() <= TEXT_CAP);
            }
            if let Some(command) = self.blocks.command_text(&self.term, block.id) {
                assert!(
                    !command
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t'),
                    "control character in a command: {command:?}"
                );
            }
        }
        let (Some(first), Some(newest)) = (all.first(), all.last()) else {
            return;
        };
        let (low, high) = (first.prompt_line - 2, newest.prompt_line + 2);
        let step = ((high - low) / 64).max(1);
        let mut line = low;
        while line <= high {
            // The binary searches agree with a plain one over the two newest blocks that
            // start at or above the line (the older one's end may share the row).
            let plain = all
                .iter()
                .rev()
                .filter(|block| block.prompt_line <= line)
                .take(2)
                .find(|block| contains(block, line))
                .map(|block| block.id);
            let found = self.blocks.block_at(line).map(|block| block.id);
            assert_eq!(found, plain, "block at line {line}");
            for forward in [false, true] {
                if let Some((at, id)) = self.blocks.jump_target(line, forward, true) {
                    let block = self.blocks.get(id).expect("the target exists");
                    assert!(block.failed(), "a failed jump landed on {block:?}");
                    assert_eq!(block.prompt_line, at);
                    assert!(if forward { at > line } else { at < line });
                }
                if let Some((at, id)) = self.blocks.jump_target(line, forward, false) {
                    assert_eq!(self.blocks.get(id).map(|block| block.prompt_line), Some(at));
                }
            }
            line += step;
        }
        let top = self.blocks.viewport_top(&self.term);
        for from_end in [false, true] {
            let origin = self
                .blocks
                .jump_origin(top, rows, Some(newest.id), from_end);
            assert!((top..=top + rows as i64).contains(&origin));
        }
    }
}

/// Whether `line` is one of the block's lines (as `Blocks::block_at` counts them).
fn contains(block: &crate::blocks::Block, line: i64) -> bool {
    let end = match block.state() {
        State::Running => return block.prompt_line <= line,
        State::Finished => block
            .output_end
            .unwrap_or(0)
            .max(block.output_start.unwrap_or(0))
            .max(block.prompt_line + 1),
        State::Prompt => return false,
    };
    block.prompt_line <= line && line < end
}

/// The marks the scanner finds in `stream` when it gets it in pieces of `piece` bytes.
fn marks_in_pieces(stream: &[u8], piece: usize) -> Vec<(usize, Found)> {
    let mut scanner = Scanner::new();
    let mut marks = Vec::new();
    let mut start = 0;
    for chunk in stream.chunks(piece.max(1)) {
        let mut done = 0;
        while let Some((end, found)) = scanner.scan_found(&chunk[done..]) {
            done += end;
            marks.push((start + done, found));
        }
        start += chunk.len();
    }
    marks
}

pub fn blocks(data: &[u8]) {
    let [lines, columns, history, rest @ ..] = data else {
        return;
    };
    let size =
        |lines: u8, columns: u8| (2 + usize::from(lines) % 23, 2 + usize::from(columns) % 99);
    let (lines, columns) = size(*lines, *columns);
    let mut h = Harness::new(lines, columns, usize::from(*history) % 65);
    let mut pending: Vec<u8> = Vec::new();
    let mut bytes = rest.iter().copied();
    while let Some(byte) = bytes.next() {
        if !(0xF0..=0xFC).contains(&byte) {
            pending.push(byte);
            continue;
        }
        let typed = String::from_utf8_lossy(&pending).into_owned();
        h.output(&std::mem::take(&mut pending));
        match byte {
            0xF0 => h.output(b"\x1b]133;A\x07"),
            0xF1 => h.output(b"\x1b]133;B\x07"),
            0xF2 => h.output(b"\x1b]133;C\x07"),
            0xF3 => {
                let exit = bytes.next().unwrap_or(0);
                h.output(format!("\x1b]133;D;{exit}\x07").as_bytes());
            }
            0xF4 | 0xF5 => {
                let estimate = if byte == 0xF4 {
                    Estimate::Prompt
                } else {
                    Estimate::Command
                };
                h.blocks.record_estimated(&h.term, estimate, h.clock);
                h.check();
            }
            0xF6 => {
                let (lines, columns) = size(bytes.next().unwrap_or(0), bytes.next().unwrap_or(0));
                h.term.resize(GridSize { columns, lines });
                h.check();
            }
            0xF7 => {
                let delta = bytes.next().unwrap_or(0) as i8;
                h.term.scroll_display(Scroll::Delta(i32::from(delta)));
                h.check();
            }
            0xF8 => h.output(b"\x1b[3J"),
            0xF9 => {
                let tenths = u64::from(bytes.next().unwrap_or(0));
                h.clock += Duration::from_millis(tenths * 100);
            }
            0xFA => h.queries(),
            0xFC => h.blocks.note_submitted(Some(&typed)),
            // 0xFB: only the cut.
            _ => {}
        }
    }
    h.output(&pending);
    h.queries();
    // Cut anywhere, the scanner finds the same marks at the same places.
    let whole = marks_in_pieces(&h.stream, h.stream.len());
    assert_eq!(h.marks, whole, "the cuts changed the marks");
    assert_eq!(marks_in_pieces(&h.stream, 1), whole, "byte by byte");
}
