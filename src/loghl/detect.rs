// SPDX-License-Identifier: GPL-3.0-or-later
//! The detectors of log highlighting: IP addresses (v4 and v6), hashes (MD5, SHA-1,
//! SHA-256), URLs, timestamps and a few error words, found in one row of text.
//!
//! Pure functions over characters, nothing about the terminal: a row is handed in as one
//! `char` per cell (see `loghl::row_chars`), and what comes back are character ranges,
//! `end` exclusive. Other features can use them as they are (the presentation mode masks
//! addresses with [`find_ips`]).
//!
//! Every detector wants whole words: a match never starts or ends inside a longer run of
//! letters and digits, so a hash is never cut out of a longer hex run and `1.2.3.4` is not
//! found in `v1.2.3.4` or `1.2.3.4.5`. The detectors are a hint for the eye, not a parser:
//! a version number with four parts looks like an address and is coloured as one.

use std::ops::Range;

/// What a detector found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Url,
    Timestamp,
    Ip,
    Hash,
    Error,
}

/// One match: where it is (character indices, `end` exclusive) and what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// The error words, lower case; a word matches in any case (`ERROR`, `Failed`). Kept short on
/// purpose: each one more colours more ordinary text.
pub const ERROR_WORDS: &[&str] = &[
    "error", "errors", "err", "fail", "failed", "failure", "fatal", "critical", "crit", "denied",
    "refused", "panic", "emerg", "segfault",
];

/// A character that makes a word longer (a match must not touch one on either side).
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether nothing of a word stands right before `start`.
fn starts_word(chars: &[char], start: usize) -> bool {
    start == 0 || !is_word(chars[start - 1])
}

/// Whether nothing of a word stands right at `end`.
fn ends_word(chars: &[char], end: usize) -> bool {
    chars.get(end).is_none_or(|c| !is_word(*c))
}

/// A detector: the ranges of its matches in a row.
type Detector = fn(&[char]) -> Vec<Range<usize>>;

/// All matches of a row, ordered and without overlaps. Where two would overlap the stronger
/// kind wins, in this order: a URL (it holds addresses and hashes of its own), a timestamp,
/// an IPv6 and an IPv4 address, a hash, an error word.
pub fn find(chars: &[char]) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    let detectors: [(Kind, Detector); 6] = [
        (Kind::Url, crate::links::find_url_ranges),
        (Kind::Timestamp, find_timestamps),
        (Kind::Ip, find_ipv6),
        (Kind::Ip, find_ipv4),
        (Kind::Hash, find_hashes),
        (Kind::Error, find_error_words),
    ];
    for (kind, detect) in detectors {
        for range in detect(chars) {
            let overlaps = found
                .iter()
                .any(|f| f.range.start < range.end && range.start < f.range.end);
            if !overlaps {
                found.push(Found { range, kind });
            }
        }
    }
    found.sort_by_key(|f| f.range.start);
    found
}

/// The IPv4 and IPv6 addresses of a row, ordered.
#[allow(
    dead_code,
    reason = "public API for other features (the presentation mode's masking)"
)]
pub fn find_ips(chars: &[char]) -> Vec<Range<usize>> {
    let mut ips = find_ipv4(chars);
    ips.extend(find_ipv6(chars));
    ips.sort_by_key(|range| range.start);
    ips
}

/// Exactly `count` ASCII digits at `at`, as a number.
fn digits(chars: &[char], at: usize, count: usize) -> Option<u32> {
    let part = chars.get(at..at + count)?;
    part.iter()
        .try_fold(0, |value, c| Some(value * 10 + c.to_digit(10)?))
        .filter(|_| part.iter().all(char::is_ascii_digit))
}

/// IPv4 addresses: four decimal parts of at most three digits, each at most 255. Not part of
/// a longer dotted number (`1.2.3.4.5`) or word; a dot after the address ends a sentence.
pub fn find_ipv4(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let fresh =
            chars[i].is_ascii_digit() && starts_word(chars, i) && (i == 0 || chars[i - 1] != '.');
        match fresh.then(|| ipv4_at(chars, i)).flatten() {
            Some(end) => {
                found.push(i..end);
                i = end;
            }
            None => i += 1,
        }
    }
    found
}

/// The end of an IPv4 address starting at `start`.
fn ipv4_at(chars: &[char], start: usize) -> Option<usize> {
    let mut at = start;
    for part in 0..4 {
        if part > 0 {
            (chars.get(at) == Some(&'.')).then_some(())?;
            at += 1;
        }
        let len = chars[at..]
            .iter()
            .take(4)
            .take_while(|c| c.is_ascii_digit())
            .count();
        if !(1..=3).contains(&len) || digits(chars, at, len)? > 255 {
            return None;
        }
        at += len;
    }
    let dotted_on =
        chars.get(at) == Some(&'.') && chars.get(at + 1).is_some_and(char::is_ascii_digit);
    (ends_word(chars, at) && !dotted_on).then_some(at)
}

