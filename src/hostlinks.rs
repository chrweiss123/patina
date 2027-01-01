// SPDX-License-Identifier: GPL-3.0-or-later
//! Host names and IP addresses in terminal text, for Ctrl+click (extra "ctrl_click_hosts").
//!
//! A click only fills the quick connect with what was found; nothing connects without the
//! user pressing Enter there. The text comes from programs, so the recogniser is strict: only
//! the characters a host name or address can have, rules that keep file names, versions and
//! times out, and in the end the same checks as every host passed to ssh
//! (`hosts::validate_host` / `validate_user`). URLs win: a host inside a URL is never one.

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Term;

use crate::cleantext::is_digits;
use crate::hosts::{validate_host, validate_user};
use crate::links::{self, Link};
use crate::search::{joined_cells, piece_containing, Pos};

/// Longest host name (as `hosts::validate_host`).
const MAX_HOST_CHARS: usize = 253;
/// Longest run of host characters looked at (a host name, or an IPv6 address with zone and
/// port); longer runs are no host.
const MAX_RUN_CHARS: usize = MAX_HOST_CHARS + 8;
/// Longest label of a host name.
const MAX_LABEL_CHARS: usize = 63;
/// The last label of a host name: 2 to 24 letters.
const TLD_CHARS: std::ops::RangeInclusive<usize> = 2..=24;

/// Endings of file names that are never taken for a top-level domain.
const FILE_ENDINGS: &[&str] = &[
    "txt", "log", "conf", "cfg", "ini", "json", "yaml", "yml", "toml", "xml", "html", "htm", "md",
    "rst", "csv", "sql", "db", "sqlite", "rs", "py", "js", "ts", "go", "java", "rb", "pl", "php",
    "sh", "bash", "zsh", "c", "h", "cc", "cpp", "hpp", "o", "a", "so", "lock", "pid", "sock",
    "tar", "gz", "tgz", "bz2", "xz", "zst", "zip", "rpm", "deb", "iso", "img", "png", "jpg",
    "jpeg", "gif", "svg", "pdf", "service", "socket", "timer", "target", "mount", "bak", "tmp",
    "swp", "key", "pem", "crt", "cer", "csr", "pub", "gpg", "asc", "sig", "out", "err", "env",
    "tpl", "j2", "wasm", "exe", "dll", "bin", "jar", "war", "class",
];

/// A host found in text: the characters it covers and what goes into the quick connect
/// (`host` or `user@host`; IPv6 without brackets).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostHit {
    pub range: Range<usize>,
    pub target: String,
}

/// A character a host name, an IPv4 or IPv6 address (with zone and port) is made of.
fn is_run_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%')
}

/// A character of a host name or a user name.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')
}

/// Whether a host may start after `c` (`None`: the line's start). Paths (`src/main.rs`,
/// `~/x.conf`), variables and words glued to it keep it from being one.
fn starts_after(c: Option<char>) -> bool {
    c.is_none_or(|c| {
        !(c.is_alphanumeric() || matches!(c, '/' | '\\' | '.' | '-' | '_' | '~' | '$'))
    })
}

/// Whether a host may end before `c` (`None`: the line's end). `host/path` keeps `host`; a
/// name before `@` is a user, not a host.
fn ends_before(c: Option<char>) -> bool {
    c.is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '\\' | '@')))
}

/// All hosts in `chars`: sorted, not overlapping, none inside a URL (the program asks
/// [`link_or_host_at`]).
#[cfg(any(test, fuzzing))]
pub fn find_hosts(chars: &[char]) -> Vec<HostHit> {
    find_hosts_with(chars, &links::find_url_ranges(chars))
}

/// [`find_hosts`] with the URLs of `chars` already found (`links::find_url_ranges`).
fn find_hosts_with(chars: &[char], urls: &[Range<usize>]) -> Vec<HostHit> {
    let mut found: Vec<HostHit> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let bracket = chars[i] == '[';
        if !bracket && !is_run_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = if bracket { i + 1 } else { i };
        let mut end = start;
        while end < chars.len() && is_run_char(chars[end]) {
            end += 1;
        }
        let closed = bracket && chars.get(end) == Some(&']');
        let after = if closed { end + 1 } else { end };
        let before = if bracket { i } else { start };
        let next = after.max(i + 1);
        let fits = end > start
            && end - start <= MAX_RUN_CHARS
            && starts_after(before.checked_sub(1).map(|at| chars[at]))
            && ends_before(chars.get(after).copied());
        let hit = fits
            .then(|| recognise(chars, start, end, closed))
            .flatten()
            .and_then(|(range, host)| with_user(chars, range, host, bracket))
            .filter(|hit| {
                !urls
                    .iter()
                    .any(|url| url.start < hit.range.end && hit.range.start < url.end)
            });
        if let Some(hit) = hit {
            if found
                .last()
                .is_none_or(|last| last.range.end <= hit.range.start)
            {
                found.push(hit);
            }
        }
        i = next;
    }
    found
}

