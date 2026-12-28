// SPDX-License-Identifier: GPL-3.0-or-later
//! "Compare outputs": a line diff of two command outputs for a side-by-side view (the card is
//! `outdiff_card.rs`, the application glue `outdiff_app.rs`). Pure functions only.
//!
//! - [`diff`]: Myers' shortest edit script over the lines (common start and end trimmed
//!   first), aligned into rows of a left and a right line with their kind: same, changed
//!   (a removed line paired with an added one), added or removed.
//! - Caps keep a huge output from freezing the window: at most [`MAX_LINES`] lines per side
//!   and [`MAX_LINE_CHARS`] characters per line are compared ([`Diff::capped`] says so), and
//!   when the outputs need more than [`MAX_EDITS`] edits the differing middle is paired line by
//!   line instead ([`Diff::rough`]).
//! - [`Options`]: "ignore whitespace" compares lines without any blanks; "ignore host names,
//!   numbers and dates" compares them after the broadcast comparison's normalisation
//!   (`compare::normalise`, each side with its own host). The rows still show the real lines.
//! - [`unified`]: the diff as unified diff text (three lines of context) for the clipboard.
//!
//! Terminal output is untrusted: it is only compared and shown as text here.

use std::collections::HashMap;

use crate::compare;

/// Most lines of each side that are compared.
pub const MAX_LINES: usize = 5000;
/// Longest line compared and shown, in characters (the rest is cut).
pub const MAX_LINE_CHARS: usize = 2000;
/// Most edits of the exact alignment; beyond it the differing middle is paired line by line.
pub const MAX_EDITS: usize = 1000;
/// Lines of context around each hunk of [`unified`].
const CONTEXT: usize = 3;

/// How lines are compared (switches of the card; memory only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Blanks do not count (`diff -w`).
    pub ignore_whitespace: bool,
    /// Host names, addresses, numbers, dates, times and process ids do not count.
    pub normalise: bool,
}

/// What a row of the side-by-side view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The same line on both sides (equal as the options compare).
    Same,
    /// A line of the left side replaced by one of the right side.
    Changed,
    /// A line only the right side has.
    Added,
    /// A line only the left side has.
    Removed,
}

/// A row of the side-by-side view: indexes into [`Diff::left`] and [`Diff::right`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: Kind,
}

/// How many rows of each kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub same: usize,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
}

impl Counts {
    /// Whether the two sides compare equal.
    pub fn equal(&self) -> bool {
        self.changed + self.added + self.removed == 0
    }
}

/// The diff of two texts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// The compared lines of the left side (cut to `MAX_LINE_CHARS`).
    pub left: Vec<String>,
    /// The compared lines of the right side.
    pub right: Vec<String>,
    pub rows: Vec<Row>,
    pub counts: Counts,
    /// A side had more than `MAX_LINES` lines: only the first `MAX_LINES` were compared.
    pub capped: bool,
    /// A line was longer than `MAX_LINE_CHARS` characters and was cut.
    pub cut_lines: bool,
    /// More than `MAX_EDITS` edits: the differing middle was paired line by line.
    pub rough: bool,
}

/// The lines of `text` as compared: at most `MAX_LINES`, each cut after `MAX_LINE_CHARS`
/// characters, carriage returns and blanks at the end dropped, one trailing empty line (the
/// last newline) left out. Also whether lines were left out, and whether a line was cut.
fn lines_of(text: &str) -> (Vec<String>, bool, bool) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text.is_empty() {
        return (Vec::new(), false, false);
    }
    let mut lines = Vec::new();
    let mut cut = false;
    for (index, line) in text.split('\n').enumerate() {
        if index == MAX_LINES {
            return (lines, true, cut);
        }
        let line = line.trim_end();
        let shown: String = line.chars().take(MAX_LINE_CHARS).collect();
        cut |= shown.len() < line.len();
        lines.push(shown);
    }
    (lines, false, cut)
}

/// The key `line` is compared by under `options` (`normalised`: the line after
/// `compare::normalise`, used when the option is on).
fn key(line: &str, normalised: Option<&str>, options: Options) -> String {
    let line = normalised.unwrap_or(line);
    if options.ignore_whitespace {
        line.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        line.to_owned()
    }
}

