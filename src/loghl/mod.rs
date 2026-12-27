// SPDX-License-Identifier: GPL-3.0-or-later
//! Log highlighting: addresses, hashes, URLs, timestamps and error words in the terminal
//! drawn in colour, entries of the user's IOC lists in a strong style; a click on one copies
//! it (see `loghl_app.rs`).
//!
//! * `detect.rs`: the detectors, pure functions over one row's characters (reusable).
//! * `ioc.rs`: the IOC list files and finding their entries in a row.
//! * here: one row's spans, the cache, the viewport and the colours.
//!
//! # Cost
//! Only the rows in view are looked at, and only when the pane is drawn anew. A row's spans
//! are kept by a hash of its cells (`search::row_hash`), so a row that only moved (scrolling,
//! new output below) is not scanned again; the cache is shared by all panes and emptied when
//! it is full or the IOC lists change. A row is scanned on its own: a match cut by a soft
//! wrap is not found.
//!
//! # Order with the other colours
//! Strongest first: the selection, search matches, the cursor, the prompt's `user@host`
//! (`userhost.rs`), then IOC entries, then the detectors. The detectors only colour text the
//! program left in the default colours (what a program coloured keeps its colours); an IOC
//! entry is drawn over program colours too. Links keep their underline (an IOC entry gets a
//! solid one of its own). Nothing of this reaches the program or the copied text.

pub mod detect;
pub mod ioc;

use std::cell::RefCell;
use std::collections::HashMap;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Rgb;

use crate::colors;
pub use detect::Kind;
pub use ioc::IocSet;

/// Most rows whose spans are kept; the cache starts afresh when it is full.
pub const MAX_CACHED_ROWS: usize = 8192;

/// How a span is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Found(Kind),
    Ioc,
}

/// A span of one row: first column, column after the last, look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: usize,
    pub last: usize,
    pub look: Look,
}

/// The look at column `col` of a row's `spans`.
pub fn look_at(spans: &[Span], col: usize) -> Option<Look> {
    spans
        .iter()
        .find(|span| (span.first..span.last).contains(&col))
        .map(|span| span.look)
}

/// The spans of one row (`chars`: one character per cell, see [`row_chars`]): the IOC
/// entries, and the detectors' matches that do not overlap one. Ordered.
pub fn row_spans(chars: &[char], iocs: &IocSet) -> Vec<Span> {
    let found = detect::find(chars);
    let hits = iocs.find(chars, &found);
    let mut spans: Vec<Span> = hits
        .iter()
        .map(|range| Span {
            first: range.start,
            last: range.end,
            look: Look::Ioc,
        })
        .collect();
    spans.extend(
        found
            .iter()
            .filter(|f| {
                !hits
                    .iter()
                    .any(|hit| hit.start < f.range.end && f.range.start < hit.end)
            })
            .map(|f| Span {
                first: f.range.start,
                last: f.range.end,
                look: Look::Found(f.kind),
            }),
    );
    spans.sort_by_key(|span| span.first);
    spans
}

/// The characters of grid line `line`, one per cell so that an index is a column: the second
/// cell of a wide character is `'\0'` (it ends every match), an empty cell a space.
pub fn row_chars(grid: &Grid<Cell>, line: i32) -> Vec<char> {
    let row = &grid[Line(line)];
    (0..grid.columns())
        .map(|col| {
            let cell = &row[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                '\0'
            } else if cell.c == '\0' {
                ' '
            } else {
                cell.c
            }
        })
        .collect()
}

/// The IOC entries and the cache of row spans.
#[derive(Default)]
pub struct Highlighter {
    iocs: IocSet,
    cache: RefCell<HashMap<u64, Vec<Span>>>,
}

impl Highlighter {
    /// New IOC lists: every row is looked at again.
    pub fn set_iocs(&mut self, iocs: IocSet) {
        self.iocs = iocs;
        self.cache.get_mut().clear();
    }

    #[cfg(test)]
    pub fn iocs(&self) -> &IocSet {
        &self.iocs
    }

