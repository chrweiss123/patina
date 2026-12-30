// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the marks of plugins: the rules, the columns, the bounds and the hit under a column.

use super::*;
use crate::search::tests::{feed, term_with_history};

fn spec(id: &str, pattern: &str) -> Spec {
    Spec {
        owner: "plugin.demo".into(),
        id: id.into(),
        pattern: pattern.into(),
        color: Some("red".into()),
        line: Line::Dotted,
        hover: Some("card".into()),
        applies: Default::default(),
    }
}

fn spans(marker: &Marker, text: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    marker
        .scan(&chars)
        .iter()
        .map(|m| (m.first, m.last))
        .collect()
}

#[test]
fn a_rule_marks_its_matches_by_column() {
    let marker = Marker::new([spec("ticket", r"TKT-[0-9]+")]);
    assert_eq!(
        spans(&marker, "fix TKT-12 and TKT-345."),
        [(4, 10), (15, 22)]
    );
    // Wide characters before the match: columns, not bytes.
    assert_eq!(spans(&marker, "\u{4e2d}\u{0}x TKT-1"), [(4, 9)]);
    assert!(spans(&marker, "nothing here").is_empty());
}

#[test]
fn a_bad_or_slow_rule_is_left_out_and_the_row_is_bounded() {
    assert!(Marker::new([spec("bad", "(")]).is_empty());
    assert!(Marker::new([spec("lookahead", "a(?=b)")]).is_empty());
    let marker = Marker::new([spec("x", "x")]);
    let many = "x ".repeat(500);
    assert_eq!(spans(&marker, &many).len(), MAX_MARKS_PER_ROW);
    let long = format!("{} x", "-".repeat(MAX_ROW_CHARS));
    assert!(spans(&marker, &long).is_empty());
}

#[test]
fn the_viewport_and_the_hit_under_a_column() {
    let mut term = term_with_history(3, 40, 50, "");
    feed(&mut term, "ok\r\nsee TKT-77 now\r\nTKT-1");
    let marker = Marker::new([spec("ticket", r"TKT-[0-9]+")]);
    let rows = marker.rows(&term, Scope::ALL);
    assert_eq!(rows.len(), 3);
    assert!(rows[0].is_empty());
    assert_eq!(rows[1][0].first, 4);
    assert_eq!(
        look_at(&rows[1], 5),
        Some(Look {
            tone: Tone::Red,
            line: Line::Dotted
        })
    );
    assert_eq!(look_at(&rows[1], 3), None);
    let hit = marker.hit_at(&term, 1, 6, Scope::ALL).unwrap();
    assert_eq!(hit.text, "TKT-77");
    assert_eq!(hit.rule, "ticket");
    assert_eq!(hit.owner, "plugin.demo");
    assert_eq!(hit.hover.as_deref(), Some("card"));
    assert!(marker.hit_at(&term, 1, 0, Scope::ALL).is_none());
    assert!(marker.hit_at(&term, 99, 0, Scope::ALL).is_none());
    // No rules: nothing is scanned.
    assert!(Marker::default().rows(&term, Scope::ALL).is_empty());
}
