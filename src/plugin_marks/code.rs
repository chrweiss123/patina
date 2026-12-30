// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks a plugin decides in code (`marks(text)` of the interface). The plugin is shown the text
//! of one pane's screen, only with the rights `dock.mark` and `pane.read`, at most 64 KiB and
//! never while presenting; it answers byte offsets, which are checked against the text before they
//! get here (`patina_plugin_host::check::check_marks`). What comes back is turned into columns of
//! the rows the plugin saw and kept for exactly that screen: when the screen changes the marks
//! are not drawn any more, until the plugin answers for the new one.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Term;

use super::{Look, Mark, MAX_MARKS_PER_ROW, MAX_ROW_CHARS};

/// The longest text handed to a plugin.
pub const MAX_TEXT: usize = 64 << 10;

/// The text of a screen as a plugin gets it: a line per row, one character per column, blanks at
/// the end cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// Where each row starts in `text` (the lines that did not fit are left out).
    starts: Vec<usize>,
    /// The screen this is the text of (see [`screen_hash`]).
    pub view: u64,
}

/// What identifies the screen: its rows, in order.
pub fn screen_hash<T>(term: &Term<T>) -> u64 {
    let grid = term.grid();
    let offset = grid.display_offset() as i32;
    (0..term.screen_lines()).fold(0xcbf2_9ce4_8422_2325_u64, |hash, row| {
        (hash ^ crate::search::row_hash(grid, row as i32 - offset)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The text of the screen. `None` when it is empty (nothing to mark).
pub fn shown<T>(term: &Term<T>) -> Option<Shown> {
    let grid = term.grid();
    let offset = grid.display_offset() as i32;
    let mut text = String::new();
    let mut starts = Vec::new();
    for row in 0..term.screen_lines() {
        let chars = crate::loghl::row_chars(grid, row as i32 - offset);
        let line: String = chars
            .iter()
            .take(MAX_ROW_CHARS)
            .map(|c| if *c == '\0' { ' ' } else { *c })
            .collect();
        let line = line.trim_end_matches(' ');
        if text.len() + line.len() + 1 > MAX_TEXT {
            break;
        }
        starts.push(text.len());
        text.push_str(line);
        text.push('\n');
    }
    (!text.trim().is_empty()).then(|| Shown {
        text,
        starts,
        view: screen_hash(term),
    })
}

/// One mark the plugin answered, as byte offsets into [`Shown::text`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub start: usize,
    pub end: usize,
    pub look: Look,
    pub hover: Option<String>,
    pub data: Option<String>,
}

/// What a mark of a plugin says when the pointer is on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeHit {
    pub hover: Option<String>,
    pub data: Option<String>,
}

/// The marks of one pane's screen, by viewport row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeMarks {
    pub view: u64,
    pub owner: String,
    rows: Vec<Vec<Mark>>,
    hits: Vec<CodeHit>,
}

impl CodeMarks {
    /// The answer of `owner` for `shown`: marks that cross a row are cut at its end.
    pub fn new(owner: &str, shown: &Shown, answer: &[Answered]) -> Self {
        let mut rows: Vec<Vec<Mark>> = vec![Vec::new(); shown.starts.len()];
        let mut hits = Vec::new();
        for a in answer {
            let at = hits.len();
            let mut any = false;
            for (row, &start) in shown.starts.iter().enumerate() {
                let end = shown
                    .starts
                    .get(row + 1)
                    .copied()
                    .unwrap_or(shown.text.len());
                // The line without its newline.
                let line = &shown.text[start..end.saturating_sub(1).max(start)];
                let (from, to) = (a.start.max(start), a.end.min(start + line.len()));
                if from >= to || rows[row].len() >= MAX_MARKS_PER_ROW {
                    continue;
                }
                let first = shown.text[start..from].chars().count();
                let last = shown.text[start..to].chars().count();
                rows[row].push(Mark {
                    first,
                    last,
                    rule: at,
                    look: a.look,
                });
                any = true;
            }
            if any {
                hits.push(CodeHit {
                    hover: a.hover.clone(),
                    data: a.data.clone(),
                });
            }
        }
        Self {
            view: shown.view,
            owner: owner.to_owned(),
            rows,
            hits,
        }
    }

    /// The marks by viewport row (`rows` rows; those the plugin did not see have none).
    pub fn rows(&self, rows: usize) -> Vec<Vec<Mark>> {
        let mut out = self.rows.clone();
        out.resize(rows, Vec::new());
        out
    }

    /// The mark at viewport row `row`, column `col`.
    pub fn hit(&self, row: usize, col: usize) -> Option<(&CodeHit, Mark)> {
        let m = self
            .rows
            .get(row)?
            .iter()
            .find(|m| (m.first..m.last).contains(&col))?;
        Some((self.hits.get(m.rule)?, *m))
    }
}
