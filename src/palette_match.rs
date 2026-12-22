// SPDX-License-Identifier: GPL-3.0-or-later
//! Fuzzy matching for the command palette: a case-insensitive subsequence match
//! with a score (prefix, word-start and consecutive-letter bonuses, a small
//! penalty for skipped letters and for long candidates) that also says which
//! letters matched, so the palette can highlight them.
//!
//! A query is split at white space; every term has to match on its own (in any
//! order), the scores add up and the matched positions are merged.

/// Points per matched letter.
const MATCH: i32 = 16;
/// Extra points when a letter directly follows the previous match.
const CONSECUTIVE: i32 = 32;
/// Extra points for a match at the start of a word (after a space, `-`, `:`, ...).
const WORD_START: i32 = 24;
/// Extra points when a term starts at the very beginning of the candidate.
const PREFIX: i32 = 40;
/// Penalty per skipped letter between two matches.
const GAP: i32 = 3;
/// Extra points when a term is the whole candidate (case-insensitive).
const EXACT: i32 = 60;
/// Candidate letters considered; the rest of a longer text is ignored.
const MAX_CHARS: usize = 120;
/// Letters of one query term considered.
const MAX_TERM_CHARS: usize = 40;
/// Terms of a query considered.
const MAX_TERMS: usize = 8;

const NONE: i32 = i32::MIN / 2;

/// How well a text matches: higher is better. `positions` are the indices (in
/// characters) of the matched letters, ascending and without duplicates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    pub positions: Vec<usize>,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn starts_word(text: &[char], index: usize) -> bool {
    index == 0 || !text[index - 1].is_alphanumeric()
}

/// Best way to lay `term` (lower case) over `text` (lower case) as a subsequence:
/// score and the positions, or `None` if it is not a subsequence.
fn match_term(term: &[char], text: &[char]) -> Option<(i32, Vec<usize>)> {
    let (m, n) = (term.len(), text.len());
    if m == 0 {
        return Some((0, Vec::new()));
    }
    if m > n {
        return None;
    }
    let bonus = |j: usize| MATCH + if starts_word(text, j) { WORD_START } else { 0 };
    // score[i * n + j]: best score with term[i] matched at text[j]; back: where term[i-1] matched.
    let mut score = vec![NONE; m * n];
    let mut back = vec![0usize; m * n];
    for j in 0..n {
        if text[j] == term[0] {
            score[j] = bonus(j) + if j == 0 { PREFIX } else { 0 };
        }
    }
    for i in 1..m {
        // Best of score[i-1][k] + GAP * k over k <= j - 2, so a gap of g costs GAP * g.
        let (mut gapped, mut gapped_from) = (NONE, 0usize);
        for j in 1..n {
            if j >= 2 {
                let k = j - 2;
                let value = score[(i - 1) * n + k];
                if value > NONE && value + GAP * k as i32 > gapped {
                    gapped = value + GAP * k as i32;
                    gapped_from = k;
                }
            }
            if text[j] != term[i] {
                continue;
            }
            let (mut best, mut from) = (NONE, 0usize);
            let adjacent = score[(i - 1) * n + j - 1];
            if adjacent > NONE {
                best = adjacent + CONSECUTIVE;
                from = j - 1;
            }
            if gapped > NONE && gapped - GAP * (j as i32 - 1) > best {
                best = gapped - GAP * (j as i32 - 1);
                from = gapped_from;
            }
            if best > NONE {
                score[i * n + j] = best + bonus(j);
                back[i * n + j] = from;
            }
        }
    }
    let last = (0..n)
        .filter(|&j| score[(m - 1) * n + j] > NONE)
        .max_by_key(|&j| (score[(m - 1) * n + j], std::cmp::Reverse(j)))?;
    let best = score[(m - 1) * n + last];
    let mut positions = vec![0; m];
    let mut j = last;
    for i in (0..m).rev() {
        positions[i] = j;
        if i > 0 {
            j = back[i * n + j];
        }
    }
    Some((best, positions))
}

/// Matches `query` against `candidate`. An empty (or white-space) query matches
/// everything with the score 0 and no positions.
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<Match> {
    let original: Vec<char> = candidate.chars().take(MAX_CHARS).collect();
    let text: Vec<char> = original.iter().copied().map(lower).collect();
    let mut total = 0;
    let mut positions: Vec<usize> = Vec::new();
    for word in query.split_whitespace().take(MAX_TERMS) {
        let term: Vec<char> = word.chars().take(MAX_TERM_CHARS).map(lower).collect();
        let (score, hit) = match_term(&term, &text)?;
        total += score;
        if term == text {
            total += EXACT;
        }
        positions.extend(hit);
    }
    if positions.is_empty() {
        return Some(Match {
            score: 0,
            positions,
        });
    }
    positions.sort_unstable();
    positions.dedup();
    // Longer candidates rank a little lower than shorter ones that match equally well.
    Some(Match {
        score: total - original.len() as i32 / 4,
        positions,
    })
}

/// How much less a match in the secondary text (the other language, the hint) counts.
const SECONDARY_PENALTY: i32 = 30;