/// A character of the text form of an IPv6 address (with an IPv4 part at the end).
fn is_v6_char(c: char) -> bool {
    c.is_ascii_hexdigit() || c == ':' || c == '.'
}

/// IPv6 addresses, as the standard library reads them (`::1`, `fe80::1`,
/// `2001:db8::ffff:1.2.3.4`), in whole words. A run needs two colons and a digit, so times
/// (`10:20:30`), MAC addresses and `Type::Name` paths of source code are not addresses.
pub fn find_ipv6(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_v6_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_v6_char(chars[i]) {
            i += 1;
        }
        let run = &chars[start..i];
        if run.len() > 45
            || run.iter().filter(|c| **c == ':').count() < 2
            || !run.iter().any(char::is_ascii_digit)
            || !starts_word(chars, start)
            || !ends_word(chars, i)
        {
            continue;
        }
        // A colon or dot right after an address belongs to the sentence (`at fe80::1:`).
        let mut end = i;
        let parses = |end: usize| {
            chars[start..end]
                .iter()
                .collect::<String>()
                .parse::<std::net::Ipv6Addr>()
                .is_ok()
        };
        if !parses(end) && matches!(chars[end - 1], ':' | '.') {
            end -= 1;
        }
        if parses(end) {
            found.push(start..end);
        }
    }
    found
}

/// Hashes: a whole word of exactly 32 (MD5), 40 (SHA-1) or 64 (SHA-256) hex digits. A longer
/// or shorter hex run is none, and neither is a part of one.
pub fn find_hashes(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_hexdigit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_hexdigit() {
            i += 1;
        }
        if matches!(i - start, 32 | 40 | 64) && starts_word(chars, start) && ends_word(chars, i) {
            found.push(start..i);
        }
    }
    found
}

/// The error words of [`ERROR_WORDS`], as whole words in any case.
pub fn find_error_words(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_word(chars[i]) {
            i += 1;
        }
        let word = &chars[start..i];
        let hit = ERROR_WORDS.iter().any(|known| {
            known.len() == word.len()
                && known
                    .chars()
                    .zip(word)
                    .all(|(k, c)| c.to_ascii_lowercase() == k)
        });
        if hit {
            found.push(start..i);
        }
    }
    found
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A month abbreviation at `at` (`Jan`).
fn month(chars: &[char], at: usize) -> bool {
    chars
        .get(at..at + 3)
        .is_some_and(|part| MONTHS.iter().any(|m| m.chars().eq(part.iter().copied())))
}

/// `hh:mm:ss` at `at` (hours up to 23, minutes up to 59, seconds up to 60), with an optional
/// fraction (`.123` or `,123`); `seconds: false` also takes `hh:mm`. The end, if one.
fn time_at(chars: &[char], at: usize, seconds: bool) -> Option<usize> {
    let hour = digits(chars, at, 2)?;
    let minute = digits(chars, at + 3, 2)?;
    if hour > 23 || minute > 59 || chars.get(at + 2) != Some(&':') {
        return None;
    }
    let mut end = at + 5;
    match (chars.get(end), digits(chars, end + 1, 2)) {
        (Some(':'), Some(second)) if second <= 60 => end += 3,
        _ if seconds => return None,
        _ => return Some(end),
    }
    if matches!(chars.get(end), Some('.' | ',')) {
        let fraction = chars[end + 1..]
            .iter()
            .take(10)
            .take_while(|c| c.is_ascii_digit())
            .count();
        if (1..=9).contains(&fraction) {
            end += 1 + fraction;
        }
    }
    Some(end)
}

/// A time zone at `at`: `Z`, `+hh`, `+hhmm` or `+hh:mm` (also `-`). The end, if one.
fn zone_at(chars: &[char], at: usize) -> Option<usize> {
    match chars.get(at)? {
        'Z' => Some(at + 1),
        '+' | '-' => {
            digits(chars, at + 1, 2).filter(|hours| *hours <= 14)?;
            let colon = usize::from(chars.get(at + 3) == Some(&':'));
            Some(match digits(chars, at + 3 + colon, 2) {
                Some(minutes) if minutes <= 59 => at + 5 + colon,
                _ => at + 3,
            })
        }
        _ => None,
    }
}

