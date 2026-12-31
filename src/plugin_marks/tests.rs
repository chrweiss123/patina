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

/// Every pattern the registration accepts (the subset of `patina_docks::MarkPattern`) also
/// compiles in the matcher, never marks nothing-wide text, and scans any text without a panic.
#[test]
fn every_accepted_pattern_compiles_and_marks_only_real_text() {
    let atoms = [
        "a", "b", "Z", "0", "-", "_", " ", ".", r"\d", r"\w", r"\s", r"\D", r"\W", r"\S", r"\.",
        r"\\", r"\(", r"\t", "[a-c]", "[^x]", r"[\d_]", "(ab)", "(?:a|bc)", "a|b", "(?i)",
    ];
    let quants = [
        "", "", "", "*", "+", "?", "{2}", "{1,}", "{0,3}", "{64}", "{65}", "{2,1}",
    ];
    let hay: Vec<Vec<char>> = [
        "",
        "a",
        "ab abc 12",
        "CVE-2024-1234 xx",
        "a\tb  c",
        "ä€💥 a-b_c",
        "\n\n",
        "zzzzzzzz",
    ]
    .iter()
    .map(|s| s.chars().collect())
    .collect();
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move |n: usize| {
        state ^= state >> 12;
        state ^= state << 25;
        state ^= state >> 27;
        (state.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
    };
    let mut accepted = 0;
    for i in 0..4000 {
        let mut p = String::new();
        if next(5) == 0 {
            p += "(?i)";
        }
        for _ in 0..1 + next(5) {
            p += atoms[next(atoms.len())];
            p += quants[next(quants.len())];
        }
        if next(8) == 0 {
            p.push(['(', ')', '[', '|', '\\', '^', '$'][next(7)]);
        }
        let Ok(mp) = patina_docks::MarkPattern::new(&p) else {
            continue;
        };
        accepted += 1;
        let marker = Marker::new([spec("r", mp.as_str())]);
        assert!(
            !marker.is_empty(),
            "#{i}: {p:?} is accepted but does not compile"
        );
        assert!(marker.scan(&[]).is_empty(), "#{i}: {p:?} marks empty text");
        for h in &hay {
            for m in marker.scan(h) {
                assert!(m.first < m.last && m.last <= h.len(), "#{i}: {p:?} {m:?}");
            }
        }
    }
    assert!(
        accepted > 500,
        "the generator reaches accepted patterns: {accepted}"
    );
}
