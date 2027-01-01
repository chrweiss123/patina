// SPDX-License-Identifier: GPL-3.0-or-later
//! Search in the terminal content including the scrollback: matches, search
//! bar state and its rendering.
//!
//! Only literal text is searched across the grid cells (no regular
//! expressions), so input cannot trigger anything and the running time stays
//! bounded. Soft-wrapped rows are joined into logical lines first, so a match
//! may continue on the next row.
//!
//! New output is not searched from scratch: the history rows never change, so
//! the result for them is reused (moved by the number of rows that scrolled in)
//! and only the new rows and the screen are searched again, see [`Mark`]. What
//! cannot be told for sure (resize, cleared history, other screen, too much new
//! output) is searched completely. Searches are also paced ([`Pacer`]): a flood of
//! output is searched at most every 100 ms, and less often if a scan is expensive.

use crate::present_view::{text, text_input};
use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, Rgb};

use crate::colors;
use crate::fonts;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind};
use crate::theme::{self, dim, ButtonKind};
use crate::tip;
use iced::widget::{button, container, row};
use iced::{Element, Length};
use std::time::{Duration, Instant};

/// Longest search query in characters (bounds the work per row).
pub const MAX_QUERY_CHARS: usize = 128;
/// No more matches are collected beyond this.
pub const MAX_MATCHES: usize = 10_000;
/// Soft-wrapped rows are joined up to about this many cells; a longer logical
/// line is split into pieces of this size, so one huge line stays cheap.
pub const MAX_JOINED_CELLS: usize = 4096;
/// Rows above the active match that are compared to find it again after output.
const CONTEXT_ROWS: i32 = 3;
/// At most this many candidates are compared when looking for the active match again.
const MAX_CANDIDATES: usize = 256;

/// A grid position: line (history is negative) and column.
/// Ordered like the text: by line, then by column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: i32,
    pub col: usize,
}

impl Pos {
    pub const fn new(line: i32, col: usize) -> Self {
        Self { line, col }
    }
}

/// A match from `start` to `end` (both inclusive). On a soft-wrapped line the
/// two may lie on different rows; everything between them in reading order belongs to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: Pos,
    pub end: Pos,
}

/// Kind of highlight for a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchKind {
    Normal,
    Active,
}

/// Colors (foreground, background) of a match cell.
pub fn match_colors(palette: &colors::Palette, kind: MatchKind, fg: Rgb) -> (Rgb, Rgb) {
    match kind {
        MatchKind::Normal => (fg, palette.search_match),
        // Dark text on copper (contrast checked in colors.rs: `selection_and_search_keep_text_readable`).
        MatchKind::Active => (palette.background, palette.search_match_active),
    }
}

/// A displayable cell of a logical line (without placeholders for wide characters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineCell {
    pub c: char,
    /// Grid line of the cell.
    pub line: i32,
    /// First column of the cell.
    pub col: usize,
    /// Occupied columns (2 for wide characters).
    pub width: usize,
}

impl LineCell {
    /// Position of the first column of the cell.
    pub fn first(&self) -> Pos {
        Pos::new(self.line, self.col)
    }

    /// Position of the last column of the cell (the right half of a wide character).
    pub fn last(&self) -> Pos {
        Pos::new(self.line, self.col + self.width - 1)
    }
}

/// How far apart two true colours may be in each channel and still look the same.
const SAME_COLOUR_CHANNEL: u8 = 4;

/// Whether the cell's character does not show: hidden (SGR 8), or drawn in the colour of its
/// own background (the same colour value, or two true colours that differ by at most
/// [`SAME_COLOUR_CHANNEL`] in each channel). A dim cell is drawn in a darker colour that may
/// show, so it counts as shown. One colour in two spellings is the same colour (`ESC[31m` on
/// `ESC[48;5;1m`, `ESC[38;5;196m` on a true red); colours that only resolve to the same through
/// the palette (`ESC[30m` on a true black) are not looked at.
pub(crate) fn not_shown(cell: &Cell) -> bool {
    if cell.flags.contains(Flags::HIDDEN) {
        return true;
    }
    if cell.flags.contains(Flags::DIM) {
        return false;
    }
    match (fixed_colour(cell.fg), fixed_colour(cell.bg)) {
        (Color::Spec(fg), Color::Spec(bg)) => {
            fg.r.abs_diff(bg.r) <= SAME_COLOUR_CHANNEL
                && fg.g.abs_diff(bg.g) <= SAME_COLOUR_CHANNEL
                && fg.b.abs_diff(bg.b) <= SAME_COLOUR_CHANNEL
        }
        (fg, bg) => fg == bg,
    }
}

/// `color` in the one spelling every palette agrees on: the 16 ANSI colours by their number
/// (named or indexed), the other 240 indexed colours as their fixed value.
fn fixed_colour(color: Color) -> Color {
    match color {
        Color::Named(named) if (named as usize) < 16 => Color::Indexed(named as u8),
        Color::Indexed(index) if index >= 16 => {
            // Looked at for every cell of a search: no lock, no table per call. The cube and the
            // grey ramp do not depend on the palette.
            static NONE: std::sync::LazyLock<alacritty_terminal::term::color::Colors> =
                std::sync::LazyLock::new(Default::default);
            Color::Spec(colors::rgb_for_index_in(
                colors::palette_of(colors::Scheme::PatinaDark),
                usize::from(index),
                &NONE,
            ))
        }
        other => other,
    }
}

/// Appends the cells of a grid row; empty cells become spaces, and so do those that do not
/// show ([`not_shown`]: SGR 8, or in the background colour) and those an image covers: what is
/// not shown is not found by the search, not part of a URL and not part of a link's text.
/// Spacers of wide characters are skipped, also the one at the end of a row whose wide
/// character moved to the next row.
fn push_row_cells(grid: &Grid<Cell>, line: i32, out: &mut Vec<LineCell>) {
    let row = &grid[Line(line)];
    for col in 0..grid.columns() {
        let cell = &row[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let c = if cell.c == '\0' || not_shown(cell) || under_image(cell) {
            ' '
        } else {
            cell.c
        };
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        out.push(LineCell {
            c,
            line,
            col,
            width,
        });
    }
}

/// Whether an image covers the cell (its text is not shown).
pub(crate) fn under_image(cell: &Cell) -> bool {
    cell.extra.is_some()
        && cell
            .hyperlink()
            .is_some_and(|link| crate::graphics::is_image_uri(link.uri()))
}

/// Does the row continue on the next one (soft wrap)? The terminal marks this
/// on the last cell of the row.
pub(crate) fn wraps(grid: &Grid<Cell>, line: i32) -> bool {
    let columns = grid.columns();
    columns > 0
        && grid[Line(line)][Column(columns - 1)]
            .flags
            .contains(Flags::WRAPLINE)
}

/// How many rows one piece of a logical line has at most.
fn rows_per_piece(grid: &Grid<Cell>) -> i32 {
    (MAX_JOINED_CELLS / grid.columns().max(1)).max(1) as i32
}

/// Last row of the piece that starts at row `first`.
fn piece_end(grid: &Grid<Cell>, first: i32) -> i32 {
    let (rows, bottom) = (rows_per_piece(grid), grid.bottommost_line().0);
    let mut last = first;
    while last < bottom && last - first + 1 < rows && wraps(grid, last) {
        last += 1;
    }
    last
}

/// The rows (first, last) of the logical line piece that contains row `line`.
/// Gives the same pieces as [`pieces`], which walks the grid from the top.
pub fn piece_containing(grid: &Grid<Cell>, line: i32) -> (i32, i32) {
    let top = grid.topmost_line().0;
    // Back to the start of the logical line; one flag per row, so this stays cheap.
    let mut start = line;
    while start > top && wraps(grid, start - 1) {
        start -= 1;
    }
    let rows = rows_per_piece(grid);
    let first = start + (line - start) / rows * rows;
    (first, piece_end(grid, first))
}

/// All logical line pieces (first, last row) of the grid, from top to bottom.
#[cfg(test)]
fn pieces(grid: &Grid<Cell>) -> impl Iterator<Item = (i32, i32)> + '_ {
    pieces_from(grid, grid.topmost_line().0)
}

