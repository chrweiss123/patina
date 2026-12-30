// SPDX-License-Identifier: GPL-3.0-or-later
//! The pattern filter of the broadcast selection: which panes a typed filter such as
//! `*-live-*, dns-*` keeps, and the quick filters "Only live" / "Without live".
//!
//! A filter is a list of patterns, separated by commas or white space. A pattern with `*`
//! (any run of characters) or `?` (one character) must match a whole host name or the whole
//! pane name; a pattern without them matches anywhere in either (the rule the live pattern
//! uses, see `guard::is_live`). Case is ignored, and so are a `user@` and a trailing dot.
//! A pattern `tag:name` or `group:name` keeps the panes of the hosts that carry that tag or are
//! in that group of the inventory (`inventory_app.rs`). No pattern keeps every pane.
//!
//! Pure functions only: they serve the selection card and the fuzz target.

use crate::snippet_scope;

/// Most patterns of one filter (as for a snippet's scope).
pub const MAX_PATTERNS: usize = snippet_scope::MAX_SCOPE_ITEMS;

/// What a pane is, for the filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// Its name as the selection shows it (the name given to it, else its title).
    pub name: String,
    /// Its host names, best first (as `snippet_scope::Target::hosts`: lowercase, without
    /// `user@` and a trailing dot).
    pub hosts: Vec<String>,
    /// Shown as live (opened for a live host, or a host matching the live pattern).
    pub live: bool,
    /// The labels of its hosts in the inventory: `tag:x` and `group:y`, lowercase.
    pub labels: Vec<String>,
}

/// The quick filter beside the patterns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveFilter {
    #[default]
    All,
    Only,
    Without,
}

/// The patterns of a typed filter: split at commas and white space, each once (ignoring
/// case), at most [`MAX_PATTERNS`]. Also how many were left out (a control character, too
/// long, or beyond the limit).
pub fn parse_patterns(text: &str) -> (Vec<String>, usize) {
    let mut patterns: Vec<String> = Vec::new();
    let mut rejected = 0;
    for item in split_items(text) {
        // Checked as kept: lowercase can be longer (`İ` becomes two characters).
        let item = item.to_lowercase();
        if !snippet_scope::pattern_ok(&item) {
            rejected += 1;
            continue;
        }
        if patterns.contains(&item) {
            continue;
        }
        if patterns.len() == MAX_PATTERNS {
            rejected += 1;
            continue;
        }
        patterns.push(item);
    }
    (patterns, rejected)
}

/// The items of a typed list: separated by commas or white space.
pub(crate) fn split_items(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|item| !item.is_empty())
}

/// `text` for comparing: lowercase, without a `user@` in front and a dot at the end. Not
/// `hosts::comparable_host`: this also runs on the typed pattern, where brackets stay.
fn normalise(text: &str) -> String {
    let text = text.rsplit('@').next().unwrap_or(text).trim();
    text.strip_suffix('.').unwrap_or(text).to_lowercase()
}

/// The label a pattern `tag:x` or `group:y` names (in the form [`Facts::labels`] has it).
pub(crate) fn label_of(pattern: &str) -> Option<String> {
    let (kind, name) = pattern.split_once(':')?;
    (matches!(kind, "tag" | "group") && !name.is_empty()).then(|| format!("{kind}:{name}"))
}

/// The labels of a host as [`Facts::labels`] holds them.
pub fn labels_of<'a>(
    tags: impl IntoIterator<Item = &'a String>,
    groups: impl IntoIterator<Item = &'a String>,
) -> Vec<String> {
    tags.into_iter()
        .map(|tag| format!("tag:{tag}"))
        .chain(
            groups
                .into_iter()
                .map(|group| format!("group:{}", group.to_lowercase())),
        )
        .collect()
}

/// Whether `pattern` matches one of the pane's hosts or its name (see the module comment).
pub fn matches(pattern: &str, facts: &Facts) -> bool {
    let pattern = normalise(pattern);
    if pattern.is_empty() {
        return false;
    }
    if let Some(label) = label_of(&pattern) {
        facts.labels.iter().any(|known| known == &label)
    } else if pattern.contains(['*', '?']) {
        facts
            .hosts
            .iter()
            .any(|host| snippet_scope::host_matches(&pattern, host))
            || crate::guard::glob_match(&pattern, facts.name.trim())
    } else {
        facts
            .hosts
            .iter()
            .any(|host| normalise(host).contains(&pattern))
            || facts.name.to_lowercase().contains(&pattern)
    }
}

