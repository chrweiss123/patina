// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing the images of a pane: the view collects the cells stamped with an image link
//! while it paints the grid ([`Runs::cell`]), merges them into rectangles ([`Runs::rects_for`])
//! and draws each with one image, clipped to the cells that are still there ([`draw`]).
//!
//! A row of a placement is drawn where its cells are. Its link names the column the row was
//! placed at, but the terminal core moves cells sideways on its own (deleting or inserting
//! characters, insert mode) and all cells of a row share one link, so that column can be stale:
//! a row whose cells on a screen row lie left of it starts at its leftmost cell, and one whose
//! cells reach past its width ends at its rightmost cell ([`drawn_start`]).

use std::collections::HashMap;

use alacritty_terminal::term::cell::{Cell, Hyperlink};
use iced::advanced::image::{FilterMethod, Image};
use iced::alignment::Vertical;
use iced::widget::canvas::{Frame, Stroke, Text};
use iced::widget::text::{Alignment, LineHeight, Shaping};
use iced::{Pixels, Point, Rectangle, Size};

use super::{parse_uri, Placement, Store};

/// Cells of one row of a placement on one screen row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    placement: u64,
    /// The row of the placement.
    image_row: u32,
    /// The placement's first column.
    column: usize,
    screen_row: i32,
    first: usize,
    /// Exclusive.
    end: usize,
}

/// A part of a placement still on screen: whole cells, `rows` screen rows from `top`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub placement: u64,
    /// The screen column the placement's first column is drawn at.
    pub column: usize,
    pub top: i32,
    /// The placement's row at `top`.
    pub image_row: u32,
    pub rows: u32,
    pub first: usize,
    pub end: usize,
}

/// What an image link names: placement, row of it, first column.
type Anchor = (u64, u32, usize);

/// Collects the image cells while the grid is painted (nothing is allocated for a screen
/// without images; the last link looked at is remembered for the next cell).
#[derive(Default)]
pub struct Runs {
    runs: Vec<Run>,
    last: Option<(Hyperlink, Option<Anchor>)>,
}