/// The host in the run `chars[start..end]` (in brackets when `bracketed`), with the range of
/// its characters; `None` when the run is no host. A user in front is not looked at here.
fn recognise(
    chars: &[char],
    start: usize,
    end: usize,
    bracketed: bool,
) -> Option<(Range<usize>, Host)> {
    let run = &chars[start..end];
    let colons = run.iter().filter(|&&c| c == ':').count();
    if bracketed || colons >= 2 {
        return ipv6(run).map(|text| (start..end, Host::Ipv6(text)));
    }
    // One colon: a port or a path after the host (`10.0.0.1:22`, `host:/srv`).
    let host_end = run
        .iter()
        .position(|&c| c == ':')
        .map_or(end, |at| start + at);
    let (first, last) = trim(chars, start, host_end);
    let name = &chars[first..last];
    if name.is_empty() || name.contains(&'%') {
        return None;
    }
    let text: String = name.iter().collect();
    let labels: Vec<&str> = text.split('.').collect();
    if labels.iter().all(|label| is_digits(label)) {
        return ipv4(&labels).then_some((first..last, Host::Ipv4(text)));
    }
    host_name(&labels).map(|single| {
        (
            first..last,
            if single {
                Host::Single(text)
            } else {
                Host::Name(text)
            },
        )
    })
}

/// What a run turned out to be.
enum Host {
    Ipv4(String),
    Ipv6(String),
    /// A name of two labels or more.
    Name(String),
    /// A name of one label: a host only with a user in front (`root@web01`).
    Single(String),
}

/// The run without trailing dots and without leading or trailing `-` and `_`.
fn trim(chars: &[char], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && matches!(chars[start], '-' | '_') {
        start += 1;
    }
    while end > start && matches!(chars[end - 1], '.' | '-' | '_') {
        end -= 1;
    }
    (start, end)
}

/// Four decimal parts of 0 to 255 without leading zeros.
fn ipv4(labels: &[&str]) -> bool {
    labels.len() == 4
        && labels.iter().all(|label| {
            label.len() <= 3
                && (label.len() == 1 || !label.starts_with('0'))
                && label.parse::<u16>().is_ok_and(|value| value <= 255)
        })
}

/// An IPv6 address (optionally with a zone): two colons or more, `::` or all eight groups, at
/// least one decimal digit (keeps `std::io`, `dead::beef` and times like `12:30:45` out).
fn ipv6(run: &[char]) -> Option<String> {
    let colons = run.iter().filter(|&&c| c == ':').count();
    let text: String = run.iter().collect();
    let address = text.split('%').next().unwrap_or_default();
    let ok = colons >= 2
        && (address.contains("::") || colons == 7)
        && address.bytes().any(|b| b.is_ascii_digit())
        && validate_host(&text);
    ok.then_some(text)
}

/// Whether `labels` make a host name, and whether it is a single label (`Some(true)`). Two
/// labels or more need a top-level domain of 2 to 24 letters that is no file ending.
fn host_name(labels: &[&str]) -> Option<bool> {
    let length = labels.iter().map(|label| label.len() + 1).sum::<usize>() - 1;
    let labels_ok = labels.iter().all(|label| {
        !label.is_empty()
            && label.len() <= MAX_LABEL_CHARS
            && !label.starts_with('-')
            && !label.ends_with('-')
    });
    if length > MAX_HOST_CHARS || !labels_ok {
        return None;
    }
    let [.., tld] = labels else {
        return None;
    };
    if labels.len() == 1 {
        return Some(true);
    }
    let tld_ok = TLD_CHARS.contains(&tld.len())
        && tld.bytes().all(|b| b.is_ascii_alphabetic())
        && !FILE_ENDINGS
            .iter()
            .any(|ending| ending.eq_ignore_ascii_case(tld));
    tld_ok.then_some(false)
}

