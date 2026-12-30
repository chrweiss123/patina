// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation mode: what the screen shows (the terminal text, the pane header's
//! `user@host`, tab and window titles) and what is copied has IP addresses, host names, user
//! names, tokens and passwords, e-mail addresses and the user's own patterns masked, for
//! screen sharing and demos.
//!
//! The detection is the evidence redaction's (`evidence::redact`): the same patterns, the
//! same names, the same linear engine with its time limit (a line that takes too long is
//! masked whole: fail closed). Only the replacement differs: every character of a find
//! becomes [`MASK`] in its own cell, so the grid never shifts and a reader still sees that
//! something stood there. Blanks inside a find stay blank.
//!
//! The terminal is searched per logical line (rows joined where a long line wrapped, so a
//! token broken over two rows is still found) and each line's result is kept in a small
//! cache, so a redraw of unchanged text costs one hash lookup per line.
//!
//! Masking is display-only: the programs in the panes, the logs and the scrollback still
//! hold the real text (see `docs/presentation-mode.md`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::Term;

use crate::modules::case::evidence::redact::{self, Category, Redactor};

/// What a masked character is drawn and copied as (one cell wide).
pub const MASK: char = '\u{2022}';
/// Most lines whose result is kept; the cache starts over when it is full.
const MAX_CACHED: usize = 4096;
/// Most rows looked at above the shown ones (the start of a wrapped line or of a private
/// key) and most rows joined into one logical line.
const MAX_ROWS: usize = 256;

/// The finds of one line (byte ranges) and whether a private key goes on after it.
type Found = (Arc<[Range<usize>]>, bool);

/// The masking of one setting and one set of known names.
pub struct Masker {
    /// Tells this masking from the ones before it (a text editor highlights again).
    id: u64,
    redactor: RefCell<Redactor>,
    /// (inside a private key before the line, the line) → what was found.
    cache: RefCell<HashMap<(bool, String), Found>>,
    /// Own patterns that cannot be used (they are skipped).
    skipped: usize,
}

impl std::fmt::Debug for Masker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the names: they are what the mode hides.
        f.debug_struct("Masker")
            .field("skipped", &self.skipped)
            .finish_non_exhaustive()
    }
}

impl Masker {
    /// Masks `categories`; own patterns from `patterns`, the names Patina knows from `hosts`
    /// and `users` (besides the generic patterns).
    pub fn new(
        categories: &[Category],
        patterns: &[String],
        hosts: Vec<String>,
        users: Vec<String>,
    ) -> Masker {
        let (custom, errors) = if categories.contains(&Category::Custom) {
            redact::compile_custom(patterns)
        } else {
            (Vec::new(), Vec::new())
        };
        let options = redact::Options {
            categories: categories.iter().copied().collect(),
            custom,
            known_hosts: hosts,
            known_users: users,
        };
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Masker {
            id: NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            redactor: RefCell::new(Redactor::new(options)),
            cache: RefCell::default(),
            skipped: errors.len(),
        }
    }

    /// How many own patterns cannot be used (they are skipped).
    pub fn skipped(&self) -> usize {
        self.skipped
    }

    /// Tells this masking from every other one.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// What is masked in `line` (byte ranges, sorted).
    pub fn finds(&self, line: &str) -> Arc<[Range<usize>]> {
        self.line(false, line).0
    }

    /// The finds of `line`, which starts inside a private key or not (`key`).
    fn line(&self, key: bool, line: &str) -> Found {
        let cache_key = (key, line.to_owned());
        if let Some(found) = self.cache.borrow().get(&cache_key) {
            return found.clone();
        }
        let found = {
            let mut redactor = self.redactor.borrow_mut();
            redactor.in_private_key = key;
            let ranges: Arc<[Range<usize>]> = redactor.ranges(line).into();
            (ranges, redactor.in_private_key)
        };
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= MAX_CACHED {
            cache.clear();
        }
        cache.insert(cache_key, found.clone());
        found
    }

