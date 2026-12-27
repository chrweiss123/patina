// SPDX-License-Identifier: GPL-3.0-or-later
//! Detection of web URLs in terminal text and safe opening via `xdg-open`.
//!
//! Only `http://` and `https://` are detected and opened. The check runs once
//! more before launching, independently of the detection.

use std::ops::Range;
use std::process::{Command, Stdio};

use crate::search::Pos;

/// Longest detected or opened URL in characters.
const MAX_URL_CHARS: usize = 2048;

/// A URL from `start` to `end` (both inclusive). On a soft-wrapped line it may
/// continue over several rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub start: Pos,
    pub end: Pos,
    pub url: String,
}

impl Link {
    /// Does the link cover this cell?
    pub fn contains(&self, at: Pos) -> bool {
        self.start <= at && at <= self.end
    }

    /// The rows the link covers, as (line, first column, last column), in a grid
    /// `columns` wide.
    pub fn rows(&self, columns: usize) -> impl Iterator<Item = (i32, usize, usize)> + '_ {
        (self.start.line..=self.end.line).map(move |line| {
            let first = if line == self.start.line {
                self.start.col
            } else {
                0
            };
            let last = if line == self.end.line {
                self.end.col
            } else {
                columns.saturating_sub(1)
            };
            (line, first, last)
        })
    }
}

/// Length of the scheme ("http://" or "https://") at position `at`, case-insensitive.
fn scheme_len(chars: &[char], at: usize) -> Option<usize> {
    let starts = |prefix: &str| {
        let len = prefix.chars().count();
        chars.len() >= at + len
            && chars[at..at + len]
                .iter()
                .zip(prefix.chars())
                .all(|(c, p)| c.to_ascii_lowercase() == p)
    };
    if starts("https://") {
        Some(8)
    } else if starts("http://") {
        Some(7)
    } else {
        None
    }
}

/// Characters that end a URL: besides the ASCII ones also typographic double
/// quotes and guillemets, and the CJK comma and full stop (CJK text has no spaces).
fn ends_url(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(
            c,
            '<' | '>' | '"' | '`' | '\\' | '\u{201c}'
                ..='\u{201f}' // “ ” „ ‟
                | '\u{ab}' | '\u{bb}' | '\u{2039}' | '\u{203a}' // « » ‹ ›
                | '\u{3001}' | '\u{3002}' | '\u{ff0c}' // 、 。 ，
        )
}

/// Punctuation that is cut off at the end of a URL (ASCII, typographic quotes,
/// full-width CJK punctuation).
fn is_trailing_punctuation(c: char) -> bool {
    matches!(
        c,
        '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '\u{2018}'
            ..='\u{201f}' // ‘ ’ ‚ ‛ “ ” „ ‟
            | '\u{ab}' | '\u{bb}' | '\u{2039}' | '\u{203a}' // « » ‹ ›
            | '\u{2026}' // …
            | '\u{3001}' | '\u{3002}' // 、 。
            | '\u{ff01}' | '\u{ff0c}' | '\u{ff0e}' | '\u{ff1a}' | '\u{ff1b}' | '\u{ff1f}' // ！ ， ． ： ； ？
    )
}

/// The opening bracket that belongs to a closing one.
fn opening_bracket(close: char) -> Option<char> {
    Some(match close {
        ')' => '(',
        ']' => '[',
        '}' => '{',
        '\u{ff09}' => '\u{ff08}', // （ ）
        '\u{3011}' => '\u{3010}', // 【 】
        '\u{300d}' => '\u{300c}', // 「 」
        '\u{300f}' => '\u{300e}', // 『 』
        '\u{3009}' => '\u{3008}', // 〈 〉
        '\u{300b}' => '\u{300a}', // 《 》
        '\u{3015}' => '\u{3014}', // 〔 〕
        _ => return None,
    })
}

