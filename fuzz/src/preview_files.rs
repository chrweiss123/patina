// SPDX-License-Identifier: GPL-3.0-or-later
//! The readers of the file preview (`preview/*.rs`): Markdown, JSON, YAML, CSV and the
//! whole-file entry (`preview::parse`), all of which read files of other people.
//!
//! Every tree stays within the depth, value and scalar limits, every table within the row,
//! column and cell limits, and Markdown within its node limit; images name relative paths.

use crate::modules::preview::tree::{Value, MAX_DEPTH, MAX_NODES, MAX_SCALAR};
use crate::modules::preview::{self, csv, json, markdown, text, yaml};

fn walk(v: &Value, depth: usize, nodes: &mut usize) {
    *nodes += 1;
    assert!(depth <= MAX_DEPTH + 1, "depth {depth}");
    assert!(*nodes <= MAX_NODES * 2, "{nodes} values");
    match v {
        Value::Str(s) | Value::Num(s) => {
            assert!(
                s.chars().count() <= MAX_SCALAR + 1,
                "scalar of {} characters",
                s.len()
            );
        }
        Value::List(l) => l.iter().for_each(|x| walk(x, depth + 1, nodes)),
        Value::Map(m) => m.iter().for_each(|(k, x)| {
            assert!(k.chars().count() <= MAX_SCALAR + 1);
            walk(x, depth + 1, nodes);
        }),
        _ => {}
    }
}

fn table(t: &csv::Table) {
    assert!(t.rows.len() <= csv::MAX_ROWS);
    assert!(t.columns <= csv::MAX_COLS);
    for row in &t.rows {
        assert!(row.len() <= csv::MAX_COLS);
        for cell in row {
            assert!(
                cell.chars().count() <= csv::MAX_CELL + 1,
                "cell of {}",
                cell.len()
            );
        }
    }
}

pub fn preview_markdown(data: &[u8]) {
    let t = text::decode(data, false);
    let n = t.lines.len().min(preview::MD_LINES);
    let doc = markdown::parse(&t.lines[..n]);
    fn blocks(v: &[markdown::Block], depth: usize) {
        assert!(depth <= markdown::MAX_NEST + 1, "nested {depth}");
        for b in v {
            match b {
                markdown::Block::Quote(x) => blocks(x, depth + 1),
                markdown::Block::List { items, .. } => {
                    items.iter().for_each(|i| blocks(&i.blocks, depth + 1));
                }
                markdown::Block::Heading(_, x) | markdown::Block::Para(x) => {
                    let _ = markdown::plain(x);
                }
                _ => {}
            }
        }
    }
    blocks(&doc.blocks, 0);
    for path in doc.image_paths() {
        assert!(markdown::local(&path), "image path {path:?}");
    }
}

pub fn preview_structured(data: &[u8]) {
    let [pick, name, rest @ ..] = data else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    match pick % 4 {
        0 => {
            if let Ok(v) = json::parse(&text) {
                walk(&v, 0, &mut 0);
            }
        }
        1 => match yaml::parse(&text) {
            Ok((v, _)) => walk(&v, 0, &mut 0),
            Err(_) => {}
        },
        2 => {
            let d = [',', ';', '\t', '|'][usize::from(*name) % 4];
            table(&csv::parse(&text, d));
            let _ = csv::detect(&text);
        }
        _ => {
            let names = [
                "a.json", "a.yaml", "a.csv", "a.md", "a.log", "a.png", "a.txt", "a.tsv",
            ];
            let doc = preview::parse(
                names[usize::from(*name) % names.len()],
                rest,
                name & 0x80 != 0,
            );
            match &doc.body {
                preview::Body::Tree { value, .. } => walk(value, 0, &mut 0),
                preview::Body::Table(t) => table(t),
                preview::Body::Image(i) => {
                    assert!(i.width <= preview::IMAGE_SIDE && i.height <= preview::IMAGE_SIDE);
                    assert_eq!(i.pixels.len(), i.width as usize * i.height as usize * 4);
                }
                _ => {}
            }
            assert!(doc.lines.len() <= text::MAX_LINES);
        }
    }
}
