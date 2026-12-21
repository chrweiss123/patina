// SPDX-License-Identifier: GPL-3.0-or-later
//! Search in the terminal content including the scrollback: matches, search
//! bar state and its rendering.
//!
//! Only literal text is searched across the grid cells (no regular
//! expressions), so input cannot trigger anything and the running time stays
//! bounded. Soft-wrapped rows are joined into logical lines first, so a match
//! may continue on the next row.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Rgb;

use crate::colors;
use crate::fonts;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::overlay::{self, CardKind};
use crate::theme::{self, dim, ButtonKind};
use iced::widget::{button, container, row, text, text_input};
use iced::{Element, Length};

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
pub fn match_colors(kind: MatchKind, fg: Rgb) -> (Rgb, Rgb) {
    match kind {
        MatchKind::Normal => (fg, colors::palette().search_match),
        // Dark text on copper (contrast checked in colors.rs: `selection_and_search_keep_text_readable`).
        MatchKind::Active => (colors::palette().background, colors::palette().search_match_active),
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

/// Appends the cells of a grid row; empty cells become spaces. Spacers of wide
/// characters are skipped, also the one at the end of a row whose wide character
/// moved to the next row.
fn push_row_cells(grid: &Grid<Cell>, line: i32, out: &mut Vec<LineCell>) {
    let row = &grid[Line(line)];
    for col in 0..grid.columns() {
        let cell = &row[Column(col)];
        if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let c = if cell.c == '\0' { ' ' } else { cell.c };
        let width = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        out.push(LineCell { c, line, col, width });
    }
}

/// Does the row continue on the next one (soft wrap)? The terminal marks this
/// on the last cell of the row.
fn wraps(grid: &Grid<Cell>, line: i32) -> bool {
    let columns = grid.columns();
    columns > 0 && grid[Line(line)][Column(columns - 1)].flags.contains(Flags::WRAPLINE)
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
fn pieces(grid: &Grid<Cell>) -> impl Iterator<Item = (i32, i32)> + '_ {
    let bottom = grid.bottommost_line().0;
    let mut next = grid.topmost_line().0;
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
    let used = out[start..].iter().rposition(|cell| cell.c != ' ').map_or(0, |i| i + 1);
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

/// All matches of `query` in the whole grid (history and screen), sorted and
/// non-overlapping. Second value: `true` if it stopped at [`MAX_MATCHES`].
pub fn find_all<T>(term: &Term<T>, query: &str, case_sensitive: bool) -> (Vec<Match>, bool) {
    let needle: Vec<char> =
        query.chars().take(MAX_QUERY_CHARS).map(|c| fold(c, case_sensitive)).collect();
    let mut found = Vec::new();
    if needle.is_empty() {
        return (found, false);
    }
    let grid = term.grid();
    // Buffers reused for every logical line.
    let (mut cells, mut hay) = (Vec::new(), Vec::new());
    for (first, last) in pieces(grid) {
        cells.clear();
        push_joined_cells(grid, first, last, &mut cells);
        hay.clear();
        hay.extend(cells.iter().map(|cell| fold(cell.c, case_sensitive)));
        let mut i = 0;
        while i + needle.len() <= hay.len() {
            if hay[i..i + needle.len()] == needle[..] {
                if found.len() >= MAX_MATCHES {
                    return (found, true);
                }
                found.push(Match { start: cells[i].first(), end: cells[i + needle.len() - 1].last() });
                i += needle.len();
            } else {
                i += 1;
            }
        }
    }
    (found, false)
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
        let rows = (first..=found.end.line).map(|line| row_text(grid, line)).collect();
        Self { found, history: term.history_size(), first, rows }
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
                m.start.col == old.start.col && m.end.col == old.end.col && m.end.line - m.start.line == rows
            })
            .take(MAX_CANDIDATES)
            .find(|(_, m)| self.fits(grid, old.start.line - m.start.line))
            .map(|(i, _)| i)
    }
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
        }
    }

    /// New input: searches again and jumps to the first match from the visible top edge.
    pub fn set_query<T: EventListener>(&mut self, query: &str, term: &mut Term<T>) {
        self.query = query.chars().take(MAX_QUERY_CHARS).collect();
        self.recompute(term);
        let top = -(term.grid().display_offset() as i32);
        self.current = if self.matches.is_empty() {
            None
        } else {
            // First match from the top edge, otherwise the last (most recent) one before it.
            Some(self.matches.iter().position(|m| m.start.line >= top).unwrap_or(self.matches.len() - 1))
        };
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

    /// Updates the matches after new output. The current match follows its text
    /// when lines scroll in (see [`Anchor`]); if it cannot be found again, the index is kept.
    pub fn refresh<T>(&mut self, term: &Term<T>) {
        let fallback = self.current.unwrap_or(0);
        let anchor = self.anchor.take();
        self.recompute(term);
        let count = self.matches.len();
        self.current = (count > 0).then(|| {
            anchor
                .and_then(|anchor| anchor.locate(&self.matches, term))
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
        self.recompute(term);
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

    fn recompute<T>(&mut self, term: &Term<T>) {
        (self.matches, self.truncated) = find_all(term, &self.query, self.case_sensitive);
    }

    /// Notes the current match and the rows around it for the next [`Self::refresh`].
    fn remember<T>(&mut self, term: &Term<T>) {
        self.anchor = self.current.and_then(|i| self.matches.get(i)).map(|&found| Anchor::take(term, found));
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
            Some(i) => format!("{}/{}{}", i + 1, self.matches.len(), if self.truncated { "+" } else { "" }),
        }
    }

    pub fn highlight(&self) -> Highlight<'_> {
        Highlight { matches: &self.matches, current: self.current }
    }
}

/// Matches to highlight when drawing.
#[derive(Clone, Copy)]
pub struct Highlight<'a> {
    pub matches: &'a [Match],
    pub current: Option<usize>,
}