    /// The spans of grid line `line`, from the cache when the row is unchanged.
    fn spans(&self, grid: &Grid<Cell>, line: i32) -> Vec<Span> {
        let hash = crate::search::row_hash(grid, line);
        if let Some(spans) = self.cache.borrow().get(&hash) {
            return spans.clone();
        }
        let spans = row_spans(&row_chars(grid, line), &self.iocs);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= MAX_CACHED_ROWS {
            cache.clear();
        }
        cache.insert(hash, spans.clone());
        spans
    }

    /// The spans of every row in view of `term`, by viewport row.
    pub fn rows<T>(&self, term: &Term<T>) -> Vec<Vec<Span>> {
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        (0..term.screen_lines())
            .map(|row| self.spans(grid, row as i32 - offset))
            .collect()
    }

    /// The text of the span at grid line `line`, column `col` (what a click copies), if it
    /// holds no control or hidden characters.
    pub fn text_at<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<String> {
        let grid = term.grid();
        let top = -(grid.history_size() as i32);
        if line < top || line >= term.screen_lines() as i32 {
            return None;
        }
        let spans = self.spans(grid, line);
        let span = spans
            .iter()
            .find(|span| (span.first..span.last).contains(&col))?;
        let chars = row_chars(grid, line);
        let text: String = chars[span.first..span.last.min(chars.len())]
            .iter()
            .filter(|c| **c != '\0')
            .collect();
        (!text.is_empty() && !text.chars().any(crate::cleantext::is_hidden)).then_some(text)
    }
}

/// The colours of the looks on one background, worked out once per frame.
pub struct Colors {
    found: [Rgb; 5],
    ioc_fg: Rgb,
    ioc_bg: Rgb,
}

/// The contrast every look keeps on its background (as the prompt's `user@host`).
const MIN_CONTRAST: f32 = 4.5;

impl Colors {
    /// From the scheme's ANSI colours (so they suit the scheme), made readable on
    /// `background`. IOC entries: the background in the scheme's red, the text in the
    /// terminal's background colour or whatever is readable on it.
    pub fn new(palette: &colors::Palette, background: Rgb) -> Self {
        let readable = |index: usize| {
            colors::readable_on(
                colors::to_iced(palette.ansi[index]),
                background,
                MIN_CONTRAST,
            )
        };
        let ioc_bg = palette.ansi[1];
        Self {
            // Url, Timestamp, Ip, Hash, Error.
            found: [
                readable(4),
                readable(2),
                readable(6),
                readable(5),
                readable(9),
            ],
            ioc_bg,
            ioc_fg: colors::readable_on(colors::to_iced(palette.background), ioc_bg, MIN_CONTRAST),
        }
    }

    /// The text colour and, for an IOC entry, the background of `look`.
    pub fn of(&self, look: Look) -> (Rgb, Option<Rgb>) {
        match look {
            Look::Ioc => (self.ioc_fg, Some(self.ioc_bg)),
            Look::Found(kind) => {
                let index = match kind {
                    Kind::Url => 0,
                    Kind::Timestamp => 1,
                    Kind::Ip => 2,
                    Kind::Hash => 3,
                    Kind::Error => 4,
                };
                (self.found[index], None)
            }
        }
    }
}

/// Whether `look` is drawn in bold (error words and IOC entries stand out).
pub fn bold(look: Look) -> bool {
    matches!(look, Look::Ioc | Look::Found(Kind::Error))
}

#[cfg(test)]
mod tests {
    use crate::cpu_time::CpuInstant;

    use super::*;
    use crate::search::tests::{feed, term_with_history};

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn ioc_entries_win_over_what_the_detectors_found() {
        let iocs = IocSet::new(["10.6.6.6".to_owned()]);
        let spans = row_spans(&chars("ERROR from 10.6.6.6 and 10.0.0.1"), &iocs);
        let looks: Vec<(usize, usize, Look)> =
            spans.iter().map(|s| (s.first, s.last, s.look)).collect();
        assert_eq!(
            looks,
            [
                (0, 5, Look::Found(Kind::Error)),
                (11, 19, Look::Ioc),
                (24, 32, Look::Found(Kind::Ip)),
            ]
        );
        assert_eq!(look_at(&spans, 11), Some(Look::Ioc));
        assert_eq!(look_at(&spans, 19), None);
    }