/// `yyyy-mm-dd`, optionally with a time after `T` or a space and a zone. The end, if one.
fn iso_at(chars: &[char], at: usize) -> Option<usize> {
    digits(chars, at, 4)?;
    let month = digits(chars, at + 5, 2)?;
    let day = digits(chars, at + 8, 2)?;
    if chars.get(at + 4) != Some(&'-')
        || chars.get(at + 7) != Some(&'-')
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return None;
    }
    let date = at + 10;
    let Some(time) = matches!(chars.get(date), Some('T' | ' '))
        .then(|| time_at(chars, date + 1, false))
        .flatten()
    else {
        return Some(date);
    };
    // `ls --full-time`, `stat` and git put a space before the zone; there only one with minutes
    // counts (`+10 points` is no zone).
    let zone = match chars.get(time) {
        Some(' ') => zone_at(chars, time + 1).filter(|end| {
            *end >= time + 6 && ends_word(chars, *end) && chars.get(*end) != Some(&':')
        }),
        _ => zone_at(chars, time),
    };
    Some(zone.unwrap_or(time))
}

/// The syslog form `Jan  5 10:20:30` (one or two spaces before a one-digit day).
fn syslog_at(chars: &[char], at: usize) -> Option<usize> {
    if !month(chars, at) || chars.get(at + 3) != Some(&' ') {
        return None;
    }
    let mut day = at + 4;
    if chars.get(day) == Some(&' ') {
        day += 1;
    }
    let len = if digits(chars, day, 2).is_some() {
        2
    } else {
        1
    };
    let value = digits(chars, day, len)?;
    if !(1..=31).contains(&value) || chars.get(day + len) != Some(&' ') {
        return None;
    }
    time_at(chars, day + len + 1, true)
}

/// The web server form `10/Oct/2024:13:55:36 +0200` (common log format).
fn clf_at(chars: &[char], at: usize) -> Option<usize> {
    let day = digits(chars, at, 2)?;
    if !(1..=31).contains(&day)
        || chars.get(at + 2) != Some(&'/')
        || !month(chars, at + 3)
        || chars.get(at + 6) != Some(&'/')
        || chars.get(at + 11) != Some(&':')
    {
        return None;
    }
    digits(chars, at + 7, 4)?;
    let time = time_at(chars, at + 12, true)?;
    Some(match chars.get(time) {
        Some(' ') => zone_at(chars, time + 1).unwrap_or(time),
        _ => time,
    })
}

