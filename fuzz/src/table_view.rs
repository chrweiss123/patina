// SPDX-License-Identifier: GPL-3.0-or-later
//! The table view's readers (`table.rs`): any text as the output of a command block, read as
//! CSV/TSV, a JSON array of objects, JSON lines or a JSON tree. Whatever is read keeps the
//! limits and the shape the view relies on (one cell per column in every row, a tree entry per
//! tree row, no hidden characters), filtering and sorting give a sorted subset of the rows,
//! the CSV copy of a table reads back to the same rows, and the Markdown copy has one line per
//! row with exactly one column separator per column.
//!
//! Input: the first byte picks the sort (column and direction), the second line is the filter
//! when the first byte is odd; the rest is the output.

use crate::table::{self, Sort};

pub fn table_parser(data: &[u8]) {
    let [pick, rest @ ..] = data else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let (filter, output) = if pick % 2 == 1 {
        text.split_once('\n').unwrap_or(("", &text))
    } else {
        ("", &*text)
    };
    let Some(model) = table::parse(output) else {
        return;
    };
    assert!(!model.columns.is_empty(), "no columns");
    assert!(
        model.columns.len() <= table::MAX_COLUMNS,
        "too many columns"
    );
    assert!(model.rows.len() <= table::MAX_ROWS, "too many rows");
    for row in &model.rows {
        assert_eq!(row.len(), model.columns.len(), "a ragged row");
    }
    if model.is_tree() {
        assert_eq!(
            model.tree.len(),
            model.rows.len(),
            "a tree row without its node"
        );
        assert!(model
            .tree
            .iter()
            .all(|node| usize::from(node.depth) < table::MAX_DEPTH));
    } else {
        assert!(model.tree.is_empty());
    }
    let hidden = |cell: &String| {
        cell.chars()
            .any(|c| !matches!(c, '\n' | '\t') && crate::cleantext::is_hidden(c))
    };
    assert!(
        !model
            .columns
            .iter()
            .chain(model.rows.iter().flatten())
            .any(hidden),
        "a hidden character in a cell"
    );

    let sort = Some(Sort {
        column: usize::from(pick / 2) % (model.columns.len() + 1),
        descending: pick & 0x80 != 0,
    });
    let shown = table::shown_rows(&model, filter, sort);
    let mut seen = vec![false; model.rows.len()];
    for &index in &shown {
        assert!(!std::mem::replace(&mut seen[index], true), "a row twice");
    }
    if let Some(sort) = sort.filter(|sort| !model.is_tree() && sort.column < model.columns.len()) {
        for pair in shown.windows(2) {
            let order = table::compare_cells(
                &model.rows[pair[0]][sort.column],
                &model.rows[pair[1]][sort.column],
            );
            let order = if sort.descending {
                order.reverse()
            } else {
                order
            };
            assert_ne!(order, std::cmp::Ordering::Greater, "out of order");
        }
    } else {
        assert!(shown.windows(2).all(|pair| pair[0] < pair[1]), "reordered");
    }

    // The CSV copy of a table of two columns or more reads back to the same rows.
    let csv = table::to_csv(&model, &shown, false);
    if model.columns.len() >= 2 && !shown.is_empty() && csv.len() <= table::MAX_BYTES {
        let again = table::parse(&csv).expect("the CSV copy reads back");
        let rows: Vec<&Vec<String>> = shown.iter().map(|&index| &model.rows[index]).collect();
        assert_eq!(
            again.rows.iter().collect::<Vec<_>>(),
            rows,
            "the CSV copy changed rows"
        );
    }

    // The formula guard only ever adds a leading `'`, and leaves no formula start behind.
    for cell in model.columns.iter().chain(model.rows.iter().flatten()) {
        let guarded = table::formula_guard(cell);
        if guarded != cell.as_str() {
            assert_eq!(guarded.strip_prefix('\''), Some(cell.as_str()));
        } else if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            assert!(
                cell.parse::<f64>().is_ok(),
                "an unguarded formula: {cell:?}"
            );
        }
    }

    let markdown = table::to_markdown(&model, &shown);
    let lines: Vec<&str> = markdown.lines().collect();
    assert_eq!(lines.len(), shown.len() + 2, "a row over several lines");
    for line in lines {
        let mut separators = 0;
        let mut escaped = false;
        for c in line.chars() {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '|' {
                separators += 1;
            }
        }
        assert_eq!(
            separators,
            model.columns.len() + 1,
            "a cell ends its column: {line}"
        );
    }
}
