// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing the images of a pane: the view collects the cells stamped with an image link
//! while it paints the grid ([`Runs::cell`]), merges them into rectangles ([`Runs::rects`])
//! and draws each with one image, clipped to the cells that are still there ([`draw`]).

use std::collections::HashMap;

use alacritty_terminal::term::cell::{Cell, Hyperlink};
use iced::advanced::image::{FilterMethod, Image};
use iced::widget::canvas::Frame;
use iced::{Point, Rectangle, Size};

use super::{parse_uri, Store};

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

    /// The runs merged into rectangles: the same placement and columns on consecutive
    /// screen rows that are consecutive rows of the placement. Linear in the number of runs:
    /// each open rectangle is found by the run that would continue it.
    pub fn rects(&self) -> Vec<Rect> {
        let mut rects: Vec<Rect> = Vec::new();
        // (placement, column, first, end, next screen row, next placement row) -> rectangle.
        let mut open: HashMap<(u64, usize, usize, usize, i32, u32), usize> = HashMap::new();
        for run in &self.runs {
            let key = (
                run.placement,
                run.column,
                run.first,
                run.end,
                run.screen_row,
                run.image_row,
            );
            let index = match open.remove(&key) {
                Some(index) => {
                    rects[index].rows += 1;
                    index
                }
                None => {
                    rects.push(Rect {
                        placement: run.placement,
                        column: run.column,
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
                open.insert(
                    (
                        run.placement,
                        run.column,
                        run.first,
                        run.end,
                        screen_row,
                        image_row,
                    ),
                    index,
                );
            }
        }
        rects
    }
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
/// broadcast, like its text).
pub fn draw(frame: &mut Frame, runs: &Runs, store: &mut Store, cell: Size, dimmed: bool) {
    for rect in runs.rects() {
        let Some((placement, image)) = store.lookup(rect.placement) else {
            continue;
        };
        let (bounds, shown) = geometry(&rect, placement.size, cell);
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
