// SPDX-License-Identifier: GPL-3.0-or-later
//! Bookmarks in a pane's scrollback: lines the user marked (Ctrl+Shift+K) to come back to
//! (Alt+PageUp/PageDown, the palette).
//!
//! A bookmark is an absolute line like the command blocks (`abs = scrolled + grid line`, see
//! `blocks.rs`), followed by its own [`Tracker`]. Bookmarks vanish with the scrollback: one
//! that leaves the history is dropped, and all are dropped when the content cannot be
//! followed any more (reflow after a width change, a cleared history, a reset) rather than
//! shown at a wrong place. They exist on the main screen only and only in memory; terminal
//! output never sets, moves or uses them.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Line;
use alacritty_terminal::term::{Term, TermMode};
use iced::widget::canvas::Frame;
use iced::{Point, Size};

use crate::blocks::{Advance, Tracker};
use crate::i18n::{count_text, tr};
use crate::palette_entries::BookmarkInfo;
use crate::view::CellMetrics;
use crate::{cleantext, clock, theme};

/// The most bookmarks a pane keeps.
pub const MAX_BOOKMARKS: usize = 100;

/// The most characters of a marked line shown in the palette.
const LABEL_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub id: u64,
    /// Absolute line.
    pub line: i64,
    /// The marked line's text when it was marked (plain, one line, shortened).
    pub label: String,
    /// When it was marked (Unix seconds).
    pub at: u64,
}

/// What [`Bookmarks::toggle`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggled {
    Added,
    Removed,
    /// The pane keeps [`MAX_BOOKMARKS`] already.
    Full,
    /// The pane has no scrollback (or a full-screen program has the screen).
    Off,
}

/// The bookmarks of one pane, sorted by line.
#[derive(Debug, Default)]
pub struct Bookmarks {
    list: Vec<Bookmark>,
    tracker: Tracker,
    next_id: u64,
    /// The most history the terminal keeps (0: no scrollback, no bookmarks).
    cap: usize,
    /// The history's size when the tracker's snapshot was last taken by `resnap`.
    snapped_history: usize,
}

fn alt_screen<T>(term: &Term<T>) -> bool {
    term.mode().contains(TermMode::ALT_SCREEN)
}