/// Whether a pane with `facts` is kept by `patterns` (any of them; none keeps all) and the
/// quick filter `live`.
pub fn passes(patterns: &[String], live: LiveFilter, facts: &Facts) -> bool {
    let live_ok = match live {
        LiveFilter::All => true,
        LiveFilter::Only => facts.live,
        LiveFilter::Without => !facts.live,
    };
    live_ok && (patterns.is_empty() || patterns.iter().any(|pattern| matches(pattern, facts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(name: &str, hosts: &[&str], live: bool) -> Facts {
        Facts {
            name: name.to_owned(),
            hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
            live,
            labels: Vec::new(),
        }
    }

    #[test]
    fn tag_and_group_patterns_follow_the_labels_of_the_hosts() {
        let mut dns = facts("bash", &["dns-live-01"], false);
        dns.labels = labels_of(&["prod".to_owned()], &["Berlin".to_owned()]);
        assert!(matches("tag:prod", &dns) && matches("TAG:Prod", &dns));
        assert!(matches("group:berlin", &dns));
        assert!(!matches("tag:berlin", &dns) && !matches("group:prod", &dns));
        assert!(!matches("tag:", &dns), "an empty label matches nothing");
        // Not a label name: an ordinary pattern, found in the name or the host.
        assert!(!matches("tags:prod", &dns));
        let named = facts("tag:prod", &[], false);
        assert!(!matches("tag:prod", &named), "a pane name is no label");
        let patterns = vec!["tag:prod".to_owned()];
        assert!(passes(&patterns, LiveFilter::All, &dns));
        assert!(!passes(&patterns, LiveFilter::All, &named));
    }

    #[test]
    fn a_glob_matches_a_whole_host_or_the_whole_name() {
        let dns = facts("bash", &["dns-live-01"], true);
        assert!(matches("*-live-*", &dns));
        assert!(matches("dns-*", &dns));
        assert!(matches("DNS-LIVE-0?", &dns), "case is ignored");
        assert!(!matches("live-*", &dns), "a glob must match the whole name");
        assert!(matches("live-0", &dns), "without a wildcard: anywhere");
        assert!(
            matches("root@dns-*", &dns),
            "a user@ in the pattern is ignored"
        );
        assert!(matches("dns-live-0?.", &dns), "and so is a trailing dot");
        let named = facts("Web frontend", &[], false);
        assert!(matches("web*", &named));
        assert!(!matches("front*", &named));
    }

    #[test]
    fn a_pattern_without_wildcards_matches_anywhere() {
        let web = facts("api", &["web-live-a.example.com"], true);
        assert!(matches("-live-", &web));
        assert!(matches("EXAMPLE", &web));
        assert!(matches("pi", &web), "in the pane name too");
        assert!(matches("web-live-a.example.com.", &web));
        assert!(!matches("db", &web));
        assert!(!matches("", &web) && !matches("@", &web));
        // A pane without hosts is found by its name only.
        assert!(matches("bash", &facts("bash", &[], false)));
    }

    #[test]
    fn the_quick_filters_and_the_patterns_together() {
        let live = facts("a", &["dns-live-01"], true);
        let test = facts("b", &["dns-test-01"], false);
        let local = facts("bash", &[], false);
        let keep = |patterns: &[&str], filter| -> Vec<&str> {
            let patterns: Vec<String> = patterns.iter().map(|p| (*p).to_owned()).collect();
            [&live, &test, &local]
                .into_iter()
                .filter(|facts| passes(&patterns, filter, facts))
                .map(|facts| facts.name.as_str())
                .collect()
        };
        assert_eq!(keep(&[], LiveFilter::All), ["a", "b", "bash"]);
        assert_eq!(keep(&[], LiveFilter::Only), ["a"]);
        assert_eq!(keep(&[], LiveFilter::Without), ["b", "bash"]);
        assert_eq!(keep(&["dns-*"], LiveFilter::All), ["a", "b"]);
        assert_eq!(keep(&["dns-*"], LiveFilter::Without), ["b"]);
        assert_eq!(
            keep(&["dns-*", "bash"], LiveFilter::All),
            ["a", "b", "bash"]
        );
        assert!(keep(&["nothing"], LiveFilter::All).is_empty());
    }

    #[test]
    fn patterns_are_split_cleaned_and_limited() {
        assert_eq!(
            parse_patterns(" dns-*, *-live-*  web01,,DNS-*\tdb? "),
            (
                vec![
                    "dns-*".to_owned(),
                    "*-live-*".to_owned(),
                    "web01".to_owned(),
                    "db?".to_owned()
                ],
                0
            )
        );
        assert_eq!(parse_patterns(""), (Vec::new(), 0));
        assert_eq!(parse_patterns(" ,\n, "), (Vec::new(), 0));
        // A control character or an overlong pattern is left out and counted.
        let long = "x".repeat(snippet_scope::MAX_PATTERN_CHARS + 1);
        assert_eq!(
            parse_patterns(&format!("ok \u{1b}[2J {long} fine")),
            (vec!["ok".to_owned(), "fine".to_owned()], 2)
        );
        // At most 32; the 33rd is counted as left out.
        let many: String = (0..33).map(|i| format!("h{i} ")).collect();
        let (patterns, rejected) = parse_patterns(&many);
        assert_eq!((patterns.len(), rejected), (MAX_PATTERNS, 1));
        assert_eq!(patterns.last().map(String::as_str), Some("h31"));
        // The limit holds for the pattern as kept: `İ` is two characters in lowercase.
        let dotted = "\u{130}".repeat(snippet_scope::MAX_PATTERN_CHARS);
        assert_eq!(parse_patterns(&dotted), (Vec::new(), 1));
    }
}