/// The logical line pieces from the one that starts at row `first` down to the bottom.
fn pieces_from(grid: &Grid<Cell>, first: i32) -> impl Iterator<Item = (i32, i32)> + '_ {
    let bottom = grid.bottommost_line().0;
    let mut next = first;
    std::iter::from_fn(move || {
        (next <= bottom).then(|| {
            let first = next;
            let last = piece_end(grid, first);
            next = last + 1;
            (first, last)
        })
    })
}

/// Appends the cells of rows `first..=last` as one line, without trailing blanks.
fn push_joined_cells(grid: &Grid<Cell>, first: i32, last: i32, out: &mut Vec<LineCell>) {
    let start = out.len();
    for line in first..=last {
        push_row_cells(grid, line, out);
    }
    let used = out[start..]
        .iter()
        .rposition(|cell| cell.c != ' ')
        .map_or(0, |i| i + 1);
    out.truncate(start + used);
}

/// The cells of rows `first..=last` joined into one line, without trailing blanks.
pub fn joined_cells(grid: &Grid<Cell>, first: i32, last: i32) -> Vec<LineCell> {
    let mut cells = Vec::new();
    push_joined_cells(grid, first, last, &mut cells);
    cells
}

/// Normalizes letter case for comparison.
fn fold(c: char, case_sensitive: bool) -> char {
    if case_sensitive {
        c
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

/// The query as it is compared: case folded if needed.
struct Needle {
    chars: Vec<char>,
    case_sensitive: bool,
}

impl Needle {
    /// `None` for an empty query (nothing to search).
    fn new(query: &str, case_sensitive: bool) -> Option<Self> {
        let chars: Vec<char> = query
            .chars()
            .take(MAX_QUERY_CHARS)
            .map(|c| fold(c, case_sensitive))
            .collect();
        (!chars.is_empty()).then_some(Self {
            chars,
            case_sensitive,
        })
    }
}

/// Appends the matches of the pieces from row `first` (which must start a piece)
/// on; stops after the first piece for which `stop(last row of the piece)` holds.
/// Gives `(stopped at the limit, last row scanned)`; the limit is `limit` matches
/// for `found` as a whole.
fn scan(
    grid: &Grid<Cell>,
    first: i32,
    needle: &Needle,
    found: &mut Vec<Match>,
    limit: usize,
    mut stop: impl FnMut(i32) -> bool,
) -> (bool, i32) {
    // Buffers reused for every logical line.
    let (mut cells, mut hay) = (Vec::new(), Vec::new());
    let n = needle.chars.len();
    let mut scanned = first - 1;
    for (first, last) in pieces_from(grid, first) {
        cells.clear();
        push_joined_cells(grid, first, last, &mut cells);
        hay.clear();
        hay.extend(cells.iter().map(|cell| fold(cell.c, needle.case_sensitive)));
        let mut i = 0;
        while i + n <= hay.len() {
            if hay[i..i + n] == needle.chars[..] {
                if found.len() >= limit {
                    return (true, scanned);
                }
                found.push(Match {
                    start: cells[i].first(),
                    end: cells[i + n - 1].last(),
                });
                i += n;
            } else {
                i += 1;
            }
        }
        scanned = last;
        if stop(last) {
            break;
        }
    }
    (false, scanned)
}

/// All matches of `query` in the whole grid (history and screen), sorted and
/// non-overlapping. Second value: `true` if it stopped at [`MAX_MATCHES`].
pub fn find_all<T>(term: &Term<T>, query: &str, case_sensitive: bool) -> (Vec<Match>, bool) {
    find_limited(term, query, case_sensitive, MAX_MATCHES)
}

/// Like [`find_all`], with at most `limit` matches.
pub fn find_limited<T>(
    term: &Term<T>,
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> (Vec<Match>, bool) {
    let mut found = Vec::new();
    let Some(needle) = Needle::new(query, case_sensitive) else {
        return (found, false);
    };
    let grid = term.grid();
    let (truncated, _) = scan(
        grid,
        grid.topmost_line().0,
        &needle,
        &mut found,
        limit,
        |_| false,
    );
    (found, truncated)
}

/// The text around a match for a list of matches: at most `chars` characters of its logical
/// line, the match as early as fits after some text before it (an ellipsis first when that
/// text is cut). Control, bidirectional and
/// other invisible characters are left out; the range is where the match is in the text (in
/// characters).
pub fn preview<T>(term: &Term<T>, found: &Match, chars: usize) -> (String, std::ops::Range<usize>) {
    let grid = term.grid();
    let (first, last) = piece_containing(grid, found.start.line);
    let cells = joined_cells(grid, first, last);
    let start = cells
        .iter()
        .position(|cell| cell.first() == found.start)
        .unwrap_or(0);
    let end = cells
        .iter()
        .position(|cell| cell.last() == found.end)
        .map_or(cells.len(), |index| index + 1)
        .max(start);
    let shown = |cell: &&LineCell| cell.c == ' ' || !crate::cleantext::is_hidden(cell.c);
    let found_chars: Vec<char> = cells[start..end]
        .iter()
        .filter(shown)
        .map(|cell| cell.c)
        .collect();
    // Some text before the match, the rest after it.
    let before_room = chars.saturating_sub(found_chars.len()) / 3;
    let mut text: Vec<char> = cells[..start]
        .iter()
        .rev()
        .filter(shown)
        .take(before_room + 1)
        .map(|cell| cell.c)
        .collect();
    // More text before than shown: an ellipsis says so.
    let cut = before_room > 0 && text.len() > before_room;
    text.truncate(before_room);
    text.reverse();
    let leading = text.iter().take_while(|c| c.is_whitespace()).count();
    text.drain(..leading);
    if cut {
        text.insert(0, '…');
    }
    let match_start = text.len();
    text.extend(found_chars);
    let match_end = text.len();
    let room = chars.saturating_sub(text.len());
    text.extend(
        cells[end..]
            .iter()
            .filter(shown)
            .take(room)
            .map(|cell| cell.c),
    );
    text.truncate(chars);
    while text.len() > match_end && text.last().is_some_and(|c| c.is_whitespace()) {
        text.pop();
    }
    let match_end = match_end.min(text.len());
    (
        text.into_iter().collect(),
        match_start.min(match_end)..match_end,
    )
}

/// A match as a search over all panes found it, to find it again when its pane's search
/// opens on it later (the output may have moved on meanwhile).
#[derive(Clone)]
pub struct Spot {
    anchor: Anchor,
}

impl std::fmt::Debug for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spot")
            .field("found", &self.anchor.found)
            .finish()
    }
}

impl Spot {
    /// Remembers `found` with the text of its own rows only (cheap for many matches).
    pub fn take<T>(term: &Term<T>, found: Match) -> Self {
        let grid = term.grid();
        let rows = (found.start.line..=found.end.line)
            .map(|line| row_text(grid, line))
            .collect();
        Self {
            anchor: Anchor {
                found,
                history: term.history_size(),
                first: found.start.line,
                rows,
            },
        }
    }

    #[cfg(test)]
    pub fn found(&self) -> Match {
        self.anchor.found
    }
}

/// Scrolls so the match is visible (centered if it was not visible before).
pub fn reveal<T: EventListener>(term: &mut Term<T>, found: &Match) {
    let offset = term.grid().display_offset() as i32;
    let screen = term.screen_lines() as i32;
    let row = found.start.line + offset;
    if (0..screen).contains(&row) {
        return;
    }
    let history = term.history_size() as i32;
    let target = (screen / 2 - found.start.line).clamp(0, history);
    term.scroll_display(Scroll::Delta(target - offset));
}

/// The characters of a grid row as stored.
fn row_text(grid: &Grid<Cell>, line: i32) -> Vec<char> {
    let row = &grid[Line(line)];
    (0..grid.columns()).map(|col| row[Column(col)].c).collect()
}

/// Where the active match was, to find it again after new output.
///
/// When `k` new lines scroll in, every grid line number drops by `k`. While the
/// history is not full, it grows by exactly `k`. Once it is full it keeps its
/// size (the oldest lines are dropped), so only `k >= growth` is known; then the
/// text of the match's rows and of a few rows above them decides which candidate
/// is the same match. Content that repeats exactly (same rows over and over) can
/// still be ambiguous; then the smallest fitting shift wins.
#[derive(Clone)]
struct Anchor {
    found: Match,
    /// `history_size()` when the anchor was taken.
    history: usize,
    /// Grid line of `rows[0]`.
    first: i32,
    /// Text of up to [`CONTEXT_ROWS`] rows above the match and of the match's own rows.
    rows: Vec<Vec<char>>,
}

impl Anchor {
    fn take<T>(term: &Term<T>, found: Match) -> Self {
        let grid = term.grid();
        let first = (found.start.line - CONTEXT_ROWS).max(grid.topmost_line().0);
        let rows = (first..=found.end.line)
            .map(|line| row_text(grid, line))
            .collect();
        Self {
            found,
            history: term.history_size(),
            first,
            rows,
        }
    }

    /// Does the grid show the remembered rows `shift` lines higher up? Rows that
    /// have meanwhile left the top of the history are not compared.
    fn fits(&self, grid: &Grid<Cell>, shift: i32) -> bool {
        let (top, bottom) = (grid.topmost_line().0, grid.bottommost_line().0);
        self.rows.iter().zip(self.first..).all(|(text, line)| {
            let line = line - shift;
            line < top || (line <= bottom && row_text(grid, line) == *text)
        })
    }

    /// Index of the remembered match in `matches` (found again in `term`).
    fn locate<T>(&self, matches: &[Match], term: &Term<T>) -> Option<usize> {
        let grid = term.grid();
        let old = self.found;
        let min_shift = term.history_size().saturating_sub(self.history) as i32;
        let rows = old.end.line - old.start.line;
        // Candidates from the bottom up, that is with growing shift; the first one
        // whose rows look the same wins.
        let latest = Pos::new(old.start.line - min_shift, old.start.col);
        let end = matches.partition_point(|m| m.start <= latest);
        matches[..end]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, m)| {
                m.start.col == old.start.col
                    && m.end.col == old.end.col
                    && m.end.line - m.start.line == rows
            })
            .take(MAX_CANDIDATES)
            .find(|(_, m)| self.fits(grid, old.start.line - m.start.line))
            .map(|(i, _)| i)
    }
}