impl Runs {
    /// Looks at the cell at (`row`, `col`) of the screen.
    pub fn cell(&mut self, row: i32, col: usize, cell: &Cell) {
        let Some(link) = cell.hyperlink() else {
            return;
        };
        let parsed = match &self.last {
            Some((last, parsed)) if *last == link => *parsed,
            _ => {
                let parsed = parse_uri(link.uri());
                self.last = Some((link, parsed));
                parsed
            }
        };
        let Some((placement, image_row, column)) = parsed else {
            return;
        };
        let count = self.runs.len();
        match self.runs.last_mut() {
            Some(run)
                if run.placement == placement
                    && run.image_row == image_row
                    && run.screen_row == row
                    && run.end == col =>
            {
                run.end += 1;
            }
            // More pieces than real images can make on one screen: the rest is not drawn.
            _ if count >= MAX_RUNS => {}
            _ => self.runs.push(Run {
                placement,
                image_row,
                column,
                screen_row: row,
                first: col,
                end: col + 1,
            }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// The rectangles to draw for the placements of `store` (see [`Runs::rects_in`]).
    pub fn rects_for(&self, store: &Store) -> Vec<Rect> {
        self.rects_in(|placement| store.placements.get(&placement).map(Placement::columns))
    }

    /// The rectangles for placements of unknown width.
    #[cfg(test)]
    pub fn rects(&self) -> Vec<Rect> {
        self.rects_in(|_| None)
    }

    /// The runs merged into rectangles: the same placement and columns on consecutive
    /// screen rows that are consecutive rows of the placement, each row drawn where its cells
    /// are (see the module documentation). `width`: the whole cells a placement covers, if it
    /// is known. Linear in the number of runs: each open rectangle is found by the run that
    /// would continue it.
    fn rects_in(&self, mut width: impl FnMut(u64) -> Option<usize>) -> Vec<Rect> {
        // The leftmost cell and the end of the cells of each placement row on each screen row.
        let mut spans: HashMap<(u64, u32, i32), (usize, usize)> = HashMap::new();
        for run in &self.runs {
            let span = spans
                .entry((run.placement, run.image_row, run.screen_row))
                .or_insert((run.first, run.end));
            span.0 = span.0.min(run.first);
            span.1 = span.1.max(run.end);
        }
        let mut rects: Vec<Rect> = Vec::new();
        // (placement, column, first, end, next screen row, next placement row) -> rectangle.
        let mut open: HashMap<(u64, usize, usize, usize, i32, u32), usize> = HashMap::new();
        for run in &self.runs {
            let (first, end) = spans
                .get(&(run.placement, run.image_row, run.screen_row))
                .copied()
                .unwrap_or((run.first, run.end));
            let column = drawn_start(run.column, first, end, width(run.placement));
            let key = |screen_row, image_row| {
                (
                    run.placement,
                    column,
                    run.first,
                    run.end,
                    screen_row,
                    image_row,
                )
            };
            let index = match open.remove(&key(run.screen_row, run.image_row)) {
                Some(index) => {
                    rects[index].rows += 1;
                    index
                }
                None => {
                    rects.push(Rect {
                        placement: run.placement,
                        column,
                        top: run.screen_row,
                        image_row: run.image_row,
                        rows: 1,
                        first: run.first,
                        end: run.end,
                    });
                    rects.len() - 1
                }
            };
            if let (Some(screen_row), Some(image_row)) =
                (run.screen_row.checked_add(1), run.image_row.checked_add(1))
            {
                open.insert(key(screen_row, image_row), index);
            }
        }
        rects
    }
}

/// The screen column a row of a placement is drawn from: `placed`, the column its link names,
/// unless its cells on the screen row (`first` up to `end`, exclusive) were moved sideways out
/// of the area from there: left of it (the row then starts at its leftmost cell), or past its
/// `width` when that is known (the row then ends at its rightmost cell). Cells overwritten or
/// erased only leave gaps and move nothing. Never right of `first`: every cell of the row is
/// covered by the image.
fn drawn_start(placed: usize, first: usize, end: usize, width: Option<usize>) -> usize {
    let moved_right = width.map_or(placed, |width| placed.max(end.saturating_sub(width)));
    moved_right.min(first)
}

/// Most pieces of image rows collected for one frame.
const MAX_RUNS: usize = 16_384;

/// Where a rectangle's placement is drawn and the part of it to show (in pixels).
pub fn geometry(rect: &Rect, size: (f32, f32), cell: Size) -> (Rectangle, Rectangle) {
    let image = Rectangle::new(
        Point::new(
            rect.column as f32 * cell.width,
            (i64::from(rect.top) - i64::from(rect.image_row)) as f32 * cell.height,
        ),
        Size::new(size.0 * cell.width, size.1 * cell.height),
    );
    let shown = Rectangle::new(
        Point::new(
            rect.first as f32 * cell.width,
            rect.top as f32 * cell.height,
        ),
        Size::new(
            (rect.end - rect.first) as f32 * cell.width,
            rect.rows as f32 * cell.height,
        ),
    );
    (image, shown)
}

/// Draws the images of `runs` over the cells (half transparent for a pane left out of a
/// broadcast, like its text). While presentation mode is on (`hidden`) each shows as a neutral
/// box with a short label instead ([`placeholder`]): a picture can show as much as any text.
/// It is decided at each frame, so images that came before the mode was turned on are hidden
/// too, and come back when it is turned off.
pub fn draw(
    frame: &mut Frame,
    runs: &Runs,
    store: &mut Store,
    cell: Size,
    dimmed: bool,
    hidden: bool,
) {
    for rect in runs.rects_for(store) {
        let Some((placement, image)) = store.lookup(rect.placement) else {
            continue;
        };
        let (bounds, shown) = geometry(&rect, placement.size, cell);
        if hidden {
            placeholder(frame, shown, cell);
            continue;
        }
        let picture = Image::new(image.handle.clone())
            .filter_method(FilterMethod::Linear)
            .snap(true)
            .opacity(if dimmed { 0.5_f32 } else { 1.0_f32 });
        if shown.contains(bounds.position())
            && shown.x + shown.width >= bounds.x + bounds.width
            && shown.y + shown.height >= bounds.y + bounds.height
        {
            frame.draw_image(bounds, picture);
        } else {
            frame.with_clip(shown, |frame| frame.draw_image(bounds, picture));
        }
    }
}

/// The label of a hidden image.
pub const HIDDEN_LABEL: &str = "Image hidden (presentation mode)";

/// What stands in the place of an image while presentation mode is on: the visible part of it
/// (`shown`) filled with the card colour and outlined, with [`HIDDEN_LABEL`] cut at its edge.
fn placeholder(frame: &mut Frame, shown: Rectangle, cell: Size) {
    let t = crate::theme::tokens();
    frame.fill_rectangle(shown.position(), shown.size(), t.card);
    frame.stroke_rectangle(
        shown.position(),
        shown.size(),
        Stroke::default().with_color(t.line).with_width(1.0),
    );
    frame.with_clip(shown, |frame| {
        frame.fill_text(Text {
            content: crate::i18n::tr(HIDDEN_LABEL).to_owned(),
            position: Point::new(
                shown.x + cell.width / 2.0,
                shown.y + shown.height.min(cell.height * 2.0) / 2.0,
            ),
            max_width: (shown.width - cell.width).max(0.0),
            color: t.text_secondary,
            size: Pixels(cell.height * 0.7),
            line_height: LineHeight::default(),
            font: crate::fonts::UI_FONT,
            align_x: Alignment::Left,
            align_y: Vertical::Center,
            shaping: Shaping::Advanced,
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics::uri;

    fn cell_with(placement: u64, row: u32, column: usize) -> Cell {
        let mut cell = Cell::default();
        let uri = uri(placement, row, column);
        cell.set_hyperlink(Some(Hyperlink::new(Some(uri.clone()), uri)));
        cell
    }

    #[test]
    fn rows_of_a_placement_merge_into_one_rectangle() {
        let mut runs = Runs::default();
        for row in 0..3 {
            for col in 2..5 {
                runs.cell(row, col, &cell_with(7, row as u32, 2));
            }
            // Plain cells and other links between them change nothing.
            runs.cell(row, 6, &Cell::default());
        }
        assert_eq!(
            runs.rects(),
            [Rect {
                placement: 7,
                column: 2,
                top: 0,
                image_row: 0,
                rows: 3,
                first: 2,
                end: 5
            }]
        );
    }

    #[test]
    fn partly_visible_and_overwritten_placements_give_clipped_parts() {
        let mut runs = Runs::default();
        // Scrolled: the first screen row shows row 4 of the placement.
        runs.cell(0, 0, &cell_with(1, 4, 0));
        runs.cell(0, 1, &cell_with(1, 4, 0));
        // The next row had its first cell overwritten.
        runs.cell(1, 1, &cell_with(1, 5, 0));
        let rects = runs.rects();
        assert_eq!(rects.len(), 2);
        let cell = Size::new(8.0, 16.0);
        let (image, shown) = geometry(&rects[0], (2.0, 6.0), cell);
        assert_eq!(
            image,
            Rectangle::new(Point::new(0.0, -64.0), Size::new(16.0, 96.0))
        );
        assert_eq!(
            shown,
            Rectangle::new(Point::new(0.0, 0.0), Size::new(16.0, 16.0))
        );
        let (_, shown) = geometry(&rects[1], (2.0, 6.0), cell);
        assert_eq!(
            shown,
            Rectangle::new(Point::new(8.0, 16.0), Size::new(8.0, 16.0))
        );
    }

    #[test]
    fn many_runs_merge_in_linear_time_and_are_capped() {
        let mut runs = Runs::default();
        let started = std::time::Instant::now();
        // 50 000 placements, one cell each (more than the cap).
        for n in 0..50_000u64 {
            let (row, col) = ((n / 400) as i32, (n % 400) as usize);
            runs.cell(row, col, &cell_with(n + 1, 0, col));
        }
        let rects = runs.rects();
        assert_eq!(rects.len(), MAX_RUNS);
        // A tall placement: every row continues the one above.
        let mut tall = Runs::default();
        for row in 0..MAX_RUNS as i32 {
            tall.cell(row, 0, &cell_with(1, row as u32, 0));
        }
        assert_eq!(tall.rects().len(), 1);
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn extreme_rows_neither_overflow_nor_merge() {
        // Hand-made runs at the ends of the number ranges (links never carry such rows).
        let mut runs = Runs::default();
        for (row, image_row) in [(0, u32::MAX), (1, 0), (i32::MAX, 5)] {
            runs.runs.push(Run {
                placement: 1,
                image_row,
                column: 0,
                screen_row: row,
                first: 0,
                end: 1,
            });
        }
        let rects = runs.rects();
        assert_eq!(rects.len(), 3);
        let (image, _) = geometry(&rects[0], (1.0, 1.0), Size::new(8.0, 16.0));
        assert!(image.y < 0.0);
    }

    #[test]
    fn rows_moved_sideways_are_drawn_where_their_cells_are() {
        // Each row was placed at column 4 and is 3 cells wide.
        let mut runs = Runs::default();
        // Moved left by two (characters deleted before it).
        for col in 2..5 {
            runs.cell(0, col, &cell_with(1, 0, 4));
        }
        // Moved right by two (characters inserted before it).
        for col in 6..9 {
            runs.cell(1, col, &cell_with(1, 1, 4));
        }
        // Its first cell overwritten: nothing moved.
        for col in 5..7 {
            runs.cell(2, col, &cell_with(1, 2, 4));
        }
        // Its middle cell overwritten: two pieces, nothing moved.
        runs.cell(3, 4, &cell_with(1, 3, 4));
        runs.cell(3, 6, &cell_with(1, 3, 4));
        // Moved left by six with its first two cells deleted: drawn from the cell that is left.
        runs.cell(4, 0, &cell_with(1, 4, 4));
        let columns = |rects: Vec<Rect>| rects.iter().map(|rect| rect.column).collect::<Vec<_>>();
        assert_eq!(columns(runs.rects_in(|_| Some(3))), [2, 6, 4, 4, 4, 0]);
        // Without the width only a move to the left shows.
        assert_eq!(columns(runs.rects()), [2, 4, 4, 4, 4, 0]);
        // Every rectangle starts at or left of its first cell.
        assert!(runs
            .rects_in(|_| Some(3))
            .iter()
            .all(|rect| rect.column <= rect.first));
    }

    #[test]
    fn a_placement_cut_at_the_right_edge_shows_its_left_part() {
        let mut runs = Runs::default();
        for col in 3..6 {
            runs.cell(0, col, &cell_with(2, 0, 3));
        }
        let rect = runs.rects()[0];
        let (image, shown) = geometry(&rect, (10.0, 1.0), Size::new(8.0, 16.0));
        assert_eq!(image.width, 80.0);
        assert_eq!(shown.width, 24.0);
        assert_eq!(image.x, shown.x);
    }
}