/// The hit for `host`: with the user written directly in front of it (`root@web01`), or the
/// host alone. A single label is a host only with a user (and not when it is all digits).
fn with_user(chars: &[char], range: Range<usize>, host: Host, bracketed: bool) -> Option<HostHit> {
    let at = if bracketed {
        range.start.checked_sub(2)
    } else {
        range.start.checked_sub(1)
    };
    let user = at.filter(|&at| chars[at] == '@').and_then(|at| {
        let mut first = at;
        while first > 0 && is_name_char(chars[first - 1]) {
            first -= 1;
        }
        let user: String = chars[first..at].iter().collect();
        (validate_user(&user) && starts_after(first.checked_sub(1).map(|i| chars[i])))
            .then_some((first, user))
    });
    let (name, single) = match host {
        Host::Ipv4(name) | Host::Ipv6(name) | Host::Name(name) => (name, false),
        Host::Single(name) => (name, true),
    };
    if single && (user.is_none() || is_digits(&name)) {
        return None;
    }
    if !validate_host(&name) {
        return None;
    }
    Some(match user {
        Some((first, user)) => HostHit {
            range: first..range.end,
            target: format!("{user}@{name}"),
        },
        None => HostHit {
            range,
            target: name,
        },
    })
}

/// The host that a selected `text` is as a whole (`host` or `user@host`, as the quick connect
/// takes it), with the same strict rules as a host in the terminal text; `None` for anything
/// else (more than one word, a host inside other text, a file name, a URL).
pub fn host_of_text(text: &str) -> Option<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    if chars.is_empty() || chars.len() > MAX_RUN_CHARS + MAX_HOST_CHARS {
        return None;
    }
    let mut hits = find_hosts_with(&chars, &links::find_url_ranges(&chars)).into_iter();
    match (hits.next(), hits.next()) {
        (Some(hit), None) if hit.range == (0..chars.len()) => Some(hit.target),
        _ => None,
    }
}

/// The host that covers column `col` in row `line` (grid coordinate) with its target (see
/// [`link_or_host_at`]).
#[cfg(test)]
pub fn host_at<T>(term: &Term<T>, line: i32, col: usize) -> Option<(Link, String)> {
    let (link, target) = link_or_host_at(term, line, col, true)?;
    Some((link, target?))
}