/// Fewest time between two scans; with output coming in steadily the matches
/// are up to this old (a quiet moment before output gets a scan right away).
pub const MIN_GAP: Duration = Duration::from_millis(100);
/// A scan may take about 1/8 of the time: after an expensive one the next waits longer.
const COST_FACTOR: u32 = 8;
/// The longest wait between two scans, however expensive they are.
const MAX_GAP: Duration = Duration::from_secs(2);
/// How often the app checks whether a pending scan is due.
pub const TICK: Duration = Duration::from_millis(50);

/// Decides when new output is searched. Scanning at every wakeup costs most when
/// output floods in; since only the final state matters, bursts are merged: a scan
/// runs right away after a quiet period, later ones at most every [`MIN_GAP`] and
/// never more often than 1/[`COST_FACTOR`] of the time (measured from the previous scan).
#[derive(Clone, Copy, Debug, Default)]
pub struct Pacer {
    /// Output has arrived that the matches do not reflect yet.
    dirty: bool,
    /// The next scan may not start before this.
    not_before: Option<Instant>,
}

impl Pacer {
    /// New output.
    pub fn output(&mut self) {
        self.dirty = true;
    }

    /// Is there output waiting to be searched?
    pub fn pending(&self) -> bool {
        self.dirty
    }

    /// Should the scan run now?
    pub fn due(&self, now: Instant) -> bool {
        self.dirty && self.not_before.is_none_or(|at| now >= at)
    }

    /// A scan (of everything so far) took from `started` until `finished`.
    pub fn scanned(&mut self, started: Instant, finished: Instant) {
        let cost = finished.saturating_duration_since(started);
        self.dirty = false;
        self.not_before = Some(finished + (cost * COST_FACTOR).clamp(MIN_GAP, MAX_GAP));
    }
}

/// A row of the grid as the last scan saw it: where it lives in memory (history
/// rows are never modified, and the grid reuses a row's storage only after dropping
/// it from the top of the history, which tells how far the content has moved) and a
/// hash of its content (to notice storage that was reused).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Probe {
    pub(crate) line: i32,
    id: usize,
    hash: u64,
}

impl Probe {
    /// The row at grid line `line` as it is now.
    pub(crate) fn at(grid: &Grid<Cell>, line: i32) -> Self {
        Self {
            line,
            id: row_id(grid, line),
            hash: row_hash(grid, line),
        }
    }

    /// Whether the row at grid line `line` is this one: the same storage, the same content.
    pub(crate) fn matches(&self, grid: &Grid<Cell>, line: i32) -> bool {
        row_id(grid, line) == self.id && row_hash(grid, line) == self.hash
    }
}

/// Probes of a few rows spread over the history (`history` rows), the newest (line -1)
/// first; none without history.
pub(crate) fn history_probes(grid: &Grid<Cell>, history: usize) -> Vec<Probe> {
    if history == 0 {
        return Vec::new();
    }
    let mut backs: Vec<usize> = (0..PROBES)
        .map(|i| (history * i).div_ceil(PROBES - 1).max(1))
        .collect();
    backs.dedup();
    backs
        .into_iter()
        .filter(|&back| back <= history)
        .map(|back| Probe::at(grid, -(back as i32)))
        .collect()
}

/// The first of `lines` that holds the row of `probe` now.
pub(crate) fn find_moved(
    grid: &Grid<Cell>,
    probe: &Probe,
    mut lines: impl Iterator<Item = i32>,
) -> Option<i32> {
    lines.find(|&line| probe.matches(grid, line))
}

/// The identity of a row's storage.
pub(crate) fn row_id(grid: &Grid<Cell>, line: i32) -> usize {
    &grid[Line(line)][Column(0)] as *const Cell as usize
}

/// FNV-1a over characters and attributes of a row.
pub(crate) fn row_hash(grid: &Grid<Cell>, line: i32) -> u64 {
    prefix_hash(grid, line, grid.columns())
}