/// The keys of `lines` (`host`: the side's host for the normalisation).
fn keys(lines: &[String], host: Option<&str>, options: Options) -> Vec<String> {
    if !options.normalise {
        return lines.iter().map(|line| key(line, None, options)).collect();
    }
    let own = compare::Own::new(host);
    let normalised = compare::normalise(
        &lines.join("\n"),
        &own,
        compare::Options {
            numbers: true,
            ips: true,
        },
    );
    let normalised: Vec<&str> = normalised.split('\n').collect();
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| key(line, normalised.get(index).copied(), options))
        .collect()
}

/// One step of an edit script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Equal,
    Delete,
    Insert,
}

/// Myers' shortest edit script from `a` to `b` (in order), or `None` when it needs more than
/// `max_edits` edits. Memory: the furthest points of each round, `(d + 1)²` numbers in all.
fn myers(a: &[u32], b: &[u32], max_edits: usize) -> Option<Vec<Op>> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let max = a.len() + b.len();
    let offset = max as isize + 1;
    let mut v = vec![0isize; 2 * max + 3];
    // The furthest x of each diagonal -d..=d before round d.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let at = |k: isize| (offset + k) as usize;
    for d in 0..=max.min(max_edits) as isize {
        trace.push(v[at(-d)..=at(d)].to_vec());
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) {
                v[at(k + 1)]
            } else {
                v[at(k - 1)] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                return Some(backtrack(&trace, n, m));
            }
            k += 2;
        }
    }
    None
}

