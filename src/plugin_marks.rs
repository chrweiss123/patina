// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks of plugins in the terminal text: the rules of the `marks` dock point (a pattern of the
//! linear-time engine, a colour token, an underline) applied to the rows in view. A mark only
//! draws a line under the text; it never changes the text or its colours, and a plugin sees
//! nothing of the output until the user moves the pointer over a mark with a hover card (the
//! card shows the plugin's own texts and buttons; the marked text goes into the message).
//!
//! The scan is bounded: at most [`MAX_SCANS_PER_FRAME`] rows per drawing, at most
//! [`MAX_ROW_CHARS`] columns per row, at most [`MAX_MARKS_PER_ROW`] marks per row and rule, and
//! the engine's own time limit; a row that is too slow is left unmarked.

use std::cell::RefCell;
use std::collections::HashMap;

use alacritty_terminal::grid::{Dimensions, Grid};
use alacritty_terminal::term::cell::Cell;
use alacritty_terminal::term::Term;

use crate::rules::pattern::{self, Matcher};

pub const MAX_CACHED_ROWS: usize = 8192;
pub const MAX_SCANS_PER_FRAME: usize = 256;
pub const MAX_ROW_CHARS: usize = 1024;
pub const MAX_MARKS_PER_ROW: usize = 32;
/// Most rules compiled over all plugins.
pub const MAX_RULES: usize = 64;

/// The line under a mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    None,
    Dotted,
    Solid,
}

/// The colour of a mark, from the token of the plugin; the drawing takes the scheme's colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Text,
    Muted,
    Red,
    Green,
    Yellow,
    Blue,
    Purple,
}

impl Tone {
    pub fn from_token(token: Option<&str>) -> Self {
        match token {
            Some("text_muted") => Self::Muted,
            Some("red" | "danger") => Self::Red,
            Some("success" | "green") => Self::Green,
            Some("yellow" | "orange" | "warning") => Self::Yellow,
            Some("accent" | "info" | "blue") => Self::Blue,
            Some("purple") => Self::Purple,
            _ => Self::Text,
        }
    }
}

/// A rule as the plugin declared it.
pub struct Spec {
    pub owner: String,
    pub id: String,
    pub pattern: String,
    pub color: Option<String>,
    pub line: Line,
    pub hover: Option<String>,
}

/// How a mark is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub tone: Tone,
    pub line: Line,
}

/// A rule ready to scan with.
struct Rule {
    owner: String,
    id: String,
    look: Look,
    hover: Option<String>,
    matcher: Matcher,
}

/// A marked part of a row: first column, column after the last, and the rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub first: usize,
    pub last: usize,
    pub rule: usize,
    pub look: Look,
}

/// What a mark is for the drawing and for the hover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub owner: String,
    pub rule: String,
    pub hover: Option<String>,
    pub text: String,
}

#[derive(Default)]
pub struct Marker {
    rules: Vec<Rule>,
    cache: RefCell<HashMap<u64, Vec<Mark>>>,
}

impl Marker {
    /// The marker for `specs`; a rule that does not compile is left out.
    pub fn new(specs: impl IntoIterator<Item = Spec>) -> Self {
        let rules = specs
            .into_iter()
            .filter_map(|s| {
                let matcher = pattern::compile(&s.pattern, true, false).ok()?;
                Some(Rule {
                    owner: s.owner,
                    id: s.id,
                    look: Look {
                        tone: Tone::from_token(s.color.as_deref()),
                        line: s.line,
                    },
                    hover: s.hover,
                    matcher,
                })
            })
            .take(MAX_RULES)
            .collect();
        Self {
            rules,
            cache: RefCell::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    fn scan(&self, chars: &[char]) -> Vec<Mark> {
        let chars = &chars[..chars.len().min(MAX_ROW_CHARS)];
        let text: String = chars
            .iter()
            .map(|c| if *c == '\0' { ' ' } else { *c })
            .collect();
        // The byte offset of every character, to turn the engine's spans into columns.
        let mut at = HashMap::with_capacity(text.len());
        for (i, (b, _)) in text.char_indices().enumerate() {
            at.insert(b, i);
        }
        at.insert(text.len(), chars.len());
        let mut out = Vec::new();
        for (rule, r) in self.rules.iter().enumerate() {
            let Ok(spans) = r.matcher.find_spans(&text, 0, MAX_MARKS_PER_ROW) else {
                continue;
            };
            for span in spans {
                if let (Some(&first), Some(&last)) = (at.get(&span.start), at.get(&span.end)) {
                    if first < last {
                        out.push(Mark {
                            first,
                            last,
                            rule,
                            look: r.look,
                        });
                    }
                }
            }
        }
        out
    }

    fn marks(&self, grid: &Grid<Cell>, line: i32, budget: &mut usize) -> Option<Vec<Mark>> {
        let hash = crate::search::row_hash(grid, line);
        if let Some(marks) = self.cache.borrow().get(&hash) {
            return Some(marks.clone());
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let marks = self.scan(&crate::loghl::row_chars(grid, line));
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= MAX_CACHED_ROWS {
            cache.clear();
        }
        cache.insert(hash, marks.clone());
        Some(marks)
    }

    /// The marks of every row in view of `term`, by viewport row.
    pub fn rows<T>(&self, term: &Term<T>) -> Vec<Vec<Mark>> {
        if self.rules.is_empty() {
            return Vec::new();
        }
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

    /// The first column of the mark at grid line `line`, column `col`.
    pub fn first_column<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<usize> {
        let marks = self.marks(term.grid(), line, &mut 1)?;
        marks
            .iter()
            .find(|m| (m.first..m.last).contains(&col))
            .map(|m| m.first)
    }

    /// The mark at grid line `line`, column `col`: the rule and the marked text (without
    /// control and hidden characters).
    pub fn hit_at<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<Hit> {
        let grid = term.grid();
        let top = -(grid.history_size() as i32);
        if self.rules.is_empty() || line < top || line >= term.screen_lines() as i32 {
            return None;
        }
        let marks = self.marks(grid, line, &mut 1)?;
        let mark = marks.iter().find(|m| (m.first..m.last).contains(&col))?;
        let rule = self.rules.get(mark.rule)?;
        let chars = crate::loghl::row_chars(grid, line);
        let text: String = chars
            .get(mark.first..mark.last.min(chars.len()))?
            .iter()
            .filter(|c| **c != '\0')
            .collect();
        (!text.is_empty() && !text.chars().any(crate::cleantext::is_hidden)).then(|| Hit {
            owner: rule.owner.clone(),
            rule: rule.id.clone(),
            hover: rule.hover.clone(),
            text,
        })
    }
}

/// The look of the first mark that covers column `col`.
pub fn look_at(marks: &[Mark], col: usize) -> Option<Look> {
    marks
        .iter()
        .find(|m| (m.first..m.last).contains(&col))
        .map(|m| m.look)
}

#[cfg(test)]
mod tests;