/// FNV-1a over characters and attributes of the first `cells` cells of a row.
pub(crate) fn prefix_hash(grid: &Grid<Cell>, line: i32, cells: usize) -> u64 {
    let row = &grid[Line(line)];
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for col in 0..cells.min(grid.columns()) {
        let cell = &row[Column(col)];
        for part in [u64::from(cell.c), u64::from(cell.flags.bits())] {
            hash = (hash ^ part).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// How many rows of the history are remembered as probes.
const PROBES: usize = 5;

/// What the last scan looked at; the next one compares the grid with it to find
/// out which part of the old result is still valid.
#[derive(Clone, Debug)]
struct Mark {
    columns: usize,
    screen_lines: usize,
    alt_screen: bool,
    /// `history_size()` at the time.
    history: usize,
    /// A few history rows, the newest (line -1) first.
    probes: Vec<Probe>,
}

/// What a new scan has to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// Everything from the top.
    Full,
    /// The old result is valid for the old history: its lines have moved up by
    /// `shift` rows. Search again from row `from`, and from the top through row
    /// `head_end` (the first logical line, which lost its beginning to the history limit).
    Incremental {
        shift: i32,
        from: i32,
        head_end: Option<i32>,
    },
}

impl Mark {
    fn take<T>(term: &Term<T>) -> Self {
        let grid = term.grid();
        let history = term.history_size();
        let probes = history_probes(grid, history);
        Self {
            columns: grid.columns(),
            screen_lines: term.screen_lines(),
            alt_screen: term.mode().contains(TermMode::ALT_SCREEN),
            history,
            probes,
        }
    }

    /// Compares the grid with what was seen. History rows never change, so if the
    /// newest one is still there (at line `-1 - shift`), everything up to it kept its
    /// content and just moved; probes in between and their content confirm that.
    fn plan<T>(&self, term: &Term<T>) -> Plan {
        let grid = term.grid();
        let history = term.history_size();
        let same_shape = self.columns == grid.columns()
            && self.screen_lines == term.screen_lines()
            && self.alt_screen == term.mode().contains(TermMode::ALT_SCREEN);
        if !same_shape || self.history == 0 || history < self.history {
            return Plan::Full;
        }
        let newest = self.probes[0];
        debug_assert_eq!(newest.line, -1);
        // At least as many rows moved into the history as it has grown by.
        let growth = history - self.history;
        let Some(found) = find_moved(grid, &newest, (growth..history).map(|k| -1 - k as i32))
        else {
            return Plan::Full;
        };
        let shift = newest.line - found;
        let top = grid.topmost_line().0;
        for probe in &self.probes {
            let line = probe.line - shift;
            // Probes at the top may have left the history in the meantime.
            if line >= top && !probe.matches(grid, line) {
                return Plan::Full;
            }
        }
        // A row that fell off the top may have been the beginning of the first line.
        let head_end = (shift as usize > growth).then(|| logical_line_end(grid, top));
        let from = piece_containing(grid, -shift).0;
        match head_end {
            Some(end) if end >= from => Plan::Full,
            _ => Plan::Incremental {
                shift,
                from,
                head_end,
            },
        }
    }
}

/// Last row of the logical line (all its soft-wrapped rows) that starts at row `first`.
fn logical_line_end(grid: &Grid<Cell>, first: i32) -> i32 {
    let bottom = grid.bottommost_line().0;
    let mut last = first;
    while last < bottom && wraps(grid, last) {
        last += 1;
    }
    last
}

/// State of a pane's search bar.
pub struct SearchState {
    /// Identifier of the input field (for focus).
    pub id: iced::widget::Id,
    pub query: String,
    pub case_sensitive: bool,
    pub matches: Vec<Match>,
    /// Index of the current match in `matches`.
    pub current: Option<usize>,
    /// Incomplete because of the upper limit.
    truncated: bool,
    /// Scroll position when opened; restored on close.
    saved_offset: usize,
    /// The current match as it was last seen, to follow it when the output scrolls.
    anchor: Option<Anchor>,
    /// The grid as the last scan saw it (for scanning only what changed).
    mark: Option<Mark>,
    /// When new output is searched.
    pacer: Pacer,
}

impl SearchState {
    pub fn new(saved_offset: usize) -> Self {
        Self {
            id: iced::widget::Id::unique(),
            query: String::new(),
            case_sensitive: false,
            matches: Vec::new(),
            current: None,
            truncated: false,
            saved_offset,
            anchor: None,
            mark: None,
            pacer: Pacer::default(),
        }
    }

    /// New input: searches again and jumps to the first match from the visible top edge.
    pub fn set_query<T: EventListener>(&mut self, query: &str, term: &mut Term<T>) {
        self.query = query.chars().take(MAX_QUERY_CHARS).collect();
        self.recompute(term, false);
        let top = -(term.grid().display_offset() as i32);
        self.current = if self.matches.is_empty() {
            None
        } else {
            // First match from the top edge, otherwise the last (most recent) one before it.
            Some(
                self.matches
                    .iter()
                    .position(|m| m.start.line >= top)
                    .unwrap_or(self.matches.len() - 1),
            )
        };
        self.reveal_current(term);
        self.remember(term);
    }

    /// Searches for `query` and makes the match `spot` the current one: where it is now, if
    /// the output moved on since it was found; else the match nearest to where it was; else
    /// as `set_query` would choose.
    pub fn open_at<T: EventListener>(
        &mut self,
        query: &str,
        case_sensitive: bool,
        spot: &Spot,
        term: &mut Term<T>,
    ) {
        self.case_sensitive = case_sensitive;
        self.set_query(query, term);
        if self.matches.is_empty() {
            return;
        }
        let shift = term.history_size().saturating_sub(spot.anchor.history) as i32;
        let wanted = spot.anchor.found.start.line - shift;
        let nearest = self
            .matches
            .iter()
            .enumerate()
            .min_by_key(|(_, m)| (m.start.line - wanted).abs())
            .map(|(index, _)| index);
        self.current = spot
            .anchor
            .locate(&self.matches, term)
            .or(nearest)
            .or(self.current);
        self.reveal_current(term);
        self.remember(term);
    }

    /// Toggles case sensitivity and searches again.
    pub fn toggle_case<T: EventListener>(&mut self, term: &mut Term<T>) {
        self.case_sensitive = !self.case_sensitive;
        let query = self.query.clone();
        self.set_query(&query, term);
    }

    /// Jumps to the next (`forward`) or previous match; wraps around at the end.
    pub fn step<T: EventListener>(&mut self, forward: bool, term: &mut Term<T>) {
        // Navigation works on current results, not on those from before the last output.
        if self.pacer.pending() {
            self.refresh(term);
        }
        let count = self.matches.len();
        if count == 0 {
            return;
        }
        self.current = Some(match (self.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(i), true) => (i + 1) % count,
            (Some(i), false) => (i + count - 1) % count,
        });
        self.reveal_current(term);
        self.remember(term);
    }

    /// New output in the pane. `true` if the matches are to be updated right away
    /// with [`Self::refresh`] (after a quiet period); otherwise a later [`Self::due`]
    /// says when (see [`Pacer`]). Needs no terminal, so the caller locks it only for a scan.
    #[must_use]
    pub fn output(&mut self, now: Instant) -> bool {
        self.pacer.output();
        self.pacer.due(now)
    }

    /// New output in a pane nobody looks at: only noted, searched when the tab is shown again.
    pub fn output_unseen(&mut self) {
        self.pacer.output();
    }

    /// Is it time to search the pending output with [`Self::refresh`]?
    pub fn due(&self, now: Instant) -> bool {
        self.pacer.due(now)
    }

    /// Lets the next scan wait as if the last one had finished at `at`.
    #[cfg(test)]
    pub(crate) fn hold_scans_until(&mut self, at: Instant) {
        self.pacer.scanned(at, at);
    }

    /// Is output waiting to be searched (a timer is needed)?
    pub fn pending(&self) -> bool {
        self.pacer.pending()
    }

    /// Updates the matches after new output. The current match follows its text
    /// when lines scroll in (see [`Anchor`]); if it cannot be found again, the index is kept.
    pub fn refresh<T>(&mut self, term: &Term<T>) {
        let fallback = self.current.unwrap_or(0);
        let old = self.current.and_then(|i| self.matches.get(i)).copied();
        let anchor = self.anchor.take();
        let shift = self.recompute(term, true);
        let count = self.matches.len();
        self.current = (count > 0).then(|| {
            // Known how far the lines moved: the match is where it was, moved by that.
            shift
                .zip(old)
                .and_then(|(shift, old)| {
                    let at = Pos::new(old.start.line - shift, old.start.col);
                    let i = self.matches.partition_point(|m| m.start < at);
                    (self.matches.get(i)?.start == at).then_some(i)
                })
                .or_else(|| anchor.and_then(|anchor| anchor.locate(&self.matches, term)))
                .unwrap_or_else(|| fallback.min(count - 1))
        });
        self.remember(term);
    }

    /// Updates the matches after a resize, which rewraps and renumbers all lines.
    /// The matches keep their order and can only get lost at the top (when the
    /// full history drops lines), so the current match keeps its distance from the last one.
    pub fn reflowed<T>(&mut self, term: &Term<T>) {
        let (old_count, old_truncated) = (self.matches.len(), self.truncated);
        let old = self.current;
        self.recompute(term, false);
        let count = self.matches.len();
        self.current = (count > 0).then(|| match old {
            // Counting from the end is only meaningful if both lists are complete.
            Some(i) if !old_truncated && !self.truncated => count.saturating_sub(old_count - i),
            Some(i) => i.min(count - 1),
            None => 0,
        });
        self.remember(term);
    }

    /// Restores the scroll position from before the search.
    pub fn restore_position<T: EventListener>(&self, term: &mut Term<T>) {
        let offset = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(self.saved_offset as i32 - offset));
    }

    /// Searches again. With `incremental` only what changed since the last scan
    /// is searched, if that can be told (see [`Mark`]); the result is the same as
    /// a complete search. Gives how many rows the old matches moved up, if they were reused.
    fn recompute<T>(&mut self, term: &Term<T>, incremental: bool) -> Option<i32> {
        let started = Instant::now();
        let needle = Needle::new(&self.query, self.case_sensitive);
        let plan = match (&needle, &self.mark) {
            (Some(_), Some(mark)) if incremental && !self.truncated => mark.plan(term),
            _ => Plan::Full,
        };
        let shift = match (plan, needle) {
            (
                Plan::Incremental {
                    shift,
                    from,
                    head_end,
                },
                Some(needle),
            ) => {
                self.scan_changes(term, &needle, shift, from, head_end);
                Some(shift)
            }
            _ => {
                (self.matches, self.truncated) = find_all(term, &self.query, self.case_sensitive);
                None
            }
        };
        self.mark = Some(Mark::take(term));
        self.pacer.scanned(started, Instant::now());
        shift
    }

    /// The old matches that lie in rows that cannot have changed, moved up by
    /// `shift`, plus new ones from the head (the first logical line, through row
    /// `head_end`, if any) and from row `from` down.
    fn scan_changes<T>(
        &mut self,
        term: &Term<T>,
        needle: &Needle,
        shift: i32,
        from: i32,
        head_end: Option<i32>,
    ) {
        let grid = term.grid();
        let mut found = Vec::new();
        let mut truncated = false;
        let keep_after = match head_end {
            Some(end) => {
                truncated = scan(
                    grid,
                    grid.topmost_line().0,
                    needle,
                    &mut found,
                    MAX_MATCHES,
                    |last| last >= end,
                )
                .0;
                end
            }
            None => grid.topmost_line().0 - 1,
        };
        if !truncated {
            let moved = |m: &Match| Match {
                start: Pos::new(m.start.line - shift, m.start.col),
                end: Pos::new(m.end.line - shift, m.end.col),
            };
            let first = self
                .matches
                .partition_point(|m| m.start.line - shift <= keep_after);
            let end = self.matches.partition_point(|m| m.end.line - shift < from);
            found.extend(self.matches[first..end.max(first)].iter().map(moved));
            if found.len() > MAX_MATCHES {
                found.truncate(MAX_MATCHES);
                truncated = true;
            } else {
                truncated = scan(grid, from, needle, &mut found, MAX_MATCHES, |_| false).0;
            }
        }
        self.matches = found;
        self.truncated = truncated;
    }

    /// Notes the current match and the rows around it for the next [`Self::refresh`].
    fn remember<T>(&mut self, term: &Term<T>) {
        self.anchor = self
            .current
            .and_then(|i| self.matches.get(i))
            .map(|&found| Anchor::take(term, found));
    }

    fn reveal_current<T: EventListener>(&self, term: &mut Term<T>) {
        if let Some(found) = self.current.and_then(|i| self.matches.get(i)) {
            reveal(term, found);
        }
    }

    /// Display "3/17", "No matches" or empty for empty input.
    pub fn counter(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        match self.current {
            None => tr("No matches").to_owned(),
            Some(i) => format!(
                "{}/{}{}",
                i + 1,
                self.matches.len(),
                if self.truncated { "+" } else { "" }
            ),
        }
    }

    pub fn highlight(&self) -> Highlight<'_> {
        Highlight {
            matches: &self.matches,
            current: self.current,
        }
    }
}