/// The edit script from the rounds kept by [`myers`], walked back from the end.
fn backtrack(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<Op> {
    let mut ops = Vec::new();
    let (mut x, mut y) = (n, m);
    for (d, band) in trace.iter().enumerate().rev() {
        let d = d as isize;
        if d == 0 {
            while x > 0 && y > 0 {
                ops.push(Op::Equal);
                x -= 1;
                y -= 1;
            }
            break;
        }
        let get = |k: isize| band[(k + d) as usize];
        let k = x - y;
        let prev_k = if k == -d || (k != d && get(k - 1) < get(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = get(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(Op::Equal);
            x -= 1;
            y -= 1;
        }
        ops.push(if x == prev_x { Op::Insert } else { Op::Delete });
        x = prev_x;
        y = prev_y;
    }
    ops.reverse();
    ops
}

/// The rows of a run of `deleted` left lines from `left` and `inserted` right lines from
/// `right`: paired as changed while both have lines, the rest removed or added.
fn push_change(rows: &mut Vec<Row>, left: usize, deleted: usize, right: usize, inserted: usize) {
    for index in 0..deleted.max(inserted) {
        let l = (index < deleted).then_some(left + index);
        let r = (index < inserted).then_some(right + index);
        let kind = match (l, r) {
            (Some(_), Some(_)) => Kind::Changed,
            (Some(_), None) => Kind::Removed,
            _ => Kind::Added,
        };
        rows.push(Row {
            left: l,
            right: r,
            kind,
        });
    }
}

/// The rows of an edit script over `a[start..]` and `b[start..]`.
fn rows_of(ops: &[Op], start: usize, rows: &mut Vec<Row>) {
    let (mut x, mut y) = (start, start);
    let (mut deleted, mut inserted) = (0, 0);
    for op in ops {
        match op {
            Op::Equal => {
                push_change(rows, x - deleted, deleted, y - inserted, inserted);
                (deleted, inserted) = (0, 0);
                rows.push(Row {
                    left: Some(x),
                    right: Some(y),
                    kind: Kind::Same,
                });
                x += 1;
                y += 1;
            }
            Op::Delete => {
                deleted += 1;
                x += 1;
            }
            Op::Insert => {
                inserted += 1;
                y += 1;
            }
        }
    }
    push_change(rows, x - deleted, deleted, y - inserted, inserted);
}

/// The diff of `left` and `right` (`hosts`: each side's host for the normalisation).
pub fn diff(left: &str, right: &str, hosts: [Option<&str>; 2], options: Options) -> Diff {
    let (left_lines, left_capped, left_cut) = lines_of(left);
    let (right_lines, right_capped, right_cut) = lines_of(right);
    let left_keys = keys(&left_lines, hosts[0], options);
    let right_keys = keys(&right_lines, hosts[1], options);
    // Equal keys get equal numbers, so the edit script compares numbers.
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let a: Vec<u32> = left_keys.iter().map(|k| intern(&mut ids, k)).collect();
    let b: Vec<u32> = right_keys.iter().map(|k| intern(&mut ids, k)).collect();
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let mut rows = Vec::with_capacity(a.len().max(b.len()));
    for index in 0..prefix {
        rows.push(Row {
            left: Some(index),
            right: Some(index),
            kind: Kind::Same,
        });
    }
    let middle_a = &a[prefix..a.len() - suffix];
    let middle_b = &b[prefix..b.len() - suffix];
    let mut rough = false;
    match myers(middle_a, middle_b, MAX_EDITS) {
        Some(ops) => rows_of(&ops, prefix, &mut rows),
        None => {
            rough = true;
            push_change(&mut rows, prefix, middle_a.len(), prefix, middle_b.len());
        }
    }
    for index in 0..suffix {
        rows.push(Row {
            left: Some(a.len() - suffix + index),
            right: Some(b.len() - suffix + index),
            kind: Kind::Same,
        });
    }
    let mut counts = Counts::default();
    for row in &rows {
        match row.kind {
            Kind::Same => counts.same += 1,
            Kind::Changed => counts.changed += 1,
            Kind::Added => counts.added += 1,
            Kind::Removed => counts.removed += 1,
        }
    }
    Diff {
        left: left_lines,
        right: right_lines,
        rows,
        counts,
        capped: left_capped || right_capped,
        cut_lines: left_cut || right_cut,
        rough,
    }
}

/// The number of `key` in `ids` (a new one for a new key).
fn intern<'a>(ids: &mut HashMap<&'a str, u32>, key: &'a str) -> u32 {
    let next = ids.len() as u32;
    *ids.entry(key).or_insert(next)
}

/// `-start,count` / `+start,count` of a hunk header (an empty side starts one line before).
fn range(start: usize, count: usize) -> String {
    if count == 0 {
        format!("{start},0")
    } else if count == 1 {
        format!("{}", start + 1)
    } else {
        format!("{},{count}", start + 1)
    }
}

/// The diff as unified diff text with `CONTEXT` lines around each hunk; the headers name the
/// sides (`labels`). Empty when the sides compare equal.
pub fn unified(diff: &Diff, labels: [&str; 2]) -> String {
    let rows = &diff.rows;
    let changed: Vec<usize> = (0..rows.len())
        .filter(|&index| rows[index].kind != Kind::Same)
        .collect();
    if changed.is_empty() {
        return String::new();
    }
    // Hunks as row ranges: each change with its context, overlapping ones merged.
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for index in changed {
        let start = index.saturating_sub(CONTEXT);
        let end = (index + CONTEXT + 1).min(rows.len());
        match hunks.last_mut() {
            Some(last) if start <= last.1 => last.1 = end,
            _ => hunks.push((start, end)),
        }
    }
    let one_line = |text: &str| text.replace(['\r', '\n'], " ");
    let mut out = format!("--- {}\n+++ {}\n", one_line(labels[0]), one_line(labels[1]));
    for (start, end) in hunks {
        let part = &rows[start..end];
        // Where each side starts: its first line in the hunk, else after the line before.
        let first = |side: fn(&Row) -> Option<usize>| -> usize {
            part.iter()
                .find_map(side)
                .or_else(|| rows[..start].iter().rev().find_map(side).map(|at| at + 1))
                .unwrap_or(0)
        };
        let left_start = first(|row| row.left);
        let right_start = first(|row| row.right);
        let left_count = part.iter().filter(|row| row.left.is_some()).count();
        let right_count = part.iter().filter(|row| row.right.is_some()).count();
        out.push_str(&format!(
            "@@ -{} +{} @@\n",
            range(left_start, left_count),
            range(right_start, right_count)
        ));
        let mut index = 0;
        while index < part.len() {
            if part[index].kind == Kind::Same {
                if let Some(line) = part[index].left {
                    out.push(' ');
                    out.push_str(&diff.left[line]);
                    out.push('\n');
                }
                index += 1;
                continue;
            }
            // A run of changes: its left lines first, then its right lines.
            let run_end = part[index..]
                .iter()
                .position(|row| row.kind == Kind::Same)
                .map_or(part.len(), |at| index + at);
            for row in &part[index..run_end] {
                if let Some(line) = row.left {
                    out.push('-');
                    out.push_str(&diff.left[line]);
                    out.push('\n');
                }
            }
            for row in &part[index..run_end] {
                if let Some(line) = row.right {
                    out.push('+');
                    out.push_str(&diff.right[line]);
                    out.push('\n');
                }
            }
            index = run_end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(diff: &Diff) -> String {
        diff.rows
            .iter()
            .map(|row| match row.kind {
                Kind::Same => '=',
                Kind::Changed => '~',
                Kind::Added => '+',
                Kind::Removed => '-',
            })
            .collect()
    }

    fn plain(left: &str, right: &str) -> Diff {
        diff(left, right, [None, None], Options::default())
    }

    /// The rows as "left|right" texts ("" for a missing line).
    fn sides(diff: &Diff) -> Vec<String> {
        diff.rows
            .iter()
            .map(|row| {
                let l = row.left.map_or("", |i| diff.left[i].as_str());
                let r = row.right.map_or("", |i| diff.right[i].as_str());
                format!("{l}|{r}")
            })
            .collect()
    }

    #[test]
    fn equal_texts_are_all_same() {
        let d = plain("a\nb\nc\n", "a\nb\nc");
        assert_eq!(kinds(&d), "===");
        assert!(d.counts.equal());
        assert_eq!(d.counts.same, 3);
        assert_eq!(unified(&d, ["l", "r"]), "");
    }

    #[test]
    fn empty_sides() {
        let d = plain("", "");
        assert!(d.rows.is_empty());
        assert!(d.counts.equal());
        let d = plain("", "x\ny\n");
        assert_eq!(kinds(&d), "++");
        assert_eq!(d.counts.added, 2);
        let d = plain("x\n", "");
        assert_eq!(kinds(&d), "-");
        assert_eq!(unified(&d, ["l", "r"]), "--- l\n+++ r\n@@ -1 +0,0 @@\n-x\n");
    }

    #[test]
    fn insertions_and_deletions_are_aligned() {
        let d = plain("a\nb\nc\nd", "a\nx\nb\nc\nd");
        assert_eq!(kinds(&d), "=+===");
        assert_eq!(sides(&d)[1], "|x");
        let d = plain("a\nb\nc\nd", "a\nc\nd");
        assert_eq!(kinds(&d), "=-==");
        assert_eq!(sides(&d)[1], "b|");
        assert_eq!(d.counts.removed, 1);
    }

    #[test]
    fn changed_lines_are_paired_side_by_side() {
        let d = plain("a\nold 1\nold 2\nold 3\nz", "a\nnew 1\nnew 2\nz");
        assert_eq!(kinds(&d), "=~~-=");
        assert_eq!(
            sides(&d),
            ["a|a", "old 1|new 1", "old 2|new 2", "old 3|", "z|z"]
        );
        assert_eq!(
            d.counts,
            Counts {
                same: 2,
                changed: 2,
                added: 0,
                removed: 1
            }
        );
    }

    #[test]
    fn the_edit_script_is_minimal() {
        // The classic example of Myers' paper: 5 edits.
        let d = plain("A\nB\nC\nA\nB\nB\nA", "C\nB\nA\nB\nA\nC");
        let edits = d.rows.iter().fold(0, |sum, row| {
            sum + match row.kind {
                Kind::Same => 0,
                Kind::Changed => 2,
                _ => 1,
            }
        });
        assert_eq!(edits, 5);
        assert_eq!(d.counts.same, 4);
        // Every line of both sides appears once, in order.
        let left: Vec<usize> = d.rows.iter().filter_map(|row| row.left).collect();
        let right: Vec<usize> = d.rows.iter().filter_map(|row| row.right).collect();
        assert_eq!(left, (0..7).collect::<Vec<_>>());
        assert_eq!(right, (0..6).collect::<Vec<_>>());
    }

    #[test]
    fn every_line_appears_once_in_order() {
        // Small pseudo-random texts over a few distinct lines.
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % 4
        };
        for _ in 0..200 {
            let left: Vec<String> = (0..next() * 3).map(|_| next().to_string()).collect();
            let right: Vec<String> = (0..next() * 3).map(|_| next().to_string()).collect();
            let d = plain(&left.join("\n"), &right.join("\n"));
            let l: Vec<usize> = d.rows.iter().filter_map(|row| row.left).collect();
            let r: Vec<usize> = d.rows.iter().filter_map(|row| row.right).collect();
            assert_eq!(l, (0..left.len()).collect::<Vec<_>>());
            assert_eq!(r, (0..right.len()).collect::<Vec<_>>());
            for row in &d.rows {
                if row.kind == Kind::Same {
                    assert_eq!(d.left[row.left.unwrap()], d.right[row.right.unwrap()]);
                }
            }
        }
    }

    #[test]
    fn whitespace_counts_unless_ignored() {
        let left = "a  b\n\tc\nd";
        let right = "a b\nc  \nd";
        // Blanks at the end never count; inner and leading ones do.
        assert_eq!(kinds(&plain(left, right)), "~~=");
        let options = Options {
            ignore_whitespace: true,
            ..Options::default()
        };
        let d = diff(left, right, [None, None], options);
        assert_eq!(kinds(&d), "===");
        // The rows show the real lines.
        assert_eq!(d.left[0], "a  b");
        assert_eq!(d.right[0], "a b");
    }

    #[test]
    fn normalising_ignores_hosts_numbers_and_dates() {
        let left = "web-01 up 3 days\n2026-12-01 10:00:00 ok\nsame";
        let right = "web-02 up 5 days\n2026-12-28 22:47:13 ok\nsame";
        assert_eq!(kinds(&plain(left, right)), "~~=");
        let options = Options {
            normalise: true,
            ..Options::default()
        };
        let d = diff(left, right, [Some("web-01"), Some("web-02")], options);
        assert_eq!(kinds(&d), "===");
        // A real difference stays one.
        let d = diff("up\nok", "up\nfailed", [None, None], options);
        assert_eq!(kinds(&d), "=~");
    }

    #[test]
    fn huge_outputs_are_capped() {
        let left: String = (0..MAX_LINES + 50).map(|i| format!("{i}\n")).collect();
        let d = plain(&left, &left);
        assert!(d.capped);
        assert_eq!(d.left.len(), MAX_LINES);
        assert!(d.counts.equal());
        let long = "x".repeat(MAX_LINE_CHARS + 10);
        let d = plain(&long, "y");
        assert!(d.cut_lines);
        assert_eq!(d.left[0].chars().count(), MAX_LINE_CHARS);
        assert!(!plain("a", "b").capped);
    }

    #[test]
    fn too_many_edits_pair_the_middle_line_by_line() {
        let left: String = (0..MAX_EDITS + 10).map(|i| format!("l{i}\n")).collect();
        let right: String = (0..MAX_EDITS + 20).map(|i| format!("r{i}\n")).collect();
        let d = plain(&format!("top\n{left}end"), &format!("top\n{right}end"));
        assert!(d.rough);
        assert_eq!(d.counts.same, 2);
        assert_eq!(d.counts.changed, MAX_EDITS + 10);
        assert_eq!(d.counts.added, 10);
        assert_eq!(d.rows.first().unwrap().kind, Kind::Same);
        assert_eq!(d.rows.last().unwrap().kind, Kind::Same);
        // Within the cap the alignment is exact.
        let d = plain("a\nb\nc", "a\nB\nc");
        assert!(!d.rough);
    }

    #[test]
    fn unified_text_has_hunks_with_context() {
        let left: String = (1..=20).map(|i| format!("{i}\n")).collect();
        let right: String = (1..=20)
            .filter(|i| *i != 18)
            .map(|i| match i {
                5 => "five\n".to_owned(),
                _ => format!("{i}\n"),
            })
            .collect();
        let text = unified(&plain(&left, &right), ["left: ls", "right: ls"]);
        assert_eq!(
            text,
            "--- left: ls\n+++ right: ls\n\
             @@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n\
             @@ -15,6 +15,5 @@\n 15\n 16\n 17\n-18\n 19\n 20\n"
        );
        // Labels stay on their line.
        assert!(unified(&plain("a", "b"), ["x\ny", "z"]).starts_with("--- x y\n"));
    }
}