/// Trims trailing punctuation and unbalanced closing brackets.
fn trim_end(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start {
        let last = chars[end - 1];
        if is_trailing_punctuation(last) {
            end -= 1;
            continue;
        }
        let Some(open) = opening_bracket(last) else {
            break;
        };
        let count = |x: char| chars[start..end].iter().filter(|&&c| c == x).count();
        if count(last) > count(open) {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

/// Is `c` a character of a script written without spaces between words (CJK ideographs, kana,
/// Hangul, full-width forms)? A URL may follow such a character directly.
fn is_spaceless_script(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11ff}'
        | '\u{2e80}'..='\u{9fff}'
        | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}')
}

/// Does `c` glue to a scheme after it, so that the scheme is part of a longer word
/// (`xhttps://` is not a URL)? Letters and digits do, except those of scripts without spaces.
fn glues_to_scheme(c: char) -> bool {
    (c.is_alphanumeric() || c == '_') && !is_spaceless_script(c)
}

/// Character ranges of all URLs in `chars`.
pub fn find_url_ranges(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let preceded_by_word = i > 0 && glues_to_scheme(chars[i - 1]);
        let Some(scheme) = scheme_len(chars, i).filter(|_| !preceded_by_word) else {
            i += 1;
            continue;
        };
        let body = i + scheme;
        let mut end = body;
        while end < chars.len()
            && end - i < MAX_URL_CHARS
            && !ends_url(chars[end])
            && !crate::cleantext::is_invisible_format(chars[end])
        {
            end += 1;
        }
        let end = trim_end(chars, i, end);
        // The host name must start with a letter, a digit or "[" (IPv6).
        if end > body && (chars[body].is_alphanumeric() || chars[body] == '[') {
            found.push(i..end);
            i = end;
        } else {
            i += scheme;
        }
    }
    found
}

/// The URL that covers column `col` in row `line` (grid coordinate). Rows of a
/// soft-wrapped line are joined, so a URL can be hit on any of its rows (the program asks
/// `hostlinks::link_or_host_at`, which finds hosts as well).
#[cfg(any(test, fuzzing))]
pub fn link_at<T>(term: &alacritty_terminal::term::Term<T>, line: i32, col: usize) -> Option<Link> {
    crate::hostlinks::link_or_host_at(term, line, col, false).map(|(link, _)| link)
}

/// Why a URL is refused (see [`validate_link`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Empty,
    TooLong,
    /// Control, whitespace or invisible direction characters.
    Characters,
    /// Not `http` or `https`, or no `://`.
    Scheme,
    /// No usable host name.
    Host,
}

/// A URL that passed [`validate_link`]: only http/https with a host name, without
/// control characters or whitespace, of limited length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SafeUrl<'a>(&'a str);

impl<'a> SafeUrl<'a> {
    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

/// The one check every link goes through, whether it was found in the text or sent
/// by a program (OSC 8): http/https only, with a valid host name
/// ([`crate::urlhost::valid_host`]) and port, user information without the characters
/// [`for_opener`] would have to escape, without control characters, whitespace or
/// direction characters, of limited length.
pub fn validate_link(url: &str) -> Result<SafeUrl<'_>, Reject> {
    check_link(url, MAX_URL_CHARS)
}

/// The same check for a link as [`for_opener`] hands it on: its escapes make it up to three
/// times as long, so only the limit differs (the length counts for the link as received).
pub fn validate_escaped(url: &str) -> Result<SafeUrl<'_>, Reject> {
    check_link(url, MAX_URL_CHARS * ESCAPE_GROWTH)
}

/// How much longer [`for_opener`] can make a valid link: each escaped character becomes
/// `%XX` (a valid link has no white space, the only characters escaped as more bytes).
const ESCAPE_GROWTH: usize = 3;