    #[test]
    fn the_viewport_is_read_through_the_cache_and_a_click_gets_the_text() {
        let mut term = term_with_history(4, 40, 100, "");
        feed(
            &mut term,
            "ok\r\nlogin from 10.0.0.1 failed\r\n\u{4e2d}d41d8cd98f00b204e9800998ecf8427e",
        );
        let mut lit = Highlighter::default();
        let rows = lit.rows(&term);
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_empty());
        assert_eq!(rows[1].len(), 2, "{:?}", rows[1]);
        // A wide character before the hash: two cells, the hash still a whole word.
        assert_eq!(rows[2][0].first, 2);
        assert_eq!(lit.cache.borrow().len(), 4);
        assert_eq!(lit.text_at(&term, 1, 13).as_deref(), Some("10.0.0.1"));
        assert_eq!(lit.text_at(&term, 1, 20).as_deref(), Some("failed"));
        assert_eq!(lit.text_at(&term, 1, 3), None);
        assert_eq!(
            lit.text_at(&term, 2, 3).as_deref(),
            Some("d41d8cd98f00b204e9800998ecf8427e")
        );
        assert_eq!(lit.text_at(&term, 99, 0), None);
        lit.set_iocs(IocSet::new(["10.0.0.1".to_owned()]));
        assert!(lit.cache.borrow().is_empty(), "new lists, new spans");
        assert_eq!(lit.rows(&term)[1][0].look, Look::Ioc);
    }

    #[test]
    fn the_cache_stays_bounded() {
        let lit = Highlighter::default();
        let mut term = term_with_history(2, 20, 10_000, "");
        for n in 0..MAX_CACHED_ROWS + 10 {
            feed(&mut term, &format!("\r\nrow {n}"));
            lit.rows(&term);
            assert!(lit.cache.borrow().len() <= MAX_CACHED_ROWS);
        }
    }

    /// A rough measure, not a benchmark: 10,000 rows of typical log lines, scanned once and
    /// then from the cache, with an IOC list of 100,000 entries. The numbers are printed
    /// (`cargo test loghl -- --nocapture`); the bound is loose so slow test machines pass, and
    /// it is CPU time, so a busy machine does not count.
    #[test]
    fn ten_thousand_rows_are_scanned_quickly() {
        let iocs = IocSet::new((0..100_000).map(|n| format!("host{n}.evil.example")));
        let mut lit = Highlighter::default();
        lit.set_iocs(iocs);
        let mut term = term_with_history(50, 240, 10_000, "");
        for n in 0..10_000 {
            feed(
                &mut term,
                &format!(
                    "\r\n2024-05-01T10:20:{:02}Z sshd[{n}]: Failed password for root from 10.0.{}.{} port 22 \
                     sha=e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 host{n}.evil.example",
                    n % 60,
                    n / 256 % 256,
                    n % 256
                ),
            );
        }
        let grid = term.grid();
        let lines = -(grid.history_size() as i32)..term.screen_lines() as i32;
        let count = lines.len();
        let started = CpuInstant::now();
        let spans: usize = lines.clone().map(|line| lit.spans(grid, line).len()).sum();
        let cold = started.elapsed();
        assert!(spans >= 5 * 9_000, "{spans} spans");
        // More rows than the cache holds: the warm pass takes the newest 8,000.
        let newest = lines.end - 8_000..lines.end;
        newest.clone().for_each(|line| drop(lit.spans(grid, line)));
        let started = CpuInstant::now();
        let again: usize = newest.map(|line| lit.spans(grid, line).len()).sum();
        let warm = started.elapsed();
        assert!(again >= 5 * 7_000);
        let started = CpuInstant::now();
        for _ in 0..100 {
            lit.rows(&term);
        }
        let view = started.elapsed() / 100;
        println!(
            "loghl: {count} rows scanned in {cold:?} ({:?}/row); 8000 rows from the cache in {warm:?}; \
             one 50×240 view from the cache {view:?}",
            cold / count as u32
        );
        assert!(cold.as_secs() < 10 && view.as_millis() < 100);
    }
}
