// SPDX-License-Identifier: GPL-3.0-or-later
//! Marks of plugins in the terminal text: the rules of the `marks` dock point (a pattern of the
//! linear-time engine, a colour token, an underline) applied to the rows in view, and the marks
//! a plugin decides in code (`code.rs`). A mark only draws a line under the text; it never changes
//! the text or its colours. A rule applies to the panes its `applies` expression says; a plugin
//! sees nothing of the output without the right `pane.read` (code marks) and, for a rule, until
//! the user moves the pointer over a mark with a hover card (the card shows the plugin's own
//! texts and buttons; the marked text goes into the message).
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

pub mod code;
pub use code::CodeMarks;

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
    Dashed,
    Wavy,
    Solid,
}

impl Line {
    /// The pieces of the line in one cell: (start, length) as shares of the cell width and the
    /// offset up or down in line widths.
    pub fn pieces(self) -> &'static [(f32, f32, f32)] {
        match self {
            Line::None => &[],
            Line::Solid => &[(0.0, 1.0, 0.0)],
            Line::Dotted => &[(0.125, 0.25, 0.0), (0.625, 0.25, 0.0)],
            Line::Dashed => &[(0.0625, 0.375, 0.0), (0.5625, 0.375, 0.0)],
            Line::Wavy => &[
                (0.0, 0.25, 0.0),
                (0.25, 0.25, -1.0),
                (0.5, 0.25, 0.0),
                (0.75, 0.25, 1.0),
            ],
        }
    }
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
    /// Where the rule applies (the panes it marks in).
    pub applies: patina_when::When,
}

/// Which rules apply to a pane: one bit per rule of the marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope(u64);

impl Scope {
    pub const ALL: Scope = Scope(u64::MAX);

    fn has(self, rule: usize) -> bool {
        rule < 64 && self.0 >> rule & 1 == 1
    }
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
    applies: patina_when::When,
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
    /// What the plugin attached to a mark it decided in code.
    pub data: Option<String>,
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
                    applies: s.applies,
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

    /// The rules that apply where `ctx` says (a pane's facts).
    pub fn scope(&self, ctx: &patina_when::Context) -> Scope {
        Scope(
            self.rules
                .iter()
                .take(64)
                .enumerate()
                .filter(|(_, r)| r.applies.eval(ctx))
                .fold(0, |bits, (i, _)| bits | 1 << i),
        )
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

    fn marks(
        &self,
        grid: &Grid<Cell>,
        line: i32,
        budget: &mut usize,
        scope: Scope,
    ) -> Option<Vec<Mark>> {
        let marks = self.all_marks(grid, line, budget)?;
        Some(marks.into_iter().filter(|m| scope.has(m.rule)).collect())
    }

    fn all_marks(&self, grid: &Grid<Cell>, line: i32, budget: &mut usize) -> Option<Vec<Mark>> {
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
    pub fn rows<T>(&self, term: &Term<T>, scope: Scope) -> Vec<Vec<Mark>> {
        if self.rules.is_empty() || scope.0 == 0 {
            return Vec::new();
        }
        let grid = term.grid();
        let offset = grid.display_offset() as i32;
        let mut budget = MAX_SCANS_PER_FRAME;
        (0..term.screen_lines())
            .map(|row| {
                self.marks(grid, row as i32 - offset, &mut budget, scope)
                    .unwrap_or_default()
            })
            .collect()
    }

    /// The first column of the mark at grid line `line`, column `col`.
    pub fn first_column<T>(
        &self,
        term: &Term<T>,
        line: i32,
        col: usize,
        scope: Scope,
    ) -> Option<usize> {
        let marks = self.marks(term.grid(), line, &mut 1, scope)?;
        marks
            .iter()
            .find(|m| (m.first..m.last).contains(&col))
            .map(|m| m.first)
    }

    /// The mark at grid line `line`, column `col`: the rule and the marked text (without
    /// control and hidden characters).
    pub fn hit_at<T>(&self, term: &Term<T>, line: i32, col: usize, scope: Scope) -> Option<Hit> {
        let grid = term.grid();
        let top = -(grid.history_size() as i32);
        if self.rules.is_empty() || line < top || line >= term.screen_lines() as i32 {
            return None;
        }
        let marks = self.marks(grid, line, &mut 1, scope)?;
        let mark = marks.iter().find(|m| (m.first..m.last).contains(&col))?;
        let rule = self.rules.get(mark.rule)?;
        let text = marked_text(grid, line, mark)?;
        Some(Hit {
            owner: rule.owner.clone(),
            rule: rule.id.clone(),
            hover: rule.hover.clone(),
            text,
            data: None,
        })
    }
}

/// The text a mark covers in grid line `line` (without control and hidden characters; `None` if
/// nothing is left or a hidden character is in it).
fn marked_text(grid: &Grid<Cell>, line: i32, mark: &Mark) -> Option<String> {
    let chars = crate::loghl::row_chars(grid, line);
    let text: String = chars
        .get(mark.first..mark.last.min(chars.len()))?
        .iter()
        .filter(|c| **c != '\0')
        .collect();
    (!text.is_empty() && !text.chars().any(crate::cleantext::is_hidden)).then_some(text)
}

/// The marks that apply to one pane: the rules of the marker in the pane's scope, and the marks a
/// plugin decided in code for what the pane shows now.
pub struct PaneMarks<'a> {
    pub marker: Option<&'a Marker>,
    pub scope: Scope,
    pub code: Vec<&'a CodeMarks>,
}

impl PaneMarks<'_> {
    /// The marks of every row in view, by viewport row.
    pub fn rows<T>(&self, term: &Term<T>) -> Vec<Vec<Mark>> {
        let mut rows = self
            .marker
            .map_or_else(Vec::new, |m| m.rows(term, self.scope));
        if !self.code.is_empty() {
            let view = code::screen_hash(term);
            rows.resize(term.screen_lines(), Vec::new());
            for code in self.code.iter().filter(|c| c.view == view) {
                for (row, marks) in code.rows(term.screen_lines()).into_iter().enumerate() {
                    rows[row].extend(marks);
                }
            }
        }
        rows
    }

    /// The first column of the mark at grid line `line`, column `col`.
    pub fn first_column<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<usize> {
        if let Some(first) = self
            .marker
            .and_then(|m| m.first_column(term, line, col, self.scope))
        {
            return Some(first);
        }
        Some(self.code_hit(term, line, col)?.2.first)
    }

    /// The mark at grid line `line`, column `col`.
    pub fn hit_at<T>(&self, term: &Term<T>, line: i32, col: usize) -> Option<Hit> {
        if let Some(hit) = self
            .marker
            .and_then(|m| m.hit_at(term, line, col, self.scope))
        {
            return Some(hit);
        }
        let (owner, hit, mark) = self.code_hit(term, line, col)?;
        Some(Hit {
            owner: owner.to_owned(),
            rule: String::new(),
            hover: hit.hover.clone(),
            text: marked_text(term.grid(), line, &mark)?,
            data: hit.data.clone(),
        })
    }

    /// The code mark under a position, for the screen it was made for.
    fn code_hit<T>(
        &self,
        term: &Term<T>,
        line: i32,
        col: usize,
    ) -> Option<(&str, &code::CodeHit, Mark)> {
        let view = code::screen_hash(term);
        let row = usize::try_from(line + term.grid().display_offset() as i32).ok()?;
        self.code.iter().filter(|c| c.view == view).find_map(|c| {
            c.hit(row, col)
                .map(|(hit, mark)| (c.owner.as_str(), hit, mark))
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
