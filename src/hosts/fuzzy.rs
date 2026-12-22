// SPDX-License-Identifier: GPL-3.0-or-later
//! Fuzzy matching for the host picker.

use super::Host;

/// Points per matched character.
const MATCH: i32 = 16;
/// Extra points when a character directly follows the previous match.
const CONSECUTIVE: i32 = 32;
/// Extra points for a match at the start of a segment (after `.`, `-`, `_`,
/// `@`, space, `/`, `:`).
const SEGMENT_START: i32 = 20;
/// Extra points when the first query character matches the candidate's first one.
const PREFIX: i32 = 24;
/// Penalty per skipped candidate character between two matches.
const GAP: i32 = 3;
/// Longest candidate considered (host names are at most 253 characters).
const MAX_CANDIDATE: usize = 512;

/// Score of `query` as a case-insensitive subsequence of `candidate`, or `None`
/// if it does not match. Higher is better: contiguous runs, matches at segment
/// starts and a prefix match score higher, longer candidates slightly lower. An
/// empty query matches everything with 0 points minus the length penalty.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    let original: Vec<char> = candidate.chars().take(MAX_CANDIDATE + 1).collect();
    if original.len() > MAX_CANDIDATE {
        return None;
    }
    // Lower-case per character, so that positions stay aligned.
    let text: Vec<char> = original
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let length_penalty = text.len() as i32 / 4;
    if query.is_empty() {
        return Some(-length_penalty);
    }
    if query.len() > text.len() {
        return None;
    }
    let bonus = |j: usize| -> i32 {
        let mut points = MATCH;
        if j == 0 || matches!(text[j - 1], '.' | '-' | '_' | '@' | ' ' | '/' | ':') {
            points += SEGMENT_START;
        }
        points
    };

    // best[j]: best score with the current query character matched at `j`.
    const NONE: i32 = i32::MIN / 2;
    let mut previous: Vec<i32> = (0..text.len())
        .map(|j| {
            if text[j] == query[0] {
                bonus(j) + if j == 0 { PREFIX } else { 0 }
            } else {
                NONE
            }
        })
        .collect();
    for &q in &query[1..] {
        let mut current = vec![NONE; text.len()];
        // Best of previous[k] - GAP * (j - k - 1) over k < j - 1, kept incrementally.
        let mut gapped = NONE;
        for j in 1..text.len() {
            if j >= 2 {
                gapped = gapped.max(previous[j - 2]) - GAP;
            }
            if text[j] != q {
                continue;
            }
            let adjacent = previous[j - 1] + CONSECUTIVE;
            let best = adjacent.max(gapped);
            if best > NONE / 2 {
                current[j] = best + bonus(j);
            }
        }
        previous = current;
    }
    let best = previous.into_iter().max()?;
    (best > NONE / 2).then_some(best - length_penalty)
}

/// Points subtracted when only the user matches a term.
const USER_PENALTY: i32 = 10;
/// Points subtracted when only the source label matches a term.
const LABEL_PENALTY: i32 = 20;

/// Hosts matching `query`, best first (ties keep their order). The query is
/// split at whitespace; every term must match the name, the user or the source
/// label (name matches count most). An empty query returns all hosts in order.
pub fn search<'a>(query: &str, hosts: &'a [Host]) -> Vec<&'a Host> {
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return hosts.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &Host)> = hosts
        .iter()
        .enumerate()
        .filter_map(|(index, host)| {
            let label = host.source.label();
            let mut total = 0;
            for term in &terms {
                let name = fuzzy_score(term, &host.name);
                let user = host
                    .user
                    .as_deref()
                    .and_then(|user| fuzzy_score(term, user))
                    .map(|s| s - USER_PENALTY);
                let source = fuzzy_score(term, &label).map(|s| s - LABEL_PENALTY);
                total += [name, user, source].into_iter().flatten().max()?;
            }
            Some((total, index, host))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, host)| host).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Connect, SourceId};
    use super::*;

    fn host(name: &str, user: Option<&str>, source: SourceId) -> Host {
        Host {
            name: name.to_owned(),
            user: user.map(str::to_owned),
            source,
            connect: Connect::Ssh,
        }
    }

    #[test]
    fn subsequence_matching() {
        assert!(fuzzy_score("dl1", "dns-live-01").is_some());
        assert!(fuzzy_score("DNS", "dns-live-01").is_some());
        assert!(fuzzy_score("dns", "DNS-LIVE").is_some());
        assert!(fuzzy_score("xyz", "dns-live-01").is_none());
        assert!(fuzzy_score("10d", "dns-live-01").is_none());
        assert!(fuzzy_score("long query", "short").is_none());
        assert_eq!(fuzzy_score("", "ab"), Some(0));
        assert!(fuzzy_score("a", &"a".repeat(600)).is_none());
    }

    #[test]
    fn ranking_rules() {
        let s = |q: &str, c: &str| fuzzy_score(q, c).unwrap();
        // Contiguous beats scattered.
        assert!(s("web", "web01") > s("web", "w-e-b"));
        // Segment start beats the middle of a word.
        assert!(s("live", "dns-live") > s("live", "dnslive0"));
        // Prefix beats the same match later.
        assert!(s("db", "db-01") > s("db", "x-db-01"));
        // Shorter candidates win when the rest is equal.
        assert!(s("web", "web01") > s("web", "web01.example.org"));
        // Acronym of segment starts beats a scattered match.
        assert!(s("dl", "dns-live") > s("dl", "oddly"));
    }

    #[test]
    fn best_alignment_is_found() {
        let s = |q: &str, c: &str| fuzzy_score(q, c).unwrap();
        // The best alignment is used, never a worse greedy one.
        assert!(s("live", "l-x-live") >= s("live", "y-x-live"));
        let far = "x".repeat(70);
        assert!(s("live", &format!("l{far}-live")) > s("live", &format!("l{far}-lxixvxe")));
        assert!(s("abc", "xabc") > s("abc", "axbxc"));
    }

    #[test]
    fn search_over_name_user_and_label() {
        let hosts = vec![
            host("web01", None, SourceId::History),
            host(
                "dns-live-01",
                Some("root"),
                SourceId::List("DNS live".into()),
            ),
            host("dns-test-01", None, SourceId::SshConfig),
            host("mail", Some("admin"), SourceId::Teleport),
        ];
        let names = |q: &str| {
            search(q, &hosts)
                .into_iter()
                .map(|h| h.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["web01", "dns-live-01", "dns-test-01", "mail"]);
        assert_eq!(names("dns"), ["dns-live-01", "dns-test-01"]);
        assert_eq!(names("live"), ["dns-live-01"]);
        assert_eq!(names("admin"), ["mail"]);
        assert_eq!(names("teleport"), ["mail"]);
        // Every term must match somewhere.
        assert_eq!(names("dns root"), ["dns-live-01"]);
        assert_eq!(names("dns nobody"), Vec::<&str>::new());
        // A name match ranks above a label-only match.
        assert_eq!(names("dl")[0], "dns-live-01");
    }
}