impl Bookmarks {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Tells how many lines of history the terminal keeps; switched off or made smaller,
    /// the bookmarks are dropped (as the command blocks are).
    pub fn set_scrollback(&mut self, lines: usize) {
        let shrunk = lines < self.cap;
        self.cap = lines;
        if lines == 0 || shrunk {
            self.clear();
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.tracker.reset();
    }

    /// Brings the lines up to date with what has scrolled since the last look and drops the
    /// bookmarks that have left the history (all of them if the content was lost).
    pub fn sync<T>(&mut self, term: &Term<T>) {
        // The alternate screen has no history; the main screen does not move meanwhile.
        if alt_screen(term) {
            return;
        }
        if self.list.is_empty() {
            self.tracker.reset();
            return;
        }
        match self.tracker.advance(term, None, self.cap) {
            Advance::Lost => self.clear(),
            Advance::Kept => {
                let first_kept = self.tracker.scrolled() - term.history_size() as i64;
                self.list.retain(|mark| mark.line >= first_kept);
                if self.list.is_empty() {
                    self.tracker.reset();
                } else if self.tracker.scrolled() != 0
                    || term.history_size() != self.snapped_history
                {
                    // The tracker took a new snapshot of the history only: add the screen rows.
                    self.resnap(term);
                }
            }
        }
    }

    /// Whether a bookmark is left once the lines are up to date (one that has left the
    /// history does not count: its key goes to the program then).
    pub fn any_left<T>(&mut self, term: &Term<T>) -> bool {
        self.sync(term);
        !self.list.is_empty()
    }

    /// Takes a new snapshot that also remembers rows of the screen, so that a cleared screen
    /// or a reset is noticed while there is no history yet (`clear`, `reset` in a new pane).
    /// Only rows above the cursor and down to the newest bookmark are remembered: the line
    /// being typed, and what a program redraws below the newest bookmark, may change without
    /// the bookmarks being dropped. The lines are rebased so that the tracker starts at 0.
    fn resnap<T>(&mut self, term: &Term<T>) {
        let scrolled = self.tracker.scrolled();
        for mark in &mut self.list {
            mark.line -= scrolled;
        }
        self.tracker.reset();
        let cursor = i64::from(term.grid().cursor.point.line.0);
        let ceiling = self
            .list
            .last()
            .map_or(cursor, |newest| (newest.line + 1).min(cursor));
        // With the tracker at 0 the absolute line is the grid line.
        self.tracker.ensure(term, Some(ceiling));
        self.snapped_history = term.history_size();
    }

    /// Sets a bookmark on grid line `grid_line`, or removes the one there.
    pub fn toggle<T>(&mut self, term: &Term<T>, grid_line: i32) -> Toggled {
        if self.cap == 0 || alt_screen(term) {
            return Toggled::Off;
        }
        self.sync(term);
        // Without a bookmark the tracker is at 0 (no snapshot yet).
        let line = self.tracker.scrolled() + i64::from(grid_line);
        if let Some(index) = self.list.iter().position(|mark| mark.line == line) {
            self.list.remove(index);
            if self.list.is_empty() {
                self.tracker.reset();
            } else {
                self.resnap(term);
            }
            return Toggled::Removed;
        }
        if self.list.len() >= MAX_BOOKMARKS {
            return Toggled::Full;
        }
        let id = self.next_id;
        self.next_id += 1;
        let mark = Bookmark {
            id,
            line,
            label: row_text(term, grid_line),
            at: clock::now_secs(),
        };
        let index = self.list.partition_point(|other| other.line < line);
        self.list.insert(index, mark);
        self.resnap(term);
        Toggled::Added
    }

    /// Sets a bookmark on grid line `grid_line` unless there is one (a rule's mark); whether
    /// one is there now.
    pub fn mark<T>(&mut self, term: &Term<T>, grid_line: i32) -> bool {
        if self.cap == 0 || alt_screen(term) {
            return false;
        }
        self.sync(term);
        let line = self.tracker.scrolled() + i64::from(grid_line);
        if self.list.iter().any(|mark| mark.line == line) {
            return true;
        }
        self.toggle(term, grid_line) == Toggled::Added
    }

    /// The bookmark line before (`forward == false`) or after the viewport's first line
    /// `top` (absolute).
    pub fn target(&self, top: i64, forward: bool) -> Option<i64> {
        let mut lines = self.list.iter().map(|mark| mark.line);
        if forward {
            lines.find(|&line| line > top)
        } else {
            lines.rev().find(|&line| line < top)
        }
    }

    /// Scrolls the previous or next bookmark to the first row (forward past the last one: to
    /// the bottom, like the prompt jumps). Whether the view moved.
    pub fn jump<T: EventListener>(&mut self, term: &mut Term<T>, forward: bool) -> bool {
        if alt_screen(term) {
            return false;
        }
        self.sync(term);
        let current = term.grid().display_offset() as i64;
        let top = self.tracker.scrolled() - current;
        let offset = match self.target(top, forward) {
            Some(line) => self.offset_for(term, line),
            None if forward => 0,
            None => return false,
        };
        term.scroll_display(Scroll::Delta((offset - current) as i32));
        offset != current
    }

    /// Scrolls bookmark `id` to the first row. Whether it is (still) there.
    pub fn jump_to<T: EventListener>(&mut self, term: &mut Term<T>, id: u64) -> bool {
        if alt_screen(term) {
            return false;
        }
        self.sync(term);
        let Some(line) = self
            .list
            .iter()
            .find(|mark| mark.id == id)
            .map(|mark| mark.line)
        else {
            return false;
        };
        let current = term.grid().display_offset() as i64;
        let offset = self.offset_for(term, line);
        term.scroll_display(Scroll::Delta((offset - current) as i32));
        true
    }

    /// The display offset that puts absolute `line` on the first row (as far as possible).
    fn offset_for<T>(&self, term: &Term<T>, line: i64) -> i64 {
        (self.tracker.scrolled() - line).clamp(0, term.history_size() as i64)
    }

    /// The viewport rows that show a bookmark.
    pub fn rows_in_view<T>(&mut self, term: &Term<T>) -> Vec<usize> {
        if alt_screen(term) {
            return Vec::new();
        }
        self.sync(term);
        let top = self.tracker.scrolled() - term.grid().display_offset() as i64;
        let rows = term.screen_lines() as i64;
        self.list
            .iter()
            .map(|mark| mark.line - top)
            .filter(|row| (0..rows).contains(row))
            .map(|row| row as usize)
            .collect()
    }

    /// The bookmarks for the palette, the nearest first: id, the marked text and
    /// "120 lines up · 14:03".
    pub fn infos<T>(&mut self, term: &Term<T>) -> Vec<BookmarkInfo> {
        if alt_screen(term) {
            return Vec::new();
        }
        self.sync(term);
        let bottom = self.tracker.scrolled() + term.screen_lines() as i64 - 1;
        self.list
            .iter()
            .rev()
            .map(|mark| {
                let up = (bottom - mark.line).max(0) as usize;
                let distance = count_text(up, "1 line up", "{count} lines up");
                let time = clock::fmt_hm(mark.at, clock::local_offset(mark.at));
                BookmarkInfo {
                    id: mark.id,
                    label: if mark.label.is_empty() {
                        tr("(empty line)").to_owned()
                    } else {
                        mark.label.clone()
                    },
                    hint: format!("{distance} · {time}"),
                }
            })
            .collect()
    }
}

/// The grid line a new bookmark goes on: where the selection starts, else the first visible
/// row when scrolled back, else the cursor's row.
pub fn line_to_mark<T>(term: &Term<T>) -> i32 {
    if let Some(range) = term
        .selection
        .as_ref()
        .and_then(|selection| selection.to_range(term))
    {
        return range.start.line.0;
    }
    let offset = term.grid().display_offset();
    if offset > 0 {
        return -(offset as i32);
    }
    term.grid().cursor.point.line.0
}

/// The plain text of grid line `line`, as one shortened line. Hidden cells (SGR 8) are
/// blanks, as in a copy (`session::row_text`): a password typed at a prompt that hides it
/// never shows up in the palette.
fn row_text<T>(term: &Term<T>, line: i32) -> String {
    let grid = term.grid();
    if line < grid.topmost_line().0 || line > grid.bottommost_line().0 {
        return String::new();
    }
    let text = crate::session::row_text(&grid[Line(line)], grid.columns(), false);
    cleantext::one_line_max(&text, LABEL_CHARS)
}

/// Thin copper bars right of the rows with a bookmark, in the gutter beside the last column
/// (the block markers are in the gutter left of the first), so they never cover text.
pub fn paint(frame: &mut Frame, rows: &[usize], metrics: CellMetrics, columns: usize) {
    if rows.is_empty() {
        return;
    }
    let t = theme::tokens();
    let (left, bar) = bar_span(columns as f32 * metrics.width);
    let inset = theme::dim::scaled(2.0);
    let color = iced::Color { a: 0.9, ..t.copper };
    for &row in rows {
        let top = row as f32 * metrics.height + inset;
        let height = (metrics.height - 2.0 * inset).max(1.0);
        frame.fill_rectangle(Point::new(left, top), Size::new(bar, height), color);
    }
}

/// Left edge and width of a bookmark bar for a grid `grid_width` wide: a small gap after the
/// last column, at most 4 px wide.
pub(crate) fn bar_span(grid_width: f32) -> (f32, f32) {
    let bar = theme::dim::scaled(3.0).min(4.0);
    (grid_width + theme::dim::scaled(2.0), bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{feed, term_with_history, Quiet};
    use alacritty_terminal::index::{Column, Point as GridPoint, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};

    fn numbered(from: usize, to: usize) -> String {
        (from..to).map(|n| format!("line {n}\r\n")).collect()
    }

    /// The text of viewport row `row`.
    fn view_row(term: &Term<Quiet>, row: usize) -> String {
        row_text(term, row as i32 - term.grid().display_offset() as i32)
    }

    fn marks() -> Bookmarks {
        let mut marks = Bookmarks::default();
        marks.set_scrollback(1000);
        marks
    }

    #[test]
    fn toggling_the_same_line_adds_and_removes() {
        let term = term_with_history(5, 20, 1000, &numbered(0, 3));
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, 1), Toggled::Added);
        assert_eq!(marks.rows_in_view(&term), vec![1]);
        assert_eq!(marks.toggle(&term, 1), Toggled::Removed);
        assert!(marks.is_empty());
        assert!(marks.rows_in_view(&term).is_empty());
    }