/// Timestamps: ISO 8601 (`2024-05-01T10:20:30.123Z`, `2024-05-01 10:20:30`, a date alone),
/// syslog (`May  1 10:20:30`), the common log format (`01/May/2024:10:20:30 +0200`) and a
/// time alone (`10:20:30`, `10:20:30.123`), each as a whole word.
pub fn find_timestamps(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let end = starts_word(chars, i)
            .then(|| {
                iso_at(chars, i)
                    .or_else(|| syslog_at(chars, i))
                    .or_else(|| clf_at(chars, i))
                    .or_else(|| {
                        let lone = i == 0 || !matches!(chars[i - 1], ':' | '.');
                        time_at(chars, i, true).filter(|_| lone)
                    })
            })
            .flatten()
            .filter(|end| ends_word(chars, *end) && chars.get(*end) != Some(&':'));
        match end {
            Some(end) => {
                found.push(i..end);
                i = end;
            }
            None => i += 1,
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts `detect` finds in `text`.
    fn texts(text: &str, detect: fn(&[char]) -> Vec<Range<usize>>) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        detect(&chars)
            .into_iter()
            .map(|range| chars[range].iter().collect())
            .collect()
    }

    #[test]
    fn ipv4_addresses_have_four_parts_of_at_most_255() {
        let found = |text| texts(text, find_ipv4);
        assert_eq!(found("from 10.0.0.1 port 22"), ["10.0.0.1"]);
        assert_eq!(
            found("255.255.255.255 0.0.0.0"),
            ["255.255.255.255", "0.0.0.0"]
        );
        assert_eq!(
            found("[192.168.1.20]:443, end at 8.8.8.8."),
            ["192.168.1.20", "8.8.8.8"]
        );
        assert_eq!(found("src=172.16.0.9/24"), ["172.16.0.9"]);
        for none in [
            "256.1.1.1",
            "1.2.3.999",
            "1.2.3",
            "1.2.3.4.5",
            "v1.2.3.4",
            "1.2.3.4a",
            "1234.1.1.1",
            "1..2.3.4",
            "x_1.2.3.4",
        ] {
            assert!(found(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn ipv6_addresses_are_what_the_standard_library_reads() {
        let found = |text| texts(text, find_ipv6);
        assert_eq!(found("from ::1 and fe80::1:"), ["::1", "fe80::1"]);
        assert_eq!(found("[2001:db8::42]:22"), ["2001:db8::42"]);
        assert_eq!(
            found("2001:0db8:0000:0000:0000:ff00:0042:8329"),
            ["2001:0db8:0000:0000:0000:ff00:0042:8329"]
        );
        assert_eq!(found("::ffff:192.0.2.1"), ["::ffff:192.0.2.1"]);
        for none in [
            "10:20:30",
            "aa:bb:cc:dd:ee:ff",
            "std::fmt::Display",
            "Self::C",
            "::",
            "a::b",
            "g2001:db8::1",
            "2001:db8::1x",
            "1:2:3:4:5:6:7:8:9",
        ] {
            assert!(found(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn hashes_are_whole_hex_words_of_the_three_lengths() {
        let md5 = "d41d8cd98f00b204e9800998ecf8427e";
        let sha1 = "da39a3ee5e6b4b0d3255bfef95601890afd80709";
        let sha256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let found = |text: &str| texts(text, find_hashes);
        assert_eq!(found(&format!("md5={md5} sha1:{sha1}")), [md5, sha1]);
        assert_eq!(found(&format!("({sha256})")), [sha256]);
        assert_eq!(found(&md5.to_uppercase()), [md5.to_uppercase()]);
        // Not inside longer hex, nor glued to a word, nor of another length.
        assert!(found(&format!("{md5}0")).is_empty());
        assert!(found(&format!("0{sha1}")).is_empty());
        assert!(found(&format!("{sha256}{sha256}")).is_empty());
        assert!(found(&format!("x{md5}")).is_empty());
        assert!(found(&format!("{md5}g")).is_empty());
        assert!(found(&md5[..31]).is_empty());
    }

    #[test]
    fn error_words_are_whole_words_in_any_case() {
        let found = |text| texts(text, find_error_words);
        assert_eq!(
            found("ERROR: Failed password; permission denied (fatal)"),
            ["ERROR", "Failed", "denied", "fatal"]
        );
        assert!(found("errorlevel failsafe terror no_error").is_empty());
    }

    #[test]
    fn timestamps_in_the_common_forms() {
        let found = |text| texts(text, find_timestamps);
        assert_eq!(found("2024-05-01T10:20:30Z x"), ["2024-05-01T10:20:30Z"]);
        assert_eq!(
            found("2024-05-01T10:20:30.123456+02:00 up"),
            ["2024-05-01T10:20:30.123456+02:00"]
        );
        assert_eq!(
            found("at 2024-05-01 10:20:30,5 ok"),
            ["2024-05-01 10:20:30,5"]
        );
        assert_eq!(found("on 2024-05-01."), ["2024-05-01"]);
        assert_eq!(found("May  1 10:20:30 host sshd"), ["May  1 10:20:30"]);
        assert_eq!(found("Dec 24 23:59:60 x"), ["Dec 24 23:59:60"]);
        assert_eq!(
            found("[01/May/2024:10:20:30 +0200] \"GET /\""),
            ["01/May/2024:10:20:30 +0200"]
        );
        // `ls --full-time`, `stat` and git put a space before a zone with minutes.
        assert_eq!(
            found("me 0 2024-05-01 10:20:30.123456789 +0200 x"),
            ["2024-05-01 10:20:30.123456789 +0200"]
        );
        assert_eq!(
            found("Date: 2024-05-01 10:20:30 -05:00"),
            ["2024-05-01 10:20:30 -05:00"]
        );
        assert_eq!(
            found("2024-05-01 10:20:30 +10 points"),
            ["2024-05-01 10:20:30"]
        );
        assert_eq!(found("10:20:30.123 INFO"), ["10:20:30.123"]);
        for none in [
            "2024-13-01",
            "2024-05-32",
            "12024-05-01",
            "24:00:00",
            "10:60:00",
            "Foo  1 10:20:30x",
            "1:2:3",
            "10:20:30:40",
            "fe80::10:20:30",
        ] {
            assert!(found(none).is_empty(), "{none}");
        }
    }

    #[test]
    fn find_orders_the_kinds_and_never_overlaps() {
        let text = "2024-05-01T10:20:30Z ERROR http://10.0.0.1/x from 10.0.0.2 \
                    d41d8cd98f00b204e9800998ecf8427e ::1";
        let chars: Vec<char> = text.chars().collect();
        let found: Vec<(String, Kind)> = find(&chars)
            .into_iter()
            .map(|f| (chars[f.range].iter().collect(), f.kind))
            .collect();
        let expect = [
            ("2024-05-01T10:20:30Z", Kind::Timestamp),
            ("ERROR", Kind::Error),
            ("http://10.0.0.1/x", Kind::Url),
            ("10.0.0.2", Kind::Ip),
            ("d41d8cd98f00b204e9800998ecf8427e", Kind::Hash),
            ("::1", Kind::Ip),
        ];
        let expect: Vec<(String, Kind)> = expect.iter().map(|(t, k)| ((*t).into(), *k)).collect();
        assert_eq!(found, expect);
        assert_eq!(
            texts("1.2.3.4 and ::1", find_ips),
            ["1.2.3.4", "::1"],
            "the addresses for other features"
        );
    }
}
