// SPDX-License-Identifier: GPL-3.0-or-later
//! Checks of markdown output that more than one fuzz target makes.

/// Every code fence of `markdown` is closed again (as CommonMark reads them: a fence of
/// three or more backticks, closed by a line of at least as many backticks and nothing else).
pub(crate) fn fences_balanced(markdown: &str) -> bool {
    let mut open: Option<usize> = None;
    for line in markdown.lines() {
        let line = line.trim_start_matches(' ');
        let run = line.chars().take_while(|c| *c == '`').count();
        match open {
            None if run >= 3 => open = Some(run),
            Some(length) if run >= length && line[run..].trim().is_empty() => open = None,
            _ => {}
        }
    }
    open.is_none()
}