impl<'a> Highlight<'a> {
    pub const NONE: Highlight<'static> = Highlight { matches: &[], current: None };

    /// Cursor over the matches that touch the visible rows `top..=bottom` (grid
    /// coordinates), also those that start above or end below them.
    pub fn visible(&self, top: i32, bottom: i32) -> MatchCursor<'a> {
        let first = self.matches.partition_point(|m| m.end.line < top);
        let last = self.matches.partition_point(|m| m.start.line <= bottom).max(first);
        MatchCursor { matches: &self.matches[first..last], base: first, current: self.current, next: 0 }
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
            Some(if self.current == Some(self.base + self.next) { MatchKind::Active } else { MatchKind::Normal })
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
            text(state.counter()).size(dim::font_small()).color(t.text_tertiary).wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(dim::space_m())
        .align_y(iced::Alignment::Center),
    )
    .padding([0.0, dim::scaled(10.0)])
    .width(Length::Fill)
    .height(Length::Fixed(dim::scaled(34.0)))
    .align_y(iced::alignment::Vertical::Center)
    .style(overlay::field_frame_style(dim::radius_button(), true));
    let case = button(container(text("Aa").size(dim::font_small()).font(fonts::UI_SEMIBOLD)).center_y(Length::Fill))
        .padding([0.0, dim::space_m()])
        .height(Length::Fixed(dim::scaled(30.0)))
        .on_press(SearchMsg::ToggleCase)
        .style(theme::button_style_with_radius(if state.case_sensitive { ButtonKind::Soft } else { ButtonKind::Ghost }, dim::scaled(7.0)));
    let content = row![
        field,
        case,
        overlay::icon_action(Glyph::ChevronUp, t.text_icon, SearchMsg::Prev),
        overlay::icon_action(Glyph::ChevronDown, t.text_icon, SearchMsg::Next),
        overlay::icon_action(Glyph::TabClose, t.text_tertiary, SearchMsg::Close),
    ]
    .spacing(dim::space_xs())
    .align_y(iced::Alignment::Center);
    overlay::card(content, CardKind::Floating, anim).padding(dim::space_s()).width(Length::Fixed(dim::search_width())).into()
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
    pub(crate) fn term_with_history(lines: usize, columns: usize, history: usize, input: &str) -> Term<Quiet> {
        let config = Config { scrolling_history: history, ..Config::default() };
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
        Match { start: Pos::new(line, start), end: Pos::new(line, end) }
    }

    /// The text of the current match's first row.
    fn current_row(state: &SearchState, term: &Term<Quiet>) -> String {
        let found = state.matches[state.current.expect("a current match")];
        row_text(term.grid(), found.start.line).into_iter().collect::<String>().trim_end().to_owned()
    }

    #[test]
    fn finds_literal_matches_ignoring_case_by_default() {
        let term = term_with(5, 30, "Hello World\r\nhello hello\r\n");
        let (found, truncated) = find_all(&term, "HELLO", false);
        assert!(!truncated);
        assert_eq!(
            found,
            vec![
                one_row(0, 0, 4),
                one_row(1, 0, 4),
                one_row(1, 6, 10),
            ]
        );
        let (exact, _) = find_all(&term, "Hello", true);
        assert_eq!(exact, vec![one_row(0, 0, 4)]);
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
        assert!((0..5).contains(&(found[0].start.line + offset)), "match visible");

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
        let highlight = Highlight { matches: &matches, current: Some(1) };
        let mut cursor = highlight.visible(0, 2);
        let mut kinds = Vec::new();
        for line in 0..3 {
            for col in 0..6 {
                kinds.push((line, col, cursor.kind_at(line, col)));
            }
        }
        let marked: Vec<_> = kinds.into_iter().filter_map(|(l, c, k)| k.map(|k| (l, c, k))).collect();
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
        assert_eq!(found, vec![Match { start: Pos::new(0, 8), end: Pos::new(1, 2) }]);
        // A hard line break is not joined.
        let term = term_with(3, 10, "abc\r\ndef\r\n");
        assert!(find_all(&term, "cd", false).0.is_empty());
    }

    #[test]
    fn wide_characters_moved_to_the_next_row_are_joined() {
        // 5 columns: the wide character does not fit after "abcd", a spacer fills column 4.
        let term = term_with(3, 5, "abcd\u{65e5}\u{672c}\r\n");
        let (found, _) = find_all(&term, "d\u{65e5}", false);
        assert_eq!(found, vec![Match { start: Pos::new(0, 3), end: Pos::new(1, 1) }]);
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
        assert!(all.iter().all(|(first, last)| last - first < rows_per_piece(grid)));
        assert_eq!(all[0], (0, 39));
        assert_eq!(all[1], (40, 49));
        for line in grid.topmost_line().0..=grid.bottommost_line().0 {
            let piece = all.iter().find(|(first, last)| (*first..=*last).contains(&line)).unwrap();
            assert_eq!(piece_containing(grid, line), *piece, "line {line}");
        }
    }

    #[test]
    fn cursor_marks_matches_over_several_rows() {
        let term = term_with(3, 10, "abcdefghERROR\r\n");
        let (matches, _) = find_all(&term, "error", false);
        let highlight = Highlight { matches: &matches, current: Some(0) };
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
        while row_text(term.grid(), state.matches[state.current.unwrap()].start.line - 1)
            .into_iter()
            .collect::<String>()
            .trim_end()
            != "x 7"
        {
            state.step(true, &mut term);
        }
        let above = |state: &SearchState, term: &Term<Quiet>| {
            let line = state.matches[state.current.unwrap()].start.line - 1;
            row_text(term.grid(), line).into_iter().collect::<String>().trim_end().to_owned()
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
}