fn check_link(url: &str, max_chars: usize) -> Result<SafeUrl<'_>, Reject> {
    if url.is_empty() {
        return Err(Reject::Empty);
    }
    if url.chars().count() > max_chars {
        return Err(Reject::TooLong);
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || crate::cleantext::is_invisible_format(c))
    {
        return Err(Reject::Characters);
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(Reject::Scheme);
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(Reject::Scheme);
    }
    let parts = crate::urlhost::split(url);
    if !rest
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '[')
        || crate::urlhost::host_of(url).is_none()
        || !crate::urlhost::valid_host(parts.host)
        || !crate::urlhost::valid_port(parts.port)
        || parts.userinfo.chars().any(is_shell_special)
    {
        return Err(Reject::Host);
    }
    Ok(SafeUrl(url))
}

/// May this URL be opened? (See [`validate_link`].)
#[cfg(test)]
pub fn is_openable(url: &str) -> bool {
    validate_link(url).is_ok()
}

/// The command to open it. The URL is a single argument without a shell; because
/// it starts with "http", it cannot be read as an option.
fn command(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url).stdin(Stdio::null()).stdout(Stdio::null());
    command
}

/// Characters a shell reads something into, or that RFC 3986 does not allow in a URL.
fn is_shell_special(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '$' | '`' | '<' | '>' | '\\' | '^' | '{' | '|' | '}'
    )
}