/// The best match of `query` over a candidate's primary text (shown, highlighted) and
/// its secondary texts (the title in the other language, the hint: found, but
/// without highlight and a little behind a match in the title).
pub fn best_match(query: &str, primary: &str, secondary: &[&str]) -> Option<Match> {
    let first = fuzzy_match(query, primary);
    let other = secondary
        .iter()
        .filter_map(|text| fuzzy_match(query, text))
        .map(|found| Match {
            score: found.score - SECONDARY_PENALTY,
            positions: Vec::new(),
        })
        .max_by_key(|found| found.score);
    match (first, other) {
        (Some(first), Some(other)) if other.score > first.score => Some(other),
        (Some(first), _) => Some(first),
        (None, other) => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(query: &str, candidate: &str) -> Option<i32> {
        fuzzy_match(query, candidate).map(|found| found.score)
    }

    #[test]
    fn subsequences_match_case_insensitively() {
        assert!(fuzzy_match("nt", "New tab").is_some());
        assert!(fuzzy_match("NEW", "new tab").is_some());
        assert!(
            fuzzy_match("tbn", "New tab").is_none(),
            "letters must keep their order"
        );
        assert!(fuzzy_match("x", "New tab").is_none());
        assert!(fuzzy_match("new tab and more", "New tab").is_none());
        // Umlauts and other letters.
        assert!(fuzzy_match("schließ", "Pane schließen").is_some());
        assert!(fuzzy_match("ÄNDERN", "Ändern").is_some());
    }

    #[test]
    fn empty_query_matches_everything_without_highlight() {
        assert_eq!(
            fuzzy_match("", "anything"),
            Some(Match {
                score: 0,
                positions: vec![]
            })
        );
        assert_eq!(
            fuzzy_match("   ", "anything").map(|found| found.positions),
            Some(vec![])
        );
        assert_eq!(
            fuzzy_match("", ""),
            Some(Match {
                score: 0,
                positions: vec![]
            })
        );
    }

    #[test]
    fn positions_say_which_letters_matched() {
        assert_eq!(fuzzy_match("new", "New tab").unwrap().positions, [0, 1, 2]);
        assert_eq!(fuzzy_match("nt", "New tab").unwrap().positions, [0, 4]);
        // Terms may come in any order; positions are merged and sorted.
        assert_eq!(
            fuzzy_match("tab new", "New tab").unwrap().positions,
            [0, 1, 2, 4, 5, 6]
        );
        // Positions count characters, not bytes.
        assert_eq!(fuzzy_match("ß", "Pane schließen").unwrap().positions, [11]);
    }

    #[test]
    fn prefix_word_start_and_consecutive_letters_score_higher() {
        // Prefix beats a match in the middle.
        assert!(score("tab", "Tab left").unwrap() > score("tab", "New tab").unwrap());
        // Word start beats the middle of a word.
        assert!(score("sp", "Split below").unwrap() > score("sp", "Hospital").unwrap());
        assert!(score("tab", "New tab").unwrap() > score("tab", "Stable").unwrap());
        // Consecutive beats scattered.
        assert!(score("spl", "Split below").unwrap() > score("spl", "Search pane left").unwrap());
        // An exact match beats a longer candidate that only starts with it.
        assert!(score("copy", "Copy").unwrap() > score("copy", "Copy output").unwrap());
        // Shorter wins between equal matches.
        assert!(score("zoom", "Zoom in").unwrap() > score("zoom", "Zoom in the terminal").unwrap());
    }

    #[test]
    fn best_layout_is_found_not_just_the_first() {
        // "ab" in "xaxbab": the consecutive pair at the end beats the scattered first letters.
        let found = fuzzy_match("ab", "xaxbab").unwrap();
        assert_eq!(found.positions, [4, 5]);
        // The word start is preferred to an earlier letter in the middle of a word.
        let found = fuzzy_match("sb", "Search below").unwrap();
        assert_eq!(found.positions, [0, 7]);
    }

    #[test]
    fn long_and_odd_inputs_do_not_blow_up() {
        let long = "ab".repeat(500);
        assert!(fuzzy_match("abab", &long).is_some());
        assert!(fuzzy_match(&"a".repeat(500), "a").is_none());
        // Only the first letters of a long text count.
        let tail = format!("{}z", "a".repeat(300));
        assert!(fuzzy_match("z", &tail).is_none());
        assert!(fuzzy_match("a b c d e f g h i j k l", "abcdefghijkl").is_some());
        assert!(fuzzy_match("\u{0}", "text").is_none());
    }

    #[test]
    fn secondary_texts_are_found_but_rank_behind_the_title() {
        let title = best_match("kopier", "Copy", &["Kopieren"]).unwrap();
        assert!(
            title.positions.is_empty(),
            "a match in the other language has no highlight"
        );
        let direct = best_match("cop", "Copy", &["Kopieren"]).unwrap();
        assert_eq!(direct.positions, [0, 1, 2]);
        assert!(best_match("zzz", "Copy", &["Kopieren"]).is_none());
        // The hint finds the entry, behind a title match of the same quality.
        let in_title = best_match("web", "web01", &["tab"]).unwrap();
        let in_hint = best_match("web", "Shell", &["web01"]).unwrap();
        assert!(in_title.score > in_hint.score);
    }
}
