// SPDX-License-Identifier: GPL-3.0-or-later
//! IOC marks (SOC tools; setting `terminal.mark_iocs`, off by default): the indicators of
//! compromise the IOC search finds (`iocs::row_marks`: IPv4 and IPv6 addresses, domains, URLs,
//! e-mail addresses, MD5/SHA-1/SHA-256/SHA-512 hashes) get a dotted underline in the visible
//! output of every pane. A right click on a marked value offers "Copy IOC", "Copy IOC
//! defanged" and, as always, "Find IOCs" (the IOC card over the selection or scrollback).
//!
//! # Cost
//! The same path as log highlighting (`loghl/`): only the rows in view, only when the pane is
//! drawn anew, the characters of a row as `loghl::row_chars` gives them (a wide character's
//! second cell ends a match), the marks of a row kept by a hash of its cells
//! (`search::row_hash`, a row that only moved is not scanned again) in a cache of at most
//! [`MAX_CACHED_ROWS`] rows, emptied when full. Per drawing of a pane at most
//! [`MAX_SCANS_PER_FRAME`] rows are scanned that the cache does not know (a taller pane gets
//! the rest the next time it is drawn), each only in its first [`MAX_ROW_CHARS`] columns. The
//! defanged forms (`evil[.]example`) are not marked in the output: the IOC card reads them.
//!
//! # With log highlighting and the other colours
//! A mark never changes the colours of the text: whatever colours it (the program, the
//! selection, search matches, the prompt's `user@host`, log highlighting's colours and IOC list
//! entries) keeps its colours, and the mark adds a dotted line under the cells in a colour of
//! its own (the scheme's yellow, made readable on the background). A cell that is underlined
//! already (by the program, or as an entry of log highlighting's IOC lists, which has a solid
//! line) keeps that line instead; a program's link (OSC 8) draws its link line over it. So log
//! highlighting says what kind of text it is by colour, the mark says "an IOC the IOC search
//! takes" by the line, and both can be on.
//!
//! # Presentation mode
//! The mark does not change the text, so masked cells stay masked. A copy from the menu is
//! masked before it is defanged (the masking would not recognise `db-7[.]example[.]net`).

//!
//! This file is the part without the app (the fuzz crate builds it with `view.rs`); the
//! setting, the menu and the copies are in `ioc_marks_app.rs`.

use std::cell::RefCell;
use std::collections::HashMap;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::term::Term;

use crate::modules::soc::iocs::{self, Kind};

/// Most rows whose marks are kept; the cache starts afresh when it is full.
pub const MAX_CACHED_ROWS: usize = 8192;
/// Most rows scanned anew in one drawing of a pane.
pub const MAX_SCANS_PER_FRAME: usize = 256;
/// The columns of a row that are scanned.
pub const MAX_ROW_CHARS: usize = 1024;

/// A marked value in one row: first column, column after the last, kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub first: usize,
    pub last: usize,
    pub kind: Kind,
}

/// Whether column `col` of a row with `marks` is marked.
pub fn marked(marks: &[Mark], col: usize) -> bool {
    marks
        .iter()
        .any(|mark| (mark.first..mark.last).contains(&col))
}

/// The marks of one row (`chars`: one character per cell, see `loghl::row_chars`).
pub fn row_marks(chars: &[char]) -> Vec<Mark> {
    let chars = &chars[..chars.len().min(MAX_ROW_CHARS)];
    iocs::row_marks(chars)
        .into_iter()
        .map(|(range, kind)| Mark {
            first: range.start,
            last: range.end,
            kind,
        })
        .collect()
}

/// The cache of row marks, shared by all panes.
#[derive(Default)]
pub struct Marker {
    cache: RefCell<HashMap<u64, Vec<Mark>>>,
}

impl Marker {
    /// The marks of grid line `line` from the cache, or scanned when `budget` allows (it is
    /// counted down); `None` when neither.
    fn marks(&self, grid: &Grid<Cell>, line: i32, budget: &mut usize) -> Option<Vec<Mark>> {
        let hash = crate::search::row_hash(grid, line);
        if let Some(marks) = self.cache.borrow().get(&hash) {
            return Some(marks.clone());
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let marks = row_marks(&crate::loghl::row_chars(grid, line));
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= MAX_CACHED_ROWS {
            cache.clear();
        }
        cache.insert(hash, marks.clone());
        Some(marks)
    }

    /// The marks of every row in view of `term`, by viewport row.
    pub fn rows<T>(&self, term: &Term<T>) -> Vec<Vec<Mark>> {
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let mut budget = MAX_SCANS_PER_FRAME;
        (0..term.screen_lines())
            .map(|row| {
                self.marks(grid, row as i32 - offset, &mut budget)
                    .unwrap_or_default()
            })
            .collect()
    }

    /// The marked value at grid line `line`, column `col`, if it holds no control or hidden
    /// characters.
    pub fn value_at<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<(Kind, String)> {
        let grid = term.grid();
        let top = -(grid.history_size() as i32);
        if line < top || line >= term.screen_lines() as i32 {
            return None;
        }
        let marks = self.marks(grid, line, &mut 1)?;
        let mark = marks
            .iter()
            .find(|mark| (mark.first..mark.last).contains(&col))?;
        let chars = crate::loghl::row_chars(grid, line);
        // A cached mark of a row that another pane's row hashed the same: never past the row.
        let text: String = chars
            .get(mark.first..mark.last.min(chars.len()))?
            .iter()
            .filter(|c| **c != '\0')
            .collect();
        (!text.is_empty() && !text.chars().any(crate::cleantext::is_hidden))
            .then_some((mark.kind, text))
    }

    #[cfg(test)]
    fn cached(&self) -> usize {
        self.cache.borrow().len()
    }
}

#[cfg(test)]
mod tests;
