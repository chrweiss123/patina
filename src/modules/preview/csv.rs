// SPDX-License-Identifier: GPL-3.0-or-later
//! CSV and TSV for the preview: the delimiter is found from the first rows, quotes follow
//! RFC 4180 (a quoted cell may hold the delimiter, line breaks and `""`). Rows, columns and
//! the length of a cell are bounded, so a file of one endless row or of a million columns ends
//! in a cut table, not in a long wait.

/// Most rows kept (the header included).
pub const MAX_ROWS: usize = 100_000;
/// Most columns kept in a row.
pub const MAX_COLS: usize = 256;
/// Longest cell kept, in characters.
pub const MAX_CELL: usize = 500;

/// A cell after cleaning (tabs became spaces, so it may be longer again): cut to the limit,
/// with the mark of a cut cell.
pub fn fit(cell: String) -> String {
    // The mark of a cut cell counts: 500 characters and "…".
    match cell.char_indices().nth(MAX_CELL + 1) {
        None => cell,
        Some(_) => {
            let at = cell
                .char_indices()
                .nth(MAX_CELL)
                .map_or(cell.len(), |(at, _)| at);
            let mut cell = cell;
            cell.truncate(at);
            cell.push('…');
            cell
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub delimiter: char,
    pub rows: Vec<Vec<String>>,
    /// The widest row (after the column limit).
    pub columns: usize,
    /// Rows, columns or cells were cut by a limit.
    pub cut: bool,
}

/// The delimiter among `, ; tab |` that splits the first rows into the same, largest number of
/// cells (a comma wins a tie).
pub fn detect(text: &str) -> char {
    let mut best = (',', 0usize);
    for d in [',', ';', '\t', '|'] {
        let counts: Vec<usize> = text
            .lines()
            .take(20)
            .filter(|l| !l.trim().is_empty())
            .map(|l| count_fields(l, d))
            .collect();
        let Some(&first) = counts.first() else {
            continue;
        };
        if first > 1 && counts.iter().all(|c| *c == first) && first > best.1 {
            best = (d, first);
        }
    }
    best.0
}

/// The cells of one line (quotes only; a line break inside quotes is not looked at here).
fn count_fields(line: &str, d: char) -> usize {
    let mut n = 1;
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c == d && !quoted => n += 1,
            _ => {}
        }
    }
    n
}

pub fn parse(text: &str, delimiter: char) -> Table {
    let mut t = Table {
        delimiter,
        rows: Vec::new(),
        columns: 0,
        cut: false,
    };
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut cell_len = 0usize;
    let mut quoted = false;
    let mut was_quoted = false;
    let mut chars = text.chars().peekable();
    let push_cell = |row: &mut Vec<String>, cell: &mut String, len: &mut usize, cut: &mut bool| {
        if *len > MAX_CELL {
            cell.push('…');
            *cut = true;
        }
        if row.len() < MAX_COLS {
            row.push(std::mem::take(cell));
        } else {
            cell.clear();
            *cut = true;
        }
        *len = 0;
    };
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell_len += 1;
                    if cell_len <= MAX_CELL {
                        cell.push('"');
                    }
                }
                '"' => quoted = false,
                _ => {
                    cell_len += 1;
                    if cell_len <= MAX_CELL {
                        cell.push(c);
                    }
                }
            }
            continue;
        }
        match c {
            '"' if cell_len == 0 && !was_quoted => {
                quoted = true;
                was_quoted = true;
            }
            c if c == delimiter => {
                push_cell(&mut row, &mut cell, &mut cell_len, &mut t.cut);
                was_quoted = false;
            }
            '\r' => {}
            '\n' => {
                push_cell(&mut row, &mut cell, &mut cell_len, &mut t.cut);
                was_quoted = false;
                if row.len() > 1 || !row[0].is_empty() {
                    t.columns = t.columns.max(row.len());
                    t.rows.push(std::mem::take(&mut row));
                } else {
                    row.clear();
                }
                if t.rows.len() >= MAX_ROWS {
                    t.cut = true;
                    return t;
                }
            }
            _ => {
                cell_len += 1;
                if cell_len <= MAX_CELL {
                    cell.push(c);
                }
            }
        }
    }
    if cell_len > 0 || !row.is_empty() {
        push_cell(&mut row, &mut cell, &mut cell_len, &mut t.cut);
        t.columns = t.columns.max(row.len());
        t.rows.push(row);
    }
    t
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_cleaned_cell_stays_within_the_limit() {
        use super::*;
        let tabs = "\t".repeat(MAX_CELL);
        let t = parse(&format!("a,{tabs}\n"), ',');
        let cell = crate::modules::preview::text::clean_inline(&t.rows[0][1]);
        assert!(cell.chars().count() > MAX_CELL + 1);
        let fitted = fit(cell);
        assert_eq!(fitted.chars().count(), MAX_CELL + 1);
        assert!(fitted.ends_with('…'));
        assert_eq!(fit("short".into()), "short");
    }

    use super::*;

    #[test]
    fn the_delimiter_is_found() {
        assert_eq!(detect("a,b,c\n1,2,3\n"), ',');
        assert_eq!(detect("a;b;c\n1;2;3\n"), ';');
        assert_eq!(detect("a\tb\n1\t2\n"), '\t');
        assert_eq!(detect("a|b\n1|2\n"), '|');
        assert_eq!(
            detect("a,b;c\n1,2\n"),
            ',',
            "no consistent delimiter: comma"
        );
        assert_eq!(detect("\"a;b\",c\n1,2\n"), ',', "quotes hide a delimiter");
        assert_eq!(detect("just text\n"), ',');
    }

    #[test]
    fn quotes_follow_rfc_4180() {
        let t = parse("a,\"b,\"\"x\"\"\nline2\",c\r\n1,,3\n\n4,5\n", ',');
        assert_eq!(
            t.rows,
            vec![
                vec!["a", "b,\"x\"\nline2", "c"],
                vec!["1", "", "3"],
                vec!["4", "5"]
            ]
        );
        assert_eq!(t.columns, 3);
        assert!(!t.cut);
    }

    #[test]
    fn an_unclosed_quote_ends_at_the_end_of_the_file() {
        let t = parse("a,\"b\nc,d\n", ',');
        assert_eq!(t.rows, vec![vec!["a", "b\nc,d\n"]]);
    }

    #[test]
    fn hostile_tables_are_cut() {
        let wide = "x,".repeat(100_000);
        let t = parse(&wide, ',');
        assert_eq!(t.columns, MAX_COLS);
        assert!(t.cut);
        let long = format!("{}\n", "y".repeat(10_000_000));
        let t = parse(&long, ',');
        assert_eq!(t.rows[0][0].chars().count(), MAX_CELL + 1);
        let tall = "1\n".repeat(MAX_ROWS + 5);
        let t = parse(&tall, ',');
        assert_eq!(t.rows.len(), MAX_ROWS);
        assert!(t.cut);
        let quotes = "\"".repeat(1_000_000);
        let _ = parse(&quotes, ',');
    }
}