/// The URL as it is handed to the opener: in its path, query and fragment the
/// [`is_shell_special`] characters and white space are percent-encoded, so nothing on the
/// way to the browser (`xdg-open`, a `$BROWSER` command line) can make more of it than an
/// address. The authority (user information, host, port) is never changed; a valid link
/// has none of these characters there. The URL stays the same address: browsers and
/// servers decode these escapes, and a backslash before the query or fragment is a `/` in
/// http(s) URLs (WHATWG), so it is written as one there.
pub fn for_opener(url: &str) -> String {
    let parts = crate::urlhost::split(url);
    let authority_end = url.len() - parts.tail.len();
    let mut out = String::with_capacity(url.len());
    out.push_str(&url[..authority_end]);
    let mut in_query = false;
    for c in parts.tail.chars() {
        in_query |= matches!(c, '?' | '#');
        match c {
            '\\' if !in_query => out.push('/'),
            c if is_shell_special(c) => {
                out.push_str(&format!("%{:02X}", c as u32));
            }
            c if c.is_whitespace() || c.is_control() => {
                let mut bytes = [0; 4];
                for byte in c.encode_utf8(&mut bytes).bytes() {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Opens the URL in the default browser; the process keeps running detached.
pub fn open(url: &str) -> Result<(), String> {
    let url = validate_link(url)
        .map_err(|_| "URL rejected (only http and https)".to_owned())?
        .as_str();
    let escaped = for_opener(url);
    validate_escaped(&escaped).map_err(|_| "URL rejected after escaping".to_owned())?;
    let mut child = command(&escaped)
        .spawn()
        .map_err(|err| format!("could not start xdg-open: {err}"))?;
    // The thread reaps the finished process (no zombie).
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::term_with;

    fn urls(line: &str) -> Vec<String> {
        let chars: Vec<char> = line.chars().collect();
        find_url_ranges(&chars)
            .into_iter()
            .map(|r| chars[r].iter().collect())
            .collect()
    }

    #[test]
    fn finds_plain_urls() {
        assert_eq!(
            urls("see https://example.org/path?a=1&b=2#x ok"),
            ["https://example.org/path?a=1&b=2#x"]
        );
        assert_eq!(urls("http://localhost:8080/"), ["http://localhost:8080/"]);
        assert_eq!(
            urls("a http://a.de b https://b.de"),
            ["http://a.de", "https://b.de"]
        );
        assert_eq!(urls("HTTPS://Example.ORG"), ["HTTPS://Example.ORG"]);
        assert_eq!(urls("http://[::1]:80/"), ["http://[::1]:80/"]);
    }

    #[test]
    fn trims_trailing_punctuation() {
        assert_eq!(urls("See https://example.org."), ["https://example.org"]);
        assert_eq!(urls("https://example.org, and"), ["https://example.org"]);
        assert_eq!(urls("(https://example.org/a)"), ["https://example.org/a"]);
        assert_eq!(urls("\"https://example.org\""), ["https://example.org"]);
        assert_eq!(urls("'https://example.org';"), ["https://example.org"]);
        assert_eq!(urls("https://example.org/x?!"), ["https://example.org/x"]);
        assert_eq!(urls("<https://example.org>"), ["https://example.org"]);
    }

    #[test]
    fn keeps_balanced_parentheses() {
        assert_eq!(
            urls("https://en.wikipedia.org/wiki/Rust_(programming_language)"),
            ["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
        );
        assert_eq!(
            urls("(https://en.wikipedia.org/wiki/Rust_(language))."),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert_eq!(urls("https://example.org/a]"), ["https://example.org/a"]);
        assert_eq!(urls("https://example.org/[a]"), ["https://example.org/[a]"]);
    }

    #[test]
    fn ignores_non_http_and_incomplete() {
        assert!(urls("javascript:alert(1)").is_empty());
        assert!(urls("file:///etc/passwd ftp://x.de").is_empty());
        assert!(urls("http:// empty").is_empty());
        assert!(urls("https://.").is_empty());
        assert!(urls("xhttps://example.org").is_empty());
        assert!(urls("_https://example.org").is_empty());
        assert!(urls("9https://example.org").is_empty());
        assert!(urls("\u{e4}https://example.org").is_empty());
        assert!(urls("http:/example.org").is_empty());
    }

    #[test]
    fn a_url_right_after_text_without_spaces_is_found() {
        // Chinese, Japanese (kana), Korean and a full-width colon directly before the scheme.
        for before in [
            "\u{8bbf}\u{95ee}",
            "\u{30da}\u{30fc}\u{30b8}",
            "\u{c0ac}\u{c774}\u{d2b8}",
            "\u{ff1a}",
        ] {
            assert_eq!(
                urls(&format!("{before}https://example.org/a")),
                ["https://example.org/a"],
                "{before}"
            );
        }
    }

    #[test]
    fn url_length_is_limited() {
        let long = format!("https://example.org/{}", "a".repeat(5000));
        let found = urls(&long);
        assert_eq!(found.len(), 1);
        assert!(found[0].chars().count() <= MAX_URL_CHARS);
        assert!(is_openable(&found[0]));
        assert!(!is_openable(&long));
    }

    #[test]
    fn only_http_and_https_are_openable() {
        assert!(is_openable("http://example.org"));
        assert!(is_openable("https://example.org/a?b=c"));
        assert!(is_openable("HTTPS://example.org"));
        assert!(!is_openable(""));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("JavaScript://example.org/%0aalert(1)"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(!is_openable("ftp://example.org"));
        assert!(!is_openable("data:text/html,x"));
        assert!(!is_openable("example.org"));
        assert!(!is_openable("http://"));
        assert!(!is_openable("https:// example.org"));
        assert!(!is_openable("-oExample"));
        assert!(!is_openable("https://exa mple.org"));
    }

    #[test]
    fn control_characters_are_rejected() {
        assert!(!is_openable("https://example.org/\u{7}"));
        assert!(!is_openable("https://example.org/\n"));
        assert!(!is_openable("https://example.org/\x1b[31m"));
        assert!(!is_openable("https://example.org/\u{0}"));
        assert!(!is_openable("https://example.org/\u{9b}"));
        assert!(!is_openable("https://example.org/\u{202e}evil"));
        assert!(!is_openable("https://example.org/a\tb"));
    }

    #[test]
    fn open_refuses_unsafe_urls_without_starting_anything() {
        assert!(open("javascript:alert(1)").is_err());
        assert!(open("file:///etc/passwd").is_err());
        assert!(open("https://example.org/\n--help").is_err());
    }

    #[test]
    fn characters_with_a_meaning_to_a_shell_are_escaped_for_the_opener() {
        assert_eq!(
            for_opener("https://example.org/a'b$c`d\"e<f>g^h{i|j}k?q='x'&y=$z#f`g"),
            "https://example.org/a%27b%24c%60d%22e%3Cf%3Eg%5Eh%7Bi%7Cj%7Dk?q=%27x%27&y=%24z#f%60g"
        );
        // Nothing else changes: reserved characters, escapes, IPv6 hosts, other scripts.
        for same in [
            "https://example.org/a;b,c!d*e(f)g+h=i&j@k:l/m?n=o&p#q",
            "https://[::1]:8080/%20x?y=%41",
            "https://bücher.de/größe",
        ] {
            assert_eq!(for_opener(same), same);
        }
        // A backslash is a slash before the query (as the browser reads it), so the host
        // stays the one the link guard saw; in the query it is an escape.
        assert_eq!(
            for_opener("https://good.com\\@evil.com/?a\\b"),
            "https://good.com/@evil.com/?a%5Cb"
        );
        assert_eq!(
            crate::urlhost::split(&for_opener("https://good.com\\@evil.com/")).host,
            crate::urlhost::split("https://good.com\\@evil.com/").host
        );
        // Every link that passes the check stays one that passes it.
        for url in ["https://a.example/x'y", "http://a.example/$HOME"] {
            assert!(validate_link(&for_opener(url)).is_ok(), "{url}");
        }
    }

    /// Inputs the fuzzer found (`fuzz/regressions/`): hosts with characters that are not
    /// part of a host name used to pass the check, and escaping them changed the host.
    #[test]
    fn hosts_with_characters_outside_a_host_name_are_refused() {
        let bad = [
            "http://a}p-le%.h",
            "https://ex'\u{fffd}\u{fffd}%\u{fffd};Co\u{fffd}ex'ample.org/a",
            "https://ex'ample.org/",
            "https://a;b.example/",
            "https://a$b.example/",
            "https://a%zz.example/",
            "https://a%2541.example/",
            "https://example.org:80x/",
            "https://[::1]x/",
            "https://[g::1]/",
            "https://u$(id)@example.org/",
        ];
        for url in bad {
            assert!(validate_link(url).is_err(), "{url}");
        }
        for good in [
            "https://exa_mple.org/",
            "https://a%D0%B0pple.com/",
            "https://bücher.de/",
            "https://[2001:db8::1]:8443/",
            "https://user:pw@example.org:8080/x'y",
        ] {
            assert!(validate_link(good).is_ok(), "{good}");
        }
    }

    /// What the fuzzer checks: an escaped valid link is still valid and has the same
    /// authority, character for character.
    #[test]
    fn escaping_never_changes_the_authority() {
        for url in [
            "https://user:pw@example.org:8080/a'b?c=$d#e`f",
            "https://a%D0%B0pple.com/{x}",
            "https://[::1]:80/|",
            "http://a}p-le%.h",
            "https://good.com\\@evil.com/",
        ] {
            let escaped = for_opener(url);
            let (before, after) = (crate::urlhost::split(url), crate::urlhost::split(&escaped));
            assert_eq!(
                (before.prefix, before.userinfo, before.host, before.port),
                (after.prefix, after.userinfo, after.host, after.port),
                "{url}"
            );
            if validate_link(url).is_ok() {
                assert!(validate_escaped(&escaped).is_ok(), "{url} -> {escaped}");
            }
        }
    }

    /// Found by the fuzzer: escaping made a valid link near the length limit longer than
    /// the limit. The limit counts for the link as received; its escaped form is still
    /// accepted for the opener, and only links too long already as received are refused.
    #[test]
    fn a_link_near_the_limit_stays_openable_after_escaping() {
        let prefix = "https://example.org/";
        let url = format!("{prefix}{}", "'".repeat(MAX_URL_CHARS - prefix.len()));
        assert!(validate_link(&url).is_ok());
        let escaped = for_opener(&url);
        assert!(escaped.chars().count() > MAX_URL_CHARS);
        assert!(
            validate_link(&escaped).is_err(),
            "too long as a link of its own"
        );
        assert!(validate_escaped(&escaped).is_ok());
        assert_eq!(
            crate::urlhost::split(&escaped).host,
            crate::urlhost::split(&url).host
        );
        let too_long = format!("{url}'");
        assert_eq!(validate_link(&too_long), Err(Reject::TooLong));
        assert_eq!(
            validate_escaped(&"a".repeat(MAX_URL_CHARS * ESCAPE_GROWTH + 1)),
            Err(Reject::TooLong)
        );
    }

    #[test]
    fn url_is_a_single_argument() {
        let url = "https://example.org/a b;rm -rf ~&x=$(id)";
        let command = command(url);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [std::ffi::OsStr::new(url)]);
        assert_eq!(command.get_program(), "xdg-open");
    }

    #[test]
    fn finds_link_in_terminal_row() {
        let term = term_with(3, 60, "x \u{65e5} https://example.org/a. done\r\n");
        // The wide character occupies two columns: x, space, 日 (2), space → start at column 5.
        let link = link_at(&term, 0, 5).expect("URL at column 5");
        assert_eq!(link.url, "https://example.org/a");
        assert_eq!((link.start, link.end), (Pos::new(0, 5), Pos::new(0, 25)));
        assert!(link_at(&term, 0, 25).is_some());
        assert!(link_at(&term, 0, 26).is_none());
        assert!(link_at(&term, 0, 4).is_none());
        assert!(link_at(&term, 1, 5).is_none());
        assert!(link_at(&term, 99, 5).is_none());
    }

    /// What opens is what is seen: hidden cells (SGR 8) end a URL like a space.
    #[test]
    fn hidden_cells_are_not_part_of_a_url() {
        let term = term_with(
            3,
            80,
            "\x1b[8mhttps://evil.example/#\x1b[28mhttps://paypal.com/\r\n",
        );
        let at = "https://evil.example/#".len();
        let link = link_at(&term, 0, at).expect("the visible URL");
        assert_eq!(link.url, "https://paypal.com/");
        assert!(link_at(&term, 0, 0).is_none(), "the hidden one is no link");
        let term = term_with(3, 80, "https://paypal.com\x1b[8m@evil.example/\x1b[0m\r\n");
        assert_eq!(link_at(&term, 0, 0).unwrap().url, "https://paypal.com");
        // So do cells drawn in their own background colour.
        let term = term_with(
            3,
            80,
            "https://paypal.com\x1b[30;40m.evil.example/\x1b[0m\r\n",
        );
        assert_eq!(link_at(&term, 0, 0).unwrap().url, "https://paypal.com");
        let term = term_with(
            3,
            80,
            "https://paypal.com\x1b[38;2;252;251;255;48;2;255;255;255m.evil.example/\x1b[0m\r\n",
        );
        assert_eq!(link_at(&term, 0, 0).unwrap().url, "https://paypal.com");
        // A dim cell or another colour shows.
        let term = term_with(
            3,
            80,
            "https://paypal.com\x1b[2;30;40m.x.example/\x1b[0m\r\n",
        );
        assert_eq!(
            link_at(&term, 0, 0).unwrap().url,
            "https://paypal.com.x.example/"
        );
    }

    #[test]
    fn trims_non_ascii_quotes_and_punctuation() {
        assert_eq!(
            urls("Siehe \u{201e}https://example.org\u{201c}."),
            ["https://example.org"]
        );
        assert_eq!(
            urls("\u{201c}https://example.org/a\u{201d}"),
            ["https://example.org/a"]
        );
        assert_eq!(
            urls("\u{bb}https://example.org\u{ab}"),
            ["https://example.org"]
        );
        assert_eq!(
            urls("\u{2039}https://example.org\u{203a}"),
            ["https://example.org"]
        );
        assert_eq!(
            urls("\u{2018}https://example.org/x\u{2019}"),
            ["https://example.org/x"]
        );
        assert_eq!(
            urls("https://example.org/x\u{2026}"),
            ["https://example.org/x"]
        );
        for end in [
            '\u{3002}', '\u{3001}', '\u{ff0c}', '\u{ff1a}', '\u{ff1b}', '\u{ff01}', '\u{ff1f}',
        ] {
            assert_eq!(
                urls(&format!("https://example.org/a{end}")),
                ["https://example.org/a"],
                "{end}"
            );
        }
        // CJK text without spaces after the URL.
        assert_eq!(
            urls("\u{8bbf}\u{95ee} https://example.org\u{ff0c}\u{7136}\u{540e}"),
            ["https://example.org"]
        );
        assert_eq!(
            urls("https://example.org/a\u{3002}\u{7136}"),
            ["https://example.org/a"]
        );
        // An apostrophe inside the path stays.
        assert_eq!(
            urls("https://example.org/don\u{2019}t"),
            ["https://example.org/don\u{2019}t"]
        );
    }

    #[test]
    fn cjk_brackets_are_balanced_like_ascii_ones() {
        let pairs = [
            ("\u{ff08}", "\u{ff09}"),
            ("\u{3010}", "\u{3011}"),
            ("\u{300c}", "\u{300d}"),
            ("\u{300e}", "\u{300f}"),
        ];
        for (open, close) in pairs {
            assert_eq!(
                urls(&format!("{open}https://example.org/a{close}")),
                ["https://example.org/a"],
                "{open}{close}"
            );
            let inner = format!("https://example.org/a{open}b{close}");
            assert_eq!(
                urls(&format!("{open}{inner}{close}")),
                std::slice::from_ref(&inner),
                "{open}{close}"
            );
            assert_eq!(urls(&inner), std::slice::from_ref(&inner));
        }
    }

    #[test]
    fn finds_links_over_soft_wrapped_rows() {
        // 20 columns: the URL fills row 0 from column 4 and continues on rows 1 and 2.
        let url = "https://example.org/abcdefghijklmnopqrst";
        let term = term_with(5, 20, &format!("see {url} end\r\n"));
        let expected = Link {
            start: Pos::new(0, 4),
            end: Pos::new(2, 3),
            url: url.to_owned(),
        };
        for (line, col) in [(0, 4), (0, 19), (1, 0), (1, 19), (2, 0), (2, 3)] {
            assert_eq!(
                link_at(&term, line, col).as_ref(),
                Some(&expected),
                "({line}, {col})"
            );
        }
        for (line, col) in [(0, 3), (2, 4), (2, 5), (3, 0)] {
            assert!(link_at(&term, line, col).is_none(), "({line}, {col})");
        }
        assert!(is_openable(&expected.url));
        assert_eq!(
            expected.rows(20).collect::<Vec<_>>(),
            [(0, 4, 19), (1, 0, 19), (2, 0, 3)]
        );
    }

    #[test]
    fn wrapped_link_with_wide_characters() {
        // 13 columns: "http://a.b/x" takes columns 0-11; the wide character does not fit
        // in column 12 and moves to the next row, a spacer stays behind.
        let term = term_with(5, 13, "http://a.b/x\u{65e5}z q\r\n");
        let link = link_at(&term, 1, 1).expect("link on the second row");
        assert_eq!(link.url, "http://a.b/x\u{65e5}z");
        assert_eq!((link.start, link.end), (Pos::new(0, 0), Pos::new(1, 2)));
        assert!(
            link_at(&term, 0, 12).is_some(),
            "the spacer lies inside the link"
        );
        assert!(link_at(&term, 1, 0).is_some());
        assert!(link_at(&term, 1, 3).is_none());
    }

    #[test]
    fn single_row_link_rows() {
        let link = Link {
            start: Pos::new(-3, 2),
            end: Pos::new(-3, 9),
            url: String::new(),
        };
        assert_eq!(link.rows(80).collect::<Vec<_>>(), [(-3, 2, 9)]);
    }
}