/// What covers column `col` in row `line` (grid coordinate): the URL there (`None` beside
/// it), else, with `hosts`, the host there with its target (URLs win: a host inside one is
/// never found). Rows of a soft-wrapped line are joined, so either can be hit on any of its
/// rows; hidden text and cells under images are blank there. The line is read and scanned
/// for URLs once for both.
pub fn link_or_host_at<T>(
    term: &Term<T>,
    line: i32,
    col: usize,
    hosts: bool,
) -> Option<(Link, Option<String>)> {
    let grid = term.grid();
    if line < grid.topmost_line().0 || line > grid.bottommost_line().0 {
        return None;
    }
    let (first, last) = piece_containing(grid, line);
    let cells = joined_cells(grid, first, last);
    let chars: Vec<char> = cells.iter().map(|cell| cell.c).collect();
    let urls = links::find_url_ranges(&chars);
    let at = Pos::new(line, col);
    let link_of = |range: &Range<usize>, url: String| Link {
        start: cells[range.start].first(),
        end: cells[range.end - 1].last(),
        url,
    };
    let url = urls
        .iter()
        .map(|range| link_of(range, chars[range.clone()].iter().collect()))
        .find(|link| link.contains(at));
    if let Some(link) = url {
        return Some((link, None));
    }
    if !hosts {
        return None;
    }
    find_hosts_with(&chars, &urls).into_iter().find_map(|hit| {
        let link = link_of(&hit.range, hit.target.clone());
        link.contains(at).then_some((link, Some(hit.target)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn targets(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        find_hosts(&chars)
            .into_iter()
            .map(|hit| hit.target)
            .collect()
    }

    #[test]
    fn a_selection_is_a_host_only_as_a_whole() {
        assert_eq!(
            host_of_text("  db7.example.org\n").as_deref(),
            Some("db7.example.org")
        );
        assert_eq!(
            host_of_text("admin@db7.example.org").as_deref(),
            Some("admin@db7.example.org")
        );
        assert_eq!(host_of_text("10.1.2.3").as_deref(), Some("10.1.2.3"));
        for text in [
            "",
            "   ",
            "see db7.example.org",
            "db7.example.org db8.example.org",
            "config.toml",
            "https://db7.example.org/x",
            "db7.example.org;rm -rf",
            "$(reboot).example.org",
        ] {
            assert_eq!(host_of_text(text), None, "{text:?}");
        }
        assert_eq!(host_of_text(&"a".repeat(2000)), None);
    }

    #[test]
    fn host_names_and_addresses_are_found() {
        for (text, target) in [
            ("web-01.example.com", "web-01.example.com"),
            ("ssh db1.prod.internal now", "db1.prod.internal"),
            ("10.0.0.1", "10.0.0.1"),
            ("10.0.0.1:22", "10.0.0.1"),
            ("[2001:db8::1]:22", "2001:db8::1"),
            ("fe80::1%eth0", "fe80::1%eth0"),
            ("2001:db8:0:0:0:0:0:1", "2001:db8:0:0:0:0:0:1"),
            ("root@web01:~$ ", "root@web01"),
            ("admin@db.example.org", "admin@db.example.org"),
            ("(host.example.com)", "host.example.com"),
            ("see host.example.com.", "host.example.com"),
            ("host.example.com/path", "host.example.com"),
            ("scp a host.example.com:/srv", "host.example.com"),
            ("connect to 'web02.example.net'", "web02.example.net"),
            ("root@10.0.0.1", "root@10.0.0.1"),
            ("--web.example.com", "web.example.com"),
        ] {
            assert_eq!(targets(text), [target], "{text}");
        }
    }

    #[test]
    fn file_names_versions_and_times_are_no_hosts() {
        for text in [
            "file.txt",
            "main.rs",
            "src/foo.conf",
            "~/a.b.json",
            "1.2.3",
            "v2.3.4",
            "1.2.3.4.5",
            "256.1.1.1",
            "010.1.1.1",
            "12:30:45",
            "std::io",
            "dead::beef",
            "::",
            "e.g.",
            "a.b",
            "web01",
            "python3.11",
            "1.2.3-beta",
            "https://x.example.com/p",
            "see http://10.0.0.1:8080/ now",
            "$HOME.example",
            "user@123",
            "äbc.example.com",
            "x.example.comü",
            "C:\\host.example.com",
            "first.last@",
        ] {
            assert!(targets(text).is_empty(), "{text}: {:?}", targets(text));
        }
    }

    #[test]
    fn several_hosts_in_a_line_come_in_order() {
        assert_eq!(
            targets("web01.example.com, 10.0.0.2 and root@db: https://a.example.org x.example.de"),
            ["web01.example.com", "10.0.0.2", "root@db", "x.example.de"]
        );
    }

    #[test]
    fn every_hit_is_valid_in_bounds_ordered_and_outside_urls() {
        let samples = [
            "a.example.com https://b.example.com/c.example.com d.example.com",
            "[fe80::1%eth0]:22 root@[::1] user@host-1.example.org.",
            "x@y@z.example.com ..a.example.com.. --b.example.com--",
            "https://user@host.example.com 1.1.1.1:53/udp",
        ];
        for text in samples {
            let chars: Vec<char> = text.chars().collect();
            let urls = links::find_url_ranges(&chars);
            let hits = find_hosts(&chars);
            let mut end = 0;
            for hit in hits {
                assert!(
                    hit.range.start >= end && hit.range.end <= chars.len(),
                    "{text}"
                );
                end = hit.range.end;
                let host = hit.target.rsplit_once('@').map_or(&*hit.target, |(_, h)| h);
                assert!(validate_host(host), "{text}: {}", hit.target);
                assert!(
                    !urls
                        .iter()
                        .any(|url| url.start < hit.range.end && hit.range.start < url.end),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn a_host_is_found_in_the_terminal_where_the_pointer_is() {
        let term = crate::search::tests::term_with(
            3,
            40,
            "ping web01.example.com \x1b[8msecret.example.com\x1b[0m\r\n",
        );
        let (link, target) = host_at(&term, 0, 8).expect("host under the pointer");
        assert_eq!(target, "web01.example.com");
        assert_eq!((link.start, link.end), (Pos::new(0, 5), Pos::new(0, 21)));
        assert!(host_at(&term, 0, 2).is_none(), "over \"ping\"");
        assert!(host_at(&term, 0, 25).is_none(), "hidden text is no host");
        assert!(host_at(&term, 5, 0).is_none());
    }
}
