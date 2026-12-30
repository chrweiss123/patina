// SPDX-License-Identifier: GPL-3.0-or-later
//! The row models behind the preview's body: everything the view needs to know about rows
//! without drawing them (so it is tested without a window). A body is a list of equally high
//! rows, drawn only near the visible part: plain lines (with a wrap width), the visible part of
//! a JSON or YAML tree (folded nodes hide their rows), the records of a table.

use std::collections::HashSet;

use crate::modules::preview::tree::{summary, Value};

/// How a value is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Text,
    Str,
    Num,
    Word,
    Muted,
}

/// A value of the tree in file order (preorder), with what a row shows of it.
#[derive(Clone, Debug)]
pub struct Node {
    pub depth: usize,
    pub key: Option<String>,
    pub value: String,
    pub tone: Tone,
    /// The index after the last descendant (`index + 1` for a scalar).
    pub end: usize,
    pub container: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Flat {
    pub nodes: Vec<Node>,
}

impl Flat {
    pub fn build(root: &Value) -> Flat {
        let mut flat = Flat::default();
        flat.add(None, root, 0);
        flat
    }

    fn add(&mut self, key: Option<String>, v: &Value, depth: usize) {
        let at = self.nodes.len();
        self.nodes.push(Node {
            depth,
            key,
            value: summary(v),
            tone: match v {
                Value::Str(_) => Tone::Str,
                Value::Num(_) => Tone::Num,
                Value::Null | Value::Bool(_) => Tone::Word,
                Value::List(_) | Value::Map(_) => Tone::Muted,
            },
            end: at + 1,
            container: matches!(v, Value::List(_) | Value::Map(_)),
        });
        match v {
            Value::List(items) => {
                for (i, item) in items.iter().enumerate() {
                    self.add(Some(i.to_string()), item, depth + 1);
                }
            }
            Value::Map(pairs) => {
                for (k, item) in pairs {
                    self.add(Some(k.clone()), item, depth + 1);
                }
            }
            _ => {}
        }
        self.nodes[at].end = self.nodes.len();
    }

    /// The nodes that start folded: all containers below two levels, or below one level when
    /// the document is large.
    pub fn default_closed(&self) -> HashSet<usize> {
        let limit = if self.nodes.len() > 2000 { 1 } else { 2 };
        self.nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| n.container && n.depth >= limit && n.end > i + 1)
            .map(|(i, _)| i)
            .collect()
    }

    pub fn containers(&self) -> HashSet<usize> {
        self.nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| n.container && n.end > i + 1)
            .map(|(i, _)| i)
            .collect()
    }

    /// The indexes of the rows shown when the nodes in `closed` are folded.
    pub fn visible(&self, closed: &HashSet<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.nodes.len() {
            out.push(i);
            i = if closed.contains(&i) {
                self.nodes[i].end
            } else {
                i + 1
            };
        }
        out
    }

    /// The row text: `key: value`, indented.
    pub fn text(&self, i: usize) -> String {
        let n = &self.nodes[i];
        let indent = "  ".repeat(n.depth);
        match &n.key {
            Some(k) => format!("{indent}{k}: {}", n.value),
            None => format!("{indent}{}", n.value),
        }
    }
}

/// How wide each column of a table is, in characters, from its first rows.
pub fn column_widths(rows: &[Vec<String>], columns: usize) -> Vec<usize> {
    let mut w = vec![3usize; columns];
    for row in rows.iter().take(500) {
        for (i, cell) in row.iter().enumerate().take(columns) {
            w[i] = w[i].max(cell.chars().count().min(40));
        }
    }
    w
}

/// The visual rows of `lines` when wrapped at `cols` characters: `(line, first char)`.
pub fn wrap(lines: &[String], cols: usize) -> Vec<(u32, u32)> {
    let cols = cols.max(8);
    let mut out = Vec::with_capacity(lines.len());
    for (i, l) in lines.iter().enumerate() {
        let n = l.chars().count();
        let mut at = 0;
        loop {
            out.push((i as u32, at as u32));
            at += cols;
            if at >= n {
                break;
            }
        }
    }
    out
}

/// Characters `from..from + len` of `s`.
pub fn chars_of(s: &str, from: usize, len: usize) -> String {
    s.chars().skip(from).take(len).collect()
}

/// The rows whose text holds `query` (any case), at most `cap`.
pub fn find(rows: usize, text: impl Fn(usize) -> String, query: &str, cap: usize) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..rows {
        if text(i).to_lowercase().contains(&q) {
            out.push(i);
            if out.len() >= cap {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::preview::json;

    #[test]
    fn folding_hides_the_rows_below_a_node() {
        let v = json::parse(r#"{"a":{"b":1,"c":[1,2]},"d":3}"#).unwrap();
        let f = Flat::build(&v);
        assert_eq!(f.nodes.len(), 7);
        assert_eq!(f.visible(&HashSet::new()), (0..7).collect::<Vec<_>>());
        assert_eq!(f.visible(&HashSet::from([1])), vec![0, 1, 6]);
        assert_eq!(f.visible(&HashSet::from([0])), vec![0]);
        assert_eq!(f.text(1), "  a: {2}");
        assert_eq!(f.text(2), "    b: 1");
        assert_eq!(f.containers(), HashSet::from([0, 1, 3]));
        // small documents start open down to two levels
        assert_eq!(f.default_closed(), HashSet::from([3]));
    }

    #[test]
    fn a_large_tree_starts_folded_below_the_first_level() {
        let items: Vec<String> = (0..3000).map(|i| format!("[{i}]")).collect();
        let v = json::parse(&format!("[{}]", items.join(","))).unwrap();
        let f = Flat::build(&v);
        let closed = f.default_closed();
        assert_eq!(closed.len(), 3000);
        assert_eq!(f.visible(&closed).len(), 3001);
    }

    #[test]
    fn wrapping_and_searching() {
        let lines = vec!["abcdefghij".to_owned(), String::new(), "xy".to_owned()];
        assert_eq!(wrap(&lines, 8), vec![(0, 0), (0, 8), (1, 0), (2, 0)]);
        assert_eq!(chars_of("héllo", 1, 2), "él");
        let hits = find(3, |i| lines[i].clone(), " ABC ", 10);
        assert_eq!(hits, vec![0]);
        assert!(find(3, |i| lines[i].clone(), "", 10).is_empty());
        assert_eq!(find(3, |_| "a".into(), "a", 2).len(), 2);
    }

    #[test]
    fn column_widths_are_capped() {
        let rows = vec![
            vec!["a".to_owned(), "x".repeat(100)],
            vec!["abcdef".to_owned()],
        ];
        assert_eq!(column_widths(&rows, 2), vec![6, 40]);
    }
}