    #[test]
    fn without_scrollback_there_are_no_bookmarks() {
        let term = term_with_history(5, 20, 0, &numbered(0, 3));
        let mut marks = Bookmarks::default();
        assert_eq!(marks.toggle(&term, 0), Toggled::Off);
        let mut marks = self::marks();
        assert_eq!(marks.toggle(&term, 0), Toggled::Added);
        marks.set_scrollback(0);
        assert!(marks.is_empty());
        assert_eq!(marks.toggle(&term, 0), Toggled::Off);
    }

    #[test]
    fn the_line_to_mark_is_the_selection_then_the_top_row_then_the_cursor() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 20));
        let cursor = term.grid().cursor.point.line.0;
        assert_eq!(line_to_mark(&term), cursor);
        term.scroll_display(Scroll::Delta(3));
        assert_eq!(line_to_mark(&term), -3);
        term.selection = Some(Selection::new(
            SelectionType::Simple,
            GridPoint::new(Line(-7), Column(2)),
            Side::Left,
        ));
        if let Some(selection) = term.selection.as_mut() {
            selection.update(GridPoint::new(Line(-6), Column(4)), Side::Right);
        }
        assert_eq!(line_to_mark(&term), -7);
    }

    #[test]
    fn a_bookmark_stays_on_its_text_while_output_scrolls() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 3));
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, 1), Toggled::Added);
        feed(&mut term, &numbered(3, 30));
        // Scrolled out of the screen: no row shows it, until the view is scrolled back.
        assert!(marks.rows_in_view(&term).is_empty());
        assert!(marks.jump(&mut term, false));
        let rows = marks.rows_in_view(&term);
        assert_eq!(rows, vec![0], "on the first row after the jump");
        assert_eq!(view_row(&term, 0), "line 1");
        // Forward past the last one: back to the bottom; then nothing moves any more.
        assert!(marks.jump(&mut term, true));
        assert_eq!(term.grid().display_offset(), 0);
        assert!(!marks.jump(&mut term, true));
        // Backward to it again; with nothing above it the view stays.
        assert!(marks.jump(&mut term, false));
        assert!(!marks.jump(&mut term, false));
        let infos = marks.infos(&term);
        let label = &infos[0];
        assert_eq!(label.label, "line 1");
        assert!(label.hint.starts_with("29 lines up · "), "{}", label.hint);
    }

    #[test]
    fn jumps_go_from_bookmark_to_bookmark_and_by_id() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 40));
        let mut marks = marks();
        // Mark "line 10" and "line 20" (scrolled back so they are the top row).
        for line in [10, 20] {
            let offset = term.grid().display_offset() as i32;
            term.scroll_display(Scroll::Delta(-offset));
            let back = term.history_size() as i32 - line;
            term.scroll_display(Scroll::Delta(back));
            assert_eq!(view_row(&term, 0), format!("line {line}"));
            assert_eq!(marks.toggle(&term, line_to_mark(&term)), Toggled::Added);
        }
        term.scroll_display(Scroll::Bottom);
        assert!(marks.jump(&mut term, false));
        assert_eq!(view_row(&term, 0), "line 20");
        assert!(marks.jump(&mut term, false));
        assert_eq!(view_row(&term, 0), "line 10");
        assert!(marks.jump(&mut term, true));
        assert_eq!(view_row(&term, 0), "line 20");
        let infos = marks.infos(&term);
        assert_eq!(
            infos
                .iter()
                .map(|info| info.label.as_str())
                .collect::<Vec<_>>(),
            ["line 20", "line 10"],
            "the nearest first"
        );
        term.scroll_display(Scroll::Bottom);
        assert!(marks.jump_to(&mut term, infos[1].id));
        assert_eq!(view_row(&term, 0), "line 10");
        assert!(!marks.jump_to(&mut term, 99));
    }

    #[test]
    fn a_bookmark_that_leaves_the_history_is_dropped() {
        let mut term = term_with_history(5, 20, 10, &numbered(0, 3));
        let mut marks = Bookmarks::default();
        marks.set_scrollback(10);
        assert_eq!(marks.toggle(&term, 0), Toggled::Added);
        assert_eq!(marks.toggle(&term, 2), Toggled::Added);
        feed(&mut term, &numbered(3, 13));
        marks.sync(&term);
        assert_eq!(marks.len(), 2, "still in the history");
        feed(&mut term, &numbered(13, 40));
        marks.sync(&term);
        assert!(marks.is_empty());
    }

    #[test]
    fn a_cleared_history_or_a_new_width_drops_them_all() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 30));
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, -3), Toggled::Added);
        feed(&mut term, "\x1b[3J");
        marks.sync(&term);
        assert!(marks.is_empty());

        let long: String = (0..30)
            .map(|n| format!("rather long line {n}\r\n"))
            .collect();
        let mut term = term_with_history(5, 20, 1000, &long);
        assert_eq!(marks.toggle(&term, -3), Toggled::Added);
        term.resize(crate::search::tests::Size::new(5, 12));
        marks.sync(&term);
        assert!(marks.is_empty());
    }

    #[test]
    fn a_full_screen_program_leaves_them_alone() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 30));
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, -3), Toggled::Added);
        feed(&mut term, "\x1b[?1049h");
        assert_eq!(marks.toggle(&term, 0), Toggled::Off);
        assert!(marks.rows_in_view(&term).is_empty());
        assert!(!marks.jump(&mut term, false));
        feed(&mut term, "redraw\r\n\x1b[?1049l");
        assert_eq!(marks.len(), 1);
        assert!(marks.jump(&mut term, false));
        assert_eq!(view_row(&term, 0), "line 23");
    }

    #[test]
    fn a_pane_keeps_at_most_a_hundred() {
        let term = term_with_history(5, 20, 1000, &numbered(0, 200));
        let mut marks = marks();
        for line in 0..MAX_BOOKMARKS as i32 {
            assert_eq!(marks.toggle(&term, -1 - line), Toggled::Added);
        }
        assert_eq!(marks.toggle(&term, 0), Toggled::Full);
        assert_eq!(marks.toggle(&term, -1), Toggled::Removed);
        assert_eq!(marks.toggle(&term, 0), Toggled::Added);
        marks.clear();
        assert!(marks.is_empty());
    }

    #[test]
    fn an_empty_line_has_a_label_and_control_text_is_plain() {
        let term = term_with_history(5, 20, 1000, "a\x07b\tc\r\n\r\n");
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, 0), Toggled::Added);
        assert_eq!(marks.toggle(&term, 1), Toggled::Added);
        let infos = marks.infos(&term);
        assert_eq!(infos[0].label, "(empty line)");
        assert_eq!(infos[1].label, "ab c");
    }

    #[test]
    fn a_clear_or_a_reset_drops_them_also_without_any_history() {
        for clear in ["\x1b[H\x1b[2J\x1b[3J", "\x1bc"] {
            let mut term = term_with_history(5, 20, 1000, "first\r\nsecond\r\n$ ");
            assert_eq!(term.history_size(), 0);
            let mut marks = marks();
            assert_eq!(marks.toggle(&term, 1), Toggled::Added);
            // Typing at the prompt below changes nothing.
            feed(&mut term, "echo hi");
            assert_eq!(marks.rows_in_view(&term), vec![1], "{clear:?}");
            feed(&mut term, clear);
            assert!(marks.rows_in_view(&term).is_empty(), "{clear:?}");
            assert!(marks.is_empty(), "{clear:?}");
        }
    }

    #[test]
    fn the_marked_prompt_line_may_change_and_a_cleared_screen_keeps_its_text() {
        // Marked on the cursor's row (the prompt being typed): typing keeps it.
        let mut term = term_with_history(5, 20, 1000, "first\r\n$ ");
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, line_to_mark(&term)), Toggled::Added);
        feed(&mut term, "make");
        assert_eq!(marks.rows_in_view(&term), vec![1]);
        // A clear without `3J` moves the screen into the history: the bookmark goes along.
        feed(&mut term, "\r\nbuilt\r\n\x1b[H\x1b[2J");
        assert!(term.history_size() > 0);
        assert!(marks.rows_in_view(&term).is_empty());
        assert!(marks.jump(&mut term, false));
        assert_eq!(view_row(&term, 0), "$ make");
    }

    #[test]
    fn hidden_text_is_left_out_of_the_label() {
        let term = term_with_history(5, 40, 1000, "pin: \x1b[8mhunter2\x1b[0m ok\r\n");
        let mut marks = marks();
        assert_eq!(marks.toggle(&term, 0), Toggled::Added);
        let infos = marks.infos(&term);
        let label = &infos[0].label;
        assert!(!label.contains("hunter2"), "{label}");
        assert!(
            label.starts_with("pin:") && label.ends_with("ok"),
            "{label}"
        );
    }

    #[test]
    fn any_left_follows_the_history() {
        let mut term = term_with_history(5, 20, 1000, &numbered(0, 30));
        let mut marks = marks();
        assert!(!marks.any_left(&term));
        assert_eq!(marks.toggle(&term, -3), Toggled::Added);
        assert!(marks.any_left(&term));
        feed(&mut term, "\x1b[3J");
        assert!(!marks.any_left(&term), "it left with the history");
    }
}
