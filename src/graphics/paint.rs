// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing the images of a pane: the view collects the cells stamped with an image link
//! while it paints the grid ([`Runs::cell`]), merges them into rectangles ([`Runs::rects`])
//! and draws each with one image, clipped to the cells that are still there ([`draw`]).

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
        match self.runs.last_mut() {
            Some(run)
                if run.placement == placement
                    && run.image_row == image_row
                    && run.screen_row == row
                    && run.end == col =>
            {
                run.end += 1;
            }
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
    /// screen rows that are consecutive rows of the placement.
    pub fn rects(&self) -> Vec<Rect> {
        let mut rects: Vec<Rect> = Vec::new();
        for run in &self.runs {
            let merged = rects.iter_mut().rev().find(|rect| {
                rect.placement == run.placement
                    && rect.column == run.column
                    && rect.first == run.first
                    && rect.end == run.end
                    && rect.top + rect.rows as i32 == run.screen_row
                    && rect.image_row + rect.rows == run.image_row
            });
            match merged {
                Some(rect) => rect.rows += 1,
                None => rects.push(Rect {
                    placement: run.placement,
                    column: run.column,
                    top: run.screen_row,
                    image_row: run.image_row,
                    rows: 1,
                    first: run.first,
                    end: run.end,
                }),
            }
        }
        rects
    }
}

/// Where a rectangle's placement is drawn and the part of it to show (in pixels).
pub fn geometry(rect: &Rect, size: (f32, f32), cell: Size) -> (Rectangle, Rectangle) {
    let image = Rectangle::new(
        Point::new(
            rect.column as f32 * cell.width,
            (rect.top - rect.image_row as i32) as f32 * cell.height,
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
            .opacity(if dimmed { 0.5 } else { 1.0 });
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