    /// `text` (lines separated by `\n`) with every character of a find replaced by [`MASK`]:
    /// what a copy holds while the mode is on.
    pub fn text(&self, text: &str) -> String {
        let mut key = false;
        let mut out = String::with_capacity(text.len());
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                out.push('\n');
            }
            let (ranges, after) = self.line(key, line);
            key = after;
            for (at, c) in line.char_indices() {
                out.push(if hidden(&ranges, at, c) { MASK } else { c });
            }
        }
        out
    }

    /// The cells to mask in each shown row of `term` (columns, sorted ranges), indexed by the
    /// row on the screen.
    pub fn rows<T>(&self, term: &Term<T>) -> Vec<Vec<Range<usize>>> {
        let grid = term.grid();
        let lines = term.screen_lines();
        let columns = grid.columns();
        let mut out = vec![Vec::new(); lines];
        if lines == 0 || columns == 0 {
            return out;
        }
        let topmost = -(grid.history_size() as i32);
        let bottom = lines as i32 - 1;
        let first_shown = -(grid.display_offset() as i32);
        let last_shown = first_shown + bottom;
        let wraps = |line: i32| {
            grid[Line(line)][Column(columns - 1)]
                .flags
                .contains(Flags::WRAPLINE)
        };
        // The top row may go on a line that started above it.
        let mut start = first_shown;
        while start > topmost && first_shown - start < MAX_ROWS as i32 && wraps(start - 1) {
            start -= 1;
        }
        let key = self.key_above(grid, start, topmost, columns);
        let mut key = key;
        let mut line = start;
        while line <= last_shown {
            let mut text = String::new();
            let mut cells: Vec<(usize, i32, usize)> = Vec::new();
            let first = line;
            loop {
                push_row(grid, line, columns, &mut text, &mut cells);
                let more = wraps(line) && line < bottom && line - first < MAX_ROWS as i32;
                line += 1;
                if !more {
                    break;
                }
            }
            let (ranges, after) = self.line(key, &text);
            key = after;
            if ranges.is_empty() {
                continue;
            }
            let mut chars = text.char_indices();
            for &(byte, at_line, column) in &cells {
                let c = chars.next().map_or(' ', |(_, c)| c);
                let row = at_line - first_shown;
                if !(0..lines as i32).contains(&row) || !hidden(&ranges, byte, c) {
                    continue;
                }
                let row = &mut out[row as usize];
                match row.last_mut() {
                    Some(last) if last.end == column => last.end = column + 1,
                    _ => row.push(column..column + 1),
                }
            }
        }
        out
    }

    /// Whether the logical line at `start` begins inside a private key: the rows above that
    /// could be a key's body are walked up (at most [`MAX_ROWS`]) and fed in from the row
    /// above them, which may hold the key's start.
    fn key_above(&self, grid: &Grid<Cell>, start: i32, topmost: i32, columns: usize) -> bool {
        let mut from = start;
        while from > topmost
            && start - from < MAX_ROWS as i32
            && redact::pem_line(&row_string(grid, from - 1, columns))
        {
            from -= 1;
        }
        if from == start || from == topmost {
            return false;
        }
        let mut key = false;
        for line in from - 1..start {
            key = self.line(key, &row_string(grid, line, columns)).1;
        }
        key
    }
}

/// Whether the character `c` at byte `at` is masked: inside a find, and no blank.
fn hidden(ranges: &[Range<usize>], at: usize, c: char) -> bool {
    c != ' ' && ranges.iter().any(|range| range.contains(&at))
}

/// Appends the text of grid line `line` to `text` and where each character came from (byte,
/// line, column) to `cells`: the halves of a wide character once, hidden and empty cells as
/// blanks (as `session::row_text`).
fn push_row(
    grid: &Grid<Cell>,
    line: i32,
    columns: usize,
    text: &mut String,
    cells: &mut Vec<(usize, i32, usize)>,
) {
    let row = &grid[Line(line)];
    for column in 0..columns {
        let cell = &row[Column(column)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        let c = if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' {
            ' '
        } else {
            cell.c
        };
        cells.push((text.len(), line, column));
        text.push(c);
    }
}