/// Matches to highlight when drawing.
#[derive(Clone, Copy)]
pub struct Highlight<'a> {
    pub matches: &'a [Match],
    pub current: Option<usize>,
}

impl<'a> Highlight<'a> {
    pub const NONE: Highlight<'static> = Highlight {
        matches: &[],
        current: None,
    };

    /// Cursor over the matches that touch the visible rows `top..=bottom` (grid
    /// coordinates), also those that start above or end below them.
    pub fn visible(&self, top: i32, bottom: i32) -> MatchCursor<'a> {
        let first = self.matches.partition_point(|m| m.end.line < top);
        let last = self
            .matches
            .partition_point(|m| m.start.line <= bottom)
            .max(first);
        MatchCursor {
            matches: &self.matches[first..last],
            base: first,
            current: self.current,
            next: 0,
        }
    }
}

/// Queries row by row (ascending) whether a cell lies within a match.
pub struct MatchCursor<'a> {
    matches: &'a [Match],
    base: usize,
    current: Option<usize>,
    next: usize,
}

impl MatchCursor<'_> {
    /// Must be called with ascending cells (row, then column).
    pub fn kind_at(&mut self, line: i32, col: usize) -> Option<MatchKind> {
        let at = Pos::new(line, col);
        while let Some(m) = self.matches.get(self.next) {
            if m.end < at {
                self.next += 1;
            } else {
                break;
            }
        }
        let m = self.matches.get(self.next)?;
        if m.start <= at {
            Some(if self.current == Some(self.base + self.next) {
                MatchKind::Active
            } else {
                MatchKind::Normal
            })
        } else {
            None
        }
    }
}

/// Messages from the search bar.
#[derive(Clone, Debug)]
pub enum SearchMsg {
    Input(String),
    Next,
    Prev,
    ToggleCase,
    Close,
}

/// The search bar (shown at the top right of the pane): a floating card with the
/// field (magnifier, "n of m" counter), the case toggle and the step/close buttons.
pub fn bar(state: &SearchState, anim: f32) -> Element<'_, SearchMsg> {
    let t = theme::tokens();
    let field = container(
        row![
            icons::icon(Glyph::Search, t.text_tertiary, dim::scaled(15.0)),
            text_input(tr("Search…"), &state.query)
                .id(state.id.clone())
                .on_input(SearchMsg::Input)
                .size(dim::font_ui())
                .padding(0)
                .width(Length::Fill)
                .style(overlay::bare_input_style),
            text(state.counter())
                .size(dim::font_small())
                .color(t.text_tertiary)
                .wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center),
    )
    .padding([0.0, dim::space_m()])
    .width(Length::Fill)
    .height(Length::Fixed(dim::scaled(34.0)))
    .align_y(iced::alignment::Vertical::Center)
    .style(overlay::field_frame_style(dim::radius_button(), true));
    let case = button(
        container(text("Aa").size(dim::font_small()).font(fonts::UI_SEMIBOLD))
            .center_y(Length::Fill),
    )
    .padding([0.0, dim::space_m()])
    .height(Length::Fixed(dim::scaled(30.0)))
    .on_press(SearchMsg::ToggleCase)
    .style(theme::button_style_with_radius(
        if state.case_sensitive {
            ButtonKind::Soft
        } else {
            ButtonKind::Ghost
        },
        dim::scaled(7.0),
    ));
    let help = |content: Element<'static, SearchMsg>, help: String| {
        tip::tip(content, help, tip::Position::Bottom)
    };
    let content = row![
        field,
        help(case.into(), tip::with_key("Match case", "Alt+C")),
        help(
            overlay::icon_action(Glyph::ChevronUp, t.text_icon, SearchMsg::Prev),
            tip::with_key("Previous match", "Shift+Enter"),
        ),
        help(
            overlay::icon_action(Glyph::ChevronDown, t.text_icon, SearchMsg::Next),
            tip::with_key("Next match", "Enter"),
        ),
        help(
            overlay::icon_action(Glyph::TabClose, t.text_tertiary, SearchMsg::Close),
            tip::with_key("Close search", "Escape"),
        ),
    ]
    .spacing(dim::space_xs())
    .align_y(iced::Alignment::Center);
    overlay::card(content, CardKind::Floating, anim)
        .padding(dim::space_s())
        .width(Length::Fixed(dim::search_width()))
        .into()
}

#[cfg(test)]
pub(crate) mod tests {
    use alacritty_terminal::event::{Event, EventListener};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::{Processor, StdSyncHandler};

    use super::*;

    #[derive(Clone)]
    pub(crate) struct Quiet;
    impl EventListener for Quiet {
        fn send_event(&self, _event: Event) {}
    }

