// SPDX-License-Identifier: GPL-3.0-or-later
//! Host names from pasted text (the "Open hosts" dialog).

use super::launch::{validate_host, validate_user};

/// A host recognised in pasted text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedHost {
    pub host: String,
    /// From a `user@host` token; `None` for a bare host.
    pub user: Option<String>,
}

/// Result of [`parse_list`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedList {
    /// Valid hosts in their original order, without duplicates.
    pub valid: Vec<ParsedHost>,
    /// Tokens that are no valid host (or `user@host`), in order, each once.
    pub invalid: Vec<String>,
    /// How many valid tokens were dropped as duplicates.
    pub duplicates: usize,
}

/// Splits pasted text into hosts.
///
/// - Separators: line breaks, spaces, tabs, commas and semicolons.
/// - `#` starts a comment up to the line end (lists from `/etc/hosts` or files).
/// - Quotes around a token are removed (`"web01"`, `'web01'`), as are brackets
///   around a list (`[a, b]`, `(a b)`); a bracketed IPv6 address (`[::1]`) stays.
/// - `user@host` tokens give the user separately (split at the last `@`). A
///   duplicate is the same host (`host_key`: case-insensitive, `[::1]` = `::1`) with the
///   same user as written; the first spelling is kept.
pub fn parse_list(text: &str) -> ParsedList {
    let mut parsed = ParsedList::default();
    // (host key, user) of the valid hosts and the invalid tokens seen: a large list stays fast.
    let mut seen = std::collections::HashSet::new();
    let mut seen_invalid = std::collections::HashSet::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("");
        for token in line
            .split([' ', '\t', '\r', ',', ';'])
            .map(clean)
            .filter(|token| !token.is_empty())
        {
            match recognise(token) {
                Some(host) => {
                    if seen.insert((super::host_key(&host.host), host.user.clone())) {
                        parsed.valid.push(host);
                    } else {
                        parsed.duplicates += 1;
                    }
                }
                None => {
                    if seen_invalid.insert(token) {
                        parsed.invalid.push(token.to_owned());
                    }
                }
            }
        }
    }
    parsed
}

/// Removes surrounding white space, quotes and list brackets (also white space that only
/// shows once a bracket is gone, so a cleaned token comes out the same when cleaned again).
fn clean(token: &str) -> &str {
    let mut token = token;
    loop {
        let before = token;
        token = token.trim().trim_matches(['"', '\'']);
        // `[::1]` is an address, not a list.
        let bracketed_ipv6 = token.starts_with('[') && token.ends_with(']') && token.contains(':');
        if !bracketed_ipv6 {
            token = token
                .trim_start_matches(['[', '('])
                .trim_end_matches([']', ')']);
        }
        if token == before {
            return token;
        }
    }
}

fn recognise(token: &str) -> Option<ParsedHost> {
    let (user, host) = match token.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, token),
    };
    if !validate_host(host) || user.is_some_and(|user| !validate_user(user)) {
        return None;
    }
    Some(ParsedHost {
        host: host.to_owned(),
        user: user.map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(parsed: &ParsedList) -> Vec<String> {
        parsed
            .valid
            .iter()
            .map(|h| match &h.user {
                Some(user) => format!("{user}@{}", h.host),
                None => h.host.clone(),
            })
            .collect()
    }

    #[test]
    fn all_separators() {
        let parsed = parse_list("a b\tc,d;e\nf\r\ng , h;;\n\n  i  ");
        assert_eq!(
            hosts(&parsed),
            ["a", "b", "c", "d", "e", "f", "g", "h", "i"]
        );
        assert!(parsed.invalid.is_empty());
        assert_eq!(parsed.duplicates, 0);
    }

    #[test]
    fn duplicates_are_counted_and_order_kept() {
        let parsed = parse_list("web02 web01 WEB02 web01 root@web01 root@WEB01 admin@web01");
        assert_eq!(
            hosts(&parsed),
            ["web02", "web01", "root@web01", "admin@web01"]
        );
        assert_eq!(parsed.duplicates, 3);
    }

    #[test]
    fn invalid_tokens_are_marked_once() {
        let parsed = parse_list("good -bad host:22 a@b@c bad\u{1b}x -bad @host user@ ok");
        assert_eq!(hosts(&parsed), ["good", "ok"]);
        assert_eq!(
            parsed.invalid,
            ["-bad", "host:22", "a@b@c", "bad\u{1b}x", "@host", "user@"]
        );
    }

    #[test]
    fn comments_quotes_brackets() {
        let parsed = parse_list("# inventory\n10.0.0.1 web01 # main\n[\"db1\", 'db2']\n(x y)\n[::1] fe80::1 [2001:db8::1]\n");
        assert_eq!(
            hosts(&parsed),
            [
                "10.0.0.1",
                "web01",
                "db1",
                "db2",
                "x",
                "y",
                "[::1]",
                "fe80::1",
                "[2001:db8::1]"
            ]
        );
        assert!(parsed.invalid.is_empty(), "{:?}", parsed.invalid);
    }

    #[test]
    fn ipv6_with_and_without_brackets_is_one_host_and_large_lists_are_fine() {
        let parsed = parse_list("[::1] ::1 [FE80::1] fe80::1 root@::1");
        assert_eq!(hosts(&parsed), ["[::1]", "[FE80::1]", "root@::1"]);
        assert_eq!(parsed.duplicates, 2);
        let many: Vec<String> = (0..10_000).map(|n| format!("host-{n}")).collect();
        let parsed = parse_list(&many.join("\n"));
        assert_eq!(parsed.valid.len(), 10_000);
        assert_eq!(parsed.duplicates, 0);
        assert_eq!(parsed.valid[9_999].host, "host-9999");
    }

    #[test]
    fn white_space_inside_brackets_is_removed_so_a_token_reads_the_same_again() {
        let parsed = parse_list("[\u{b}\u{b}bad\u{1}x] ( web01 ) \"\u{b}db1\"");
        assert_eq!(hosts(&parsed), ["web01", "db1"]);
        assert_eq!(parsed.invalid, ["bad\u{1}x"]);
        // An invalid token written out one per line comes back unchanged.
        let again = parse_list(&parsed.invalid.join("\n"));
        assert_eq!(again.invalid, parsed.invalid);
    }

    #[test]
    fn empty_input() {
        assert_eq!(parse_list(""), ParsedList::default());
        assert_eq!(parse_list(" ,;\n\t# x"), ParsedList::default());
    }
}