/// The text of grid line `line`.
fn row_string(grid: &Grid<Cell>, line: i32, columns: usize) -> String {
    let mut text = String::new();
    push_row(grid, line, columns, &mut text, &mut Vec::new());
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::{term_with_history, Quiet};

    fn all() -> Masker {
        Masker::new(
            &Category::ALL,
            &["Projekt-[0-9]+".to_owned()],
            vec!["db-live-1.example.com".to_owned()],
            vec!["alice".to_owned()],
        )
    }

    fn term(columns: usize, lines: usize, input: &str) -> Term<Quiet> {
        term_with_history(lines, columns, 100, input)
    }

    fn dots(count: usize) -> String {
        MASK.to_string().repeat(count)
    }

    /// The shown rows with their masked cells replaced, as the view draws them.
    fn shown(masker: &Masker, term: &Term<Quiet>) -> Vec<String> {
        let rows = masker.rows(term);
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        (0..term.screen_lines())
            .map(|row| {
                let mut text = String::new();
                let mut cells = Vec::new();
                push_row(
                    grid,
                    row as i32 - offset,
                    grid.columns(),
                    &mut text,
                    &mut cells,
                );
                let mut out = String::new();
                for ((_, _, column), c) in cells.iter().zip(text.chars()) {
                    let masked = rows[row].iter().any(|range| range.contains(column));
                    out.push(if masked { MASK } else { c });
                }
                out.trim_end().to_owned()
            })
            .collect()
    }

    #[test]
    fn text_masks_every_category_in_place() {
        let masker = all();
        let cases = [
            ("ping 10.20.30.40", format!("ping {}", dots(11))),
            ("ssh db-live-1.example.com", format!("ssh {}", dots(21))),
            (
                "alice@db-live-1 ~ $",
                format!("{}@{} ~ $", dots(5), dots(9)),
            ),
            (
                "export GH=ghp_0123456789abcdefghijABCDEFGHIJ012345",
                format!("export GH={}", dots(40)),
            ),
            (
                "password=hunter2 rest",
                format!("password={} rest", dots(7)),
            ),
            ("mail bob@example.org now", format!("mail {} now", dots(15))),
            ("see Projekt-42 here", format!("see {} here", dots(10))),
            ("nothing to see", "nothing to see".to_owned()),
        ];
        for (input, output) in cases {
            let masked = masker.text(input);
            assert_eq!(masked, output, "{input}");
            // Same width: the grid never shifts.
            assert_eq!(masked.chars().count(), input.chars().count());
        }
    }

    #[test]
    fn only_the_ticked_categories_are_masked() {
        let masker = Masker::new(&[Category::Ip], &[], Vec::new(), Vec::new());
        assert_eq!(
            masker.text("10.0.0.1 password=x bob@example.org"),
            format!("{} password=x bob@example.org", dots(8))
        );
        let none = Masker::new(&[], &[], Vec::new(), Vec::new());
        assert_eq!(none.text("10.0.0.1"), "10.0.0.1");
    }

    #[test]
    fn invalid_own_patterns_are_counted_and_skipped() {
        let masker = Masker::new(
            &[Category::Custom],
            &["(?=x)y".to_owned(), "ok[0-9]".to_owned()],
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(masker.skipped(), 1);
        assert_eq!(masker.text("ok7 y"), format!("{} y", dots(3)));
        // Not ticked: not compiled, nothing reported.
        let off = Masker::new(
            &[Category::Ip],
            &["(?=x)y".to_owned()],
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(off.skipped(), 0);
    }

    #[test]
    fn a_private_key_is_masked_across_lines() {
        let masker = all();
        let text = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\nQUFBQUFBQUFBQUFBQUFB\n-----END OPENSSH PRIVATE KEY-----\nafter";
        let masked = masker.text(text);
        let lines: Vec<&str> = masked.lines().collect();
        assert_eq!(lines[1], dots(24));
        assert_eq!(lines[2], dots(20));
        assert_eq!(lines[4], "after");
    }

    #[test]
    fn rows_mask_cells_in_place_and_follow_wrapped_lines() {
        let masker = all();
        // 20 columns: the token wraps into the second row.
        let term = term(
            20,
            4,
            "x ghp_0123456789abcdefghijABCDEFGHIJ012345 y\r\nip 10.1.2.3 end",
        );
        let rows = shown(&masker, &term);
        assert_eq!(rows[0], format!("x {}", dots(18)));
        assert_eq!(rows[1], dots(20));
        assert_eq!(rows[2], format!("{} y", dots(2)));
        assert_eq!(rows[3], format!("ip {} end", dots(8)));
    }

    #[test]
    fn rows_see_a_key_that_started_above_the_screen() {
        let masker = all();
        let mut input = String::from("-----BEGIN RSA PRIVATE KEY-----\r\n");
        for _ in 0..6 {
            input.push_str("MIIEowIBAAKCAQEAuTQZ1Q\r\n");
        }
        // Three lines on the screen: the key's start scrolled into the history.
        let term = term(40, 3, &input);
        let rows = shown(&masker, &term);
        assert_eq!(rows[0], dots(22));
        assert_eq!(rows[1], dots(22));
    }

    #[test]
    fn wide_characters_keep_their_cells() {
        let masker = all();
        let term = term(20, 1, "\u{4e2d} 10.0.0.1 \u{4e2d}");
        let rows = masker.rows(&term);
        // The wide character takes columns 0 and 1; the address 3..11.
        assert_eq!(rows[0], vec![3..11]);
    }

    #[test]
    fn results_are_cached_per_line() {
        let masker = all();
        assert_eq!(masker.text("10.0.0.1"), dots(8));
        assert_eq!(masker.cache.borrow().len(), 1);
        assert_eq!(masker.text("10.0.0.1"), dots(8));
        assert_eq!(masker.cache.borrow().len(), 1);
    }
}