    pub(crate) struct Size(usize, usize);
    impl Size {
        pub(crate) fn new(lines: usize, columns: usize) -> Self {
            Self(lines, columns)
        }
    }
    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.0
        }
        fn screen_lines(&self) -> usize {
            self.0
        }
        fn columns(&self) -> usize {
            self.1
        }
    }

    /// Terminal with `lines` rows and history; `input` is processed like shell output.
    pub(crate) fn term_with(lines: usize, columns: usize, input: &str) -> Term<Quiet> {
        term_with_history(lines, columns, 100, input)
    }

    /// Like [`term_with`] with a history of `history` lines.
    pub(crate) fn term_with_history(
        lines: usize,
        columns: usize,
        history: usize,
        input: &str,
    ) -> Term<Quiet> {
        let config = Config {
            scrolling_history: history,
            ..Config::default()
        };
        let mut term = Term::new(config, &Size(lines, columns), Quiet);
        feed(&mut term, input);
        term
    }

    /// Processes `input` like shell output.
    pub(crate) fn feed(term: &mut Term<Quiet>, input: &str) {
        let mut parser: Processor<StdSyncHandler> = Processor::new();
        parser.advance(term, input.as_bytes());
    }

    /// A match within one row.
    fn one_row(line: i32, start: usize, end: usize) -> Match {
        Match {
            start: Pos::new(line, start),
            end: Pos::new(line, end),
        }
    }

    /// The text of the current match's first row.
    fn current_row(state: &SearchState, term: &Term<Quiet>) -> String {
        let found = state.matches[state.current.expect("a current match")];
        row_text(term.grid(), found.start.line)
            .into_iter()
            .collect::<String>()
            .trim_end()
            .to_owned()
    }

    #[test]
    fn finds_literal_matches_ignoring_case_by_default() {
        let term = term_with(5, 30, "Hello World\r\nhello hello\r\n");
        let (found, truncated) = find_all(&term, "HELLO", false);
        assert!(!truncated);
        assert_eq!(
            found,
            vec![one_row(0, 0, 4), one_row(1, 0, 4), one_row(1, 6, 10),]
        );
        let (exact, _) = find_all(&term, "Hello", true);
        assert_eq!(exact, vec![one_row(0, 0, 4)]);
    }

    #[test]
    fn text_that_does_not_show_is_not_found() {
        let term = term_with(
            5,
            40,
            "a \x1b[8mneedle\x1b[0m b \x1b[34;44mneedle\x1b[0m c needle\r\n",
        );
        assert_eq!(find_all(&term, "needle", false).0, vec![one_row(0, 20, 25)]);
    }

    #[test]
    fn find_limited_stops_at_its_limit() {
        let term = term_with(5, 30, "ab ab ab\r\nab\r\n");
        assert_eq!(
            find_limited(&term, "ab", false, 2),
            (vec![one_row(0, 0, 1), one_row(0, 3, 4)], true)
        );
        assert_eq!(find_limited(&term, "ab", false, 10).0.len(), 4);
        assert!(!find_limited(&term, "ab", false, 4).1);
    }

    #[test]
    fn a_preview_shows_the_match_with_some_text_around_it_and_no_hidden_characters() {
        let term = term_with(
            5,
            80,
            "    the quick brown fox \u{202e}jumps over the lazy dog\r\n",
        );
        let (found, _) = find_all(&term, "fox", false);
        let (text, range) = preview(&term, &found[0], 200);
        assert_eq!(text, "the quick brown fox jumps over the lazy dog");
        assert_eq!(
            text.chars()
                .skip(range.start)
                .take(range.len())
                .collect::<String>(),
            "fox"
        );
        // Short: a little before, the match, the rest after it.
        let (text, range) = preview(&term, &found[0], 12);
        assert_eq!(text.chars().count(), 12);
        assert_eq!(
            text.chars()
                .skip(range.start)
                .take(range.len())
                .collect::<String>(),
            "fox"
        );
        assert_eq!(range.start, 4);
        assert!(text.starts_with('…'), "{text}");
        // A match longer than the room is cut.
        let (found, _) = find_all(&term, "quick brown fox", false);
        let (text, range) = preview(&term, &found[0], 5);
        assert_eq!((text.as_str(), range), ("quick", 0..5));
    }

    #[test]
    fn opening_at_a_spot_finds_the_match_after_the_output_moved_on() {
        let mut term = term_with(4, 30, "one\r\nneedle a\r\ntwo\r\nneedle b\r\n");
        let (found, _) = find_all(&term, "needle", false);
        let spot = Spot::take(&term, found[0]);
        // More output scrolls the lines up.
        feed(&mut term, "x\r\ny\r\nz\r\n");
        let mut state = SearchState::new(0);
        state.open_at("needle", false, &spot, &mut term);
        assert_eq!(current_row(&state, &term), "needle a");
        let spot = Spot::take(&term, found[0]);
        assert_eq!(spot.found(), found[0]);
        // Case sensitivity is the one of the search that found it.
        let mut state = SearchState::new(0);
        state.open_at("NEEDLE", true, &spot, &mut term);
        assert!(state.matches.is_empty() && state.case_sensitive);
    }

    #[test]
    fn regex_characters_are_literal() {
        let term = term_with(3, 30, "a.b a+b axb (x)\r\n");
        assert_eq!(find_all(&term, "a.b", false).0.len(), 1);
        assert_eq!(find_all(&term, ".*", false).0.len(), 0);
        assert_eq!(find_all(&term, "(x)", false).0.len(), 1);
        assert_eq!(find_all(&term, "(", false).0.len(), 1);
        assert_eq!(find_all(&term, "[", false).0.len(), 0);
        assert_eq!(find_all(&term, "", false).0.len(), 0);
    }

    #[test]
    fn matches_do_not_overlap() {
        let term = term_with(3, 30, "aaaa\r\n");
        assert_eq!(find_all(&term, "aa", false).0.len(), 2);
    }

    #[test]
    fn wide_characters_cover_both_columns() {
        let term = term_with(3, 30, "x日本y\r\n");
        let (found, _) = find_all(&term, "本y", false);
        assert_eq!(found, vec![one_row(0, 3, 5)]);
        // An emoji: its match covers both of its columns.
        let term = term_with(3, 30, "a\u{1f600}b\r\n");
        let (found, _) = find_all(&term, "\u{1f600}", false);
        assert_eq!(found, vec![one_row(0, 1, 2)]);
    }

    #[test]
    fn searches_scrollback_and_scrolls_to_matches() {
        let input: String = (1..=30).map(|n| format!("line {n}\r\n")).collect();
        let mut term = term_with(5, 30, &input);
        let (found, _) = find_all(&term, "line 3", true);
        // "line 3" and "line 30": the latter is on screen, the former in the history.
        assert_eq!(found.len(), 2);
        assert!(found[0].start.line < 0);

        let mut state = SearchState::new(0);
        state.set_query("line 3", &mut term);
        assert_eq!(state.counter(), "2/2");
        assert_eq!(term.grid().display_offset(), 0);

        // Back to the match in the history: the view scrolls there.
        state.step(false, &mut term);
        assert_eq!(state.counter(), "1/2");
        let offset = term.grid().display_offset() as i32;
        assert!(
            (0..5).contains(&(found[0].start.line + offset)),
            "match visible"
        );

        // Next jumps to the second one, wrapping around returns to the first.
        state.step(true, &mut term);
        assert_eq!(state.counter(), "2/2");
        state.step(true, &mut term);
        assert_eq!(state.counter(), "1/2");

        // Closing restores the original position.
        state.restore_position(&mut term);
        assert_eq!(term.grid().display_offset(), 0);
    }

    #[test]
    fn counter_texts() {
        let mut term = term_with(3, 20, "abc\r\n");
        let mut state = SearchState::new(0);
        assert_eq!(state.counter(), "");
        state.set_query("zzz", &mut term);
        assert_eq!(state.counter(), "No matches");
        state.set_query("B", &mut term);
        assert_eq!(state.counter(), "1/1");
        state.toggle_case(&mut term);
        assert_eq!(state.counter(), "No matches");
    }

    #[test]
    fn cursor_marks_cells_in_order() {
        let term = term_with(3, 20, "ab ab\r\nab\r\n");
        let (matches, _) = find_all(&term, "ab", false);
        let highlight = Highlight {
            matches: &matches,
            current: Some(1),
        };
        let mut cursor = highlight.visible(0, 2);
        let mut kinds = Vec::new();
        for line in 0..3 {
            for col in 0..6 {
                kinds.push((line, col, cursor.kind_at(line, col)));
            }
        }
        let marked: Vec<_> = kinds
            .into_iter()
            .filter_map(|(l, c, k)| k.map(|k| (l, c, k)))
            .collect();
        assert_eq!(
            marked,
            vec![
                (0, 0, MatchKind::Normal),
                (0, 1, MatchKind::Normal),
                (0, 3, MatchKind::Active),
                (0, 4, MatchKind::Active),
                (1, 0, MatchKind::Normal),
                (1, 1, MatchKind::Normal),
            ]
        );
    }

    #[test]
    fn long_queries_are_truncated() {
        let mut term = term_with(3, 20, "abc\r\n");
        let mut state = SearchState::new(0);
        state.set_query(&"a".repeat(MAX_QUERY_CHARS * 3), &mut term);
        assert_eq!(state.query.chars().count(), MAX_QUERY_CHARS);
    }

    #[test]
    fn finds_matches_across_a_soft_wrap() {
        // 10 columns: "abcdefghER" wraps, "ROR" continues on the next row.
        let term = term_with(3, 10, "abcdefghERROR\r\n");
        let (found, _) = find_all(&term, "error", false);
        assert_eq!(
            found,
            vec![Match {
                start: Pos::new(0, 8),
                end: Pos::new(1, 2)
            }]
        );
        // A hard line break is not joined.
        let term = term_with(3, 10, "abc\r\ndef\r\n");
        assert!(find_all(&term, "cd", false).0.is_empty());
    }

    #[test]
    fn wide_characters_moved_to_the_next_row_are_joined() {
        // 5 columns: the wide character does not fit after "abcd", a spacer fills column 4.
        let term = term_with(3, 5, "abcd\u{65e5}\u{672c}\r\n");
        let (found, _) = find_all(&term, "d\u{65e5}", false);
        assert_eq!(
            found,
            vec![Match {
                start: Pos::new(0, 3),
                end: Pos::new(1, 1)
            }]
        );
        let (found, _) = find_all(&term, "\u{672c}", false);
        assert_eq!(found, vec![one_row(1, 2, 3)]);
    }

    #[test]
    fn long_logical_lines_are_split_consistently() {
        // 100 columns: a piece has at most 40 rows, the line has 50.
        let long = "x".repeat(4990) + "\r\nend\r\n";
        let term = term_with(60, 100, &long);
        let grid = term.grid();
        let all: Vec<_> = pieces(grid).collect();
        assert!(all
            .iter()
            .all(|(first, last)| last - first < rows_per_piece(grid)));
        assert_eq!(all[0], (0, 39));
        assert_eq!(all[1], (40, 49));
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let piece = all
                .iter()
                .find(|(first, last)| (*first..=*last).contains(&line))
                .unwrap();
            assert_eq!(piece_containing(grid, line), *piece, "line {line}");
        }
    }

    #[test]
    fn cursor_marks_matches_over_several_rows() {
        let term = term_with(3, 10, "abcdefghERROR\r\n");
        let (matches, _) = find_all(&term, "error", false);
        let highlight = Highlight {
            matches: &matches,
            current: Some(0),
        };
        let marked = |top: i32| {
            let mut cursor = highlight.visible(top, 2);
            let mut marked = Vec::new();
            for line in top..3 {
                for col in 0..10 {
                    if cursor.kind_at(line, col).is_some() {
                        marked.push((line, col));
                    }
                }
            }
            marked
        };
        assert_eq!(marked(0), [(0, 8), (0, 9), (1, 0), (1, 1), (1, 2)]);
        // The match starts above the visible rows and is still drawn on them.
        assert_eq!(marked(1), [(1, 0), (1, 1), (1, 2)]);
    }

    #[test]
    fn active_match_follows_scrolling_output() {
        let input: String = (1..=3).map(|n| format!("error {n}\r\n")).collect();
        let mut term = term_with(5, 20, &input);
        let mut state = SearchState::new(0);
        state.set_query("error", &mut term);
        state.step(true, &mut term);
        assert_eq!(current_row(&state, &term), "error 2");
        // Like `tail -f`: each new line scrolls the old ones up.
        for n in 4..=12 {
            feed(&mut term, &format!("error {n}\r\n"));
            state.refresh(&term);
            assert_eq!(current_row(&state, &term), "error 2", "after line {n}");
            assert_eq!(state.current, Some(1));
        }
    }

    #[test]
    fn active_match_follows_output_with_a_full_history() {
        // Identical matching rows; only the rows above tell them apart.
        let block = |n: usize| format!("x {n}\r\nerror\r\n");
        let input: String = (1..=10).map(block).collect();
        let mut term = term_with_history(5, 20, 10, &input);
        assert_eq!(term.history_size(), 10);
        let mut state = SearchState::new(0);
        state.set_query("error", &mut term);
        // Select the "error" below "x 7".
        while row_text(
            term.grid(),
            state.matches[state.current.unwrap()].start.line - 1,
        )
        .into_iter()
        .collect::<String>()
        .trim_end()
            != "x 7"
        {
            state.step(true, &mut term);
        }
        let above = |state: &SearchState, term: &Term<Quiet>| {
            let line = state.matches[state.current.unwrap()].start.line - 1;
            row_text(term.grid(), line)
                .into_iter()
                .collect::<String>()
                .trim_end()
                .to_owned()
        };
        for n in 11..=12 {
            feed(&mut term, &block(n));
            state.refresh(&term);
            assert_eq!(term.history_size(), 10);
            assert_eq!(above(&state, &term), "x 7", "after block {n}");
        }
    }

    #[test]
    fn matches_are_recomputed_after_a_reflow() {
        let input: String = (1..=8).map(|n| format!("error {n} abcdef\r\n")).collect();
        let mut term = term_with(5, 20, &input);
        let mut state = SearchState::new(0);
        state.set_query("error 5", &mut term);
        state.set_query("error", &mut term);
        while current_row(&state, &term) != "error 5 abcdef" {
            state.step(true, &mut term);
        }
        // Narrower: every line wraps, the line numbers change.
        term.resize(Size(5, 10));
        state.reflowed(&term);
        assert_eq!(state.matches.len(), 8);
        assert_eq!(current_row(&state, &term), "error 5 ab");
        // A query across the new wrap is found.
        let (found, _) = find_all(&term, "abcdef", false);
        assert_eq!(found.len(), 8);
        assert!(found.iter().all(|m| m.end.line == m.start.line + 1));
        // Wider again.
        term.resize(Size(5, 30));
        state.reflowed(&term);
        assert_eq!(current_row(&state, &term), "error 5 abcdef");
    }

    // ---- Incremental search and pacing ----

    /// Small deterministic generator for the random tests.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
            items[self.below(items.len())]
        }
    }

    /// Random text from a tiny alphabet, so that matches are frequent; sometimes with wide characters.
    fn noise(rng: &mut Rng, max: usize) -> String {
        let alphabet = ["a", "b", "a", "b", " ", "A", "\u{65e5}", "ab"];
        (0..rng.below(max + 1))
            .map(|_| rng.pick(&alphabet))
            .collect()
    }

    /// One random change of the terminal content (not of its size); rarely one that
    /// clears the screen or the history or switches the screen.
    fn random_output(rng: &mut Rng) -> String {
        if rng.below(30) == 0 {
            return rng
                .pick(&["\x1b[2J\x1b[H", "\x1b[3J", "\x1b[?1049h", "\x1b[?1049l"])
                .to_owned();
        }
        match rng.below(10) {
            0..=4 => format!("{}\r\n", noise(rng, 30)),
            5 => noise(rng, 10),
            6 => format!("\x1b[H{}", noise(rng, 8)),
            7 => format!("\x1b[2;5r\x1b[5;1H\r\n{}\x1b[r", noise(rng, 8)),
            _ => format!(
                "{}\r\n{}\r\n{}\r\n",
                noise(rng, 12),
                noise(rng, 40),
                noise(rng, 12)
            ),
        }
    }

    fn assert_same_as_full_search(state: &SearchState, term: &Term<Quiet>, context: &str) {
        let (all, truncated) = find_all(term, &state.query, state.case_sensitive);
        assert_eq!(state.matches, all, "{context}");
        assert_eq!(state.truncated, truncated, "{context}");
        if let Some(i) = state.current {
            assert!(i < state.matches.len(), "{context}");
        }
    }

    #[test]
    fn incremental_search_equals_a_full_search_on_random_input() {
        let queries = ["ab", "a b", "ba", "b", "\u{65e5}", "abab", "A", "x"];
        let (mut incremental, mut total) = (0, 0);
        for seed in 1..=40_u64 {
            let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ seed.wrapping_mul(0x1234_5678_9abc));
            let (mut lines, mut columns) = (6, 12);
            let history = [0, 3, 20, 60][rng.below(4)];
            let mut term = term_with_history(lines, columns, history, "");
            let mut state = SearchState::new(0);
            state.set_query(queries[rng.below(queries.len())], &mut term);
            for step in 0..120 {
                let context = format!(
                    "seed {seed} step {step} history {history} query {:?}",
                    state.query
                );
                match rng.below(20) {
                    // A new query is always a full search.
                    0 => state.set_query(rng.pick(&queries), &mut term),
                    1 => state.toggle_case(&mut term),
                    // A resize rewraps everything.
                    2 => {
                        lines = 4 + rng.below(5);
                        columns = 8 + rng.below(10);
                        term.resize(Size(lines, columns));
                        state.reflowed(&term);
                    }
                    _ => {
                        for _ in 0..1 + rng.below(6) {
                            feed(&mut term, &random_output(&mut rng));
                        }
                        let usable = state
                            .mark
                            .as_ref()
                            .is_some_and(|m| m.plan(&term) != Plan::Full);
                        incremental +=
                            usize::from(usable && !state.query.is_empty() && !state.truncated);
                        total += 1;
                        state.refresh(&term);
                    }
                }
                assert_same_as_full_search(&state, &term, &context);
            }
        }
        // The shortcut must really be taken most of the time, or the test proves nothing.
        assert!(
            incremental * 4 > total,
            "incremental {incremental} of {total}"
        );
    }

    #[test]
    fn incremental_search_with_a_full_history_and_long_lines() {
        // Each line is longer than the row: one logical line per two or three rows.
        let mut rng = Rng(7);
        let mut term = term_with_history(5, 10, 40, "");
        let mut state = SearchState::new(0);
        state.set_query("ab", &mut term);
        for step in 0..300 {
            let line = format!("{}{}\r\n", noise(&mut rng, 14), "ab".repeat(rng.below(8)));
            feed(&mut term, &line);
            if rng.below(3) == 0 {
                state.refresh(&term);
                assert_same_as_full_search(&state, &term, &format!("step {step}"));
            }
        }
        assert_eq!(term.history_size(), 40);
    }

    #[test]
    fn a_scan_only_looks_at_what_is_new() {
        // 200 lines of history, then two more lines: only a few rows are searched again.
        let input: String = (1..=300).map(|n| format!("line {n} ab\r\n")).collect();
        let mut term = term_with_history(5, 20, 200, &input);
        let mut state = SearchState::new(0);
        state.set_query("ab", &mut term);
        feed(&mut term, "line 301 ab\r\nline 302 ab\r\n");
        let plan = state.mark.as_ref().unwrap().plan(&term);
        match plan {
            Plan::Incremental {
                shift,
                from,
                head_end,
            } => {
                assert_eq!(shift, 2);
                assert!(from >= -3, "searching again from row {from}");
                assert!(
                    head_end.is_some(),
                    "the history limit dropped rows at the top"
                );
            }
            Plan::Full => panic!("expected an incremental scan"),
        }
        state.refresh(&term);
        assert_same_as_full_search(&state, &term, "after two lines");
    }

    #[test]
    fn unrelated_changes_need_a_full_search() {
        let input: String = (1..=30).map(|n| format!("line {n} ab\r\n")).collect();
        let mut term = term_with_history(5, 20, 20, &input);
        let mut state = SearchState::new(0);
        state.set_query("ab", &mut term);
        let mark = state.mark.clone().unwrap();
        // Output moves the content: incremental.
        feed(&mut term, "more\r\n");
        assert!(matches!(
            mark.plan(&term),
            Plan::Incremental { shift: 1, .. }
        ));
        // The history was cleared: everything is new.
        let mut cleared = term_with_history(5, 20, 20, &input);
        feed(&mut cleared, "\x1b[3J");
        assert_eq!(mark.plan(&cleared), Plan::Full);
        // Rows of another terminal (other storage), although the history is as full as before.
        let other: String = (1..=30).map(|n| format!("other {n} ab\r\n")).collect();
        assert_eq!(mark.plan(&term_with_history(5, 20, 20, &other)), Plan::Full);
        // Another size or the other screen.
        assert_eq!(mark.plan(&term_with_history(6, 20, 20, &input)), Plan::Full);
        assert_eq!(mark.plan(&term_with_history(5, 21, 20, &input)), Plan::Full);
        let mut alt = term_with_history(5, 20, 20, &input);
        feed(&mut alt, "\x1b[?1049h");
        assert_eq!(mark.plan(&alt), Plan::Full);
        // So much output that nothing of the old history is left.
        let flood: String = (1..=100).map(|n| format!("flood {n}\r\n")).collect();
        feed(&mut term, &flood);
        assert_eq!(mark.plan(&term), Plan::Full);
    }

    #[test]
    fn the_match_limit_is_respected_when_searching_incrementally() {
        let mut term = term_with_history(5, 10, 20_000, "");
        feed(&mut term, &"a\r\n".repeat(MAX_MATCHES - 10));
        let mut state = SearchState::new(0);
        state.set_query("a", &mut term);
        assert!(!state.truncated);
        assert_eq!(state.matches.len(), MAX_MATCHES - 10);
        // Crossing the limit stops at it, like a full search.
        feed(&mut term, &"a\r\n".repeat(20));
        state.refresh(&term);
        assert!(state.truncated);
        assert_eq!(state.matches.len(), MAX_MATCHES);
        assert_same_as_full_search(&state, &term, "over the limit");
        // A truncated result is searched completely again.
        feed(&mut term, "a\r\n");
        state.refresh(&term);
        assert_same_as_full_search(&state, &term, "after the limit");
    }

    #[test]
    fn the_current_match_stays_put_while_output_scrolls_with_the_incremental_scan() {
        let block = |n: usize| format!("x {n}\r\nerror\r\n");
        let input: String = (1..=10).map(block).collect();
        let mut term = term_with_history(5, 20, 12, &input);
        let mut state = SearchState::new(0);
        state.set_query("error", &mut term);
        state.step(false, &mut term);
        let wanted = row_text(
            term.grid(),
            state.matches[state.current.unwrap()].start.line - 1,
        );
        for n in 11..=20 {
            feed(&mut term, &block(n));
            state.refresh(&term);
            let line = state.matches[state.current.unwrap()].start.line - 1;
            // Moves up with the text until it falls off the history.
            if row_text(term.grid(), line) != wanted {
                assert_eq!(state.current, Some(0), "block {n}");
                break;
            }
        }
    }

    #[test]
    fn pacer_scans_at_once_after_a_quiet_moment_and_then_at_a_distance() {
        let base = Instant::now();
        let at = |ms: u64| base + Duration::from_millis(ms);
        let mut pacer = Pacer::default();
        assert!(!pacer.pending());
        assert!(!pacer.due(at(0)), "nothing to do without output");
        pacer.output();
        assert!(pacer.pending());
        assert!(pacer.due(at(0)), "never scanned: right away");
        pacer.scanned(at(0), at(1));
        assert!(!pacer.pending());
        // More output right after: waits for the gap.
        pacer.output();
        assert!(pacer.pending());
        assert!(!pacer.due(at(50)));
        assert!(!pacer.due(at(100)));
        assert!(pacer.due(at(101)));
        // Output during the wait does not move the time.
        pacer.output();
        assert!(pacer.due(at(101)));
        pacer.scanned(at(101), at(102));
        // After a quiet moment: right away again.
        pacer.output();
        assert!(pacer.due(at(5_000)));
    }

    #[test]
    fn pacer_waits_longer_after_an_expensive_scan() {
        let base = Instant::now();
        let at = |ms: u64| base + Duration::from_millis(ms);
        let mut pacer = Pacer::default();
        pacer.output();
        // 50 ms of work: next one not before 8 x 50 ms later.
        pacer.scanned(at(0), at(50));
        pacer.output();
        assert!(!pacer.due(at(449)));
        assert!(pacer.due(at(450)));
        // Very expensive scans are bounded.
        pacer.scanned(at(450), at(10_450));
        pacer.output();
        assert!(!pacer.due(at(12_449)));
        assert!(pacer.due(at(12_450)));
    }

    #[test]
    fn output_is_searched_at_once_and_later_in_one_go() {
        let mut term = term_with(5, 20, "error 1\r\n");
        let mut state = SearchState::new(0);
        let base = Instant::now();
        state.set_query("error", &mut term);
        assert_eq!(state.matches.len(), 1);
        // Right after the query there is a gap; output waits for the tick.
        feed(&mut term, "error 2\r\n");
        assert!(!state.output(base));
        assert!(state.pending());
        assert_eq!(state.matches.len(), 1);
        feed(&mut term, "error 3\r\n");
        assert!(!state.output(base + Duration::from_millis(10)));
        assert!(!state.due(base + Duration::from_millis(20)));
        assert!(state.due(base + Duration::from_secs(1)));
        state.refresh(&term);
        assert!(!state.pending());
        assert_eq!(state.matches.len(), 3);
        // Nothing pending: nothing is due.
        assert!(!state.due(base + Duration::from_secs(2)));
        // Stepping uses current results even if the timer has not fired yet.
        feed(&mut term, "error 4\r\n");
        let _ = state.output(Instant::now());
        state.step(true, &mut term);
        assert_eq!(state.matches.len(), 4);
        assert!(!state.pending());
    }
}
