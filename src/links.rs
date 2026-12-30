// SPDX-License-Identifier: GPL-3.0-or-later
//! Detection of URLs in terminal text and safe opening via `xdg-open`.
//!
//! `http://`, `https://`, `ftp://`, `file://` and `mailto:` are detected in the text. What
//! may be opened is decided by [`classify`]: web links (http, https, ftp) and `mailto:`
//! open like a web address, `file://` (only in a local pane) and other schemes sent by a
//! program (OSC 8) only after a question, `javascript:`, `data:` and `vbscript:` never.
//! The check runs once more before launching, independently of the detection.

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

/// The schemes found in plain text, longest first where one is the start of another.
const TEXT_SCHEMES: &[&str] = &["https://", "http://", "ftp://", "file://", "mailto:"];

/// The scheme of [`TEXT_SCHEMES`] at position `at` (case-insensitive), as written there.
fn scheme_at(chars: &[char], at: usize) -> Option<&'static str> {
    TEXT_SCHEMES.iter().copied().find(|prefix| {
        let len = prefix.len();
        chars.len() >= at + len
            && chars[at..at + len]
                .iter()
                .zip(prefix.chars())
                .all(|(c, p)| c.to_ascii_lowercase() == p)
    })
}

/// May the part after `scheme` start with `c`? A host starts with a letter, a digit or `[`
/// (IPv6); a `file://` link may also start with its path (`file:///etc`), a `mailto:` link
/// starts with the address.
fn starts_body(scheme: &str, c: char) -> bool {
    match scheme {
        "file://" => c == '/' || c.is_alphanumeric(),
        "mailto:" => c.is_ascii_alphanumeric(),
        _ => c.is_alphanumeric() || c == '[',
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

/// Trims trailing punctuation and unbalanced closing brackets. The brackets are counted once
/// and the counts follow the cut, so a long run of closing brackets costs linear time.
fn trim_end(chars: &[char], start: usize, mut end: usize) -> usize {
    let mut counts: std::collections::HashMap<char, usize> = std::collections::HashMap::new();
    for &c in &chars[start..end] {
        if opening_bracket(c).is_some() || is_opening_bracket(c) {
            *counts.entry(c).or_default() += 1;
        }
    }
    while end > start {
        let last = chars[end - 1];
        if is_trailing_punctuation(last) {
            end -= 1;
            continue;
        }
        let Some(open) = opening_bracket(last) else {
            break;
        };
        let count = |x: char| counts.get(&x).copied().unwrap_or(0);
        if count(last) > count(open) {
            end -= 1;
            if let Some(n) = counts.get_mut(&last) {
                *n -= 1;
            }
        } else {
            break;
        }
    }
    end
}

/// Is `c` the opening bracket of one of [`opening_bracket`]'s pairs?
fn is_opening_bracket(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '\u{ff08}'
            | '\u{3010}'
            | '\u{300c}'
            | '\u{300e}'
            | '\u{3008}'
            | '\u{300a}'
            | '\u{3014}'
    )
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
        let Some(prefix) = scheme_at(chars, i).filter(|_| !preceded_by_word) else {
            i += 1;
            continue;
        };
        let scheme = prefix.len();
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
        // The host name must start with a letter, a digit or "[" (IPv6), see `starts_body`.
        if end > body && starts_body(prefix, chars[body]) && (prefix != "file://" || end > body + 1)
        {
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
    /// Not a scheme that may be opened (see [`classify`]), or no scheme at all.
    Scheme,
    /// No usable host name.
    Host,
}

/// A URL that passed [`validate_link`]: only http/https/ftp with a host name, without
/// control characters or whitespace, of limited length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SafeUrl<'a>(&'a str);

impl<'a> SafeUrl<'a> {
    pub fn as_str(&self) -> &'a str {
        self.0
    }
}

/// The one check every link goes through, whether it was found in the text or sent
/// by a program (OSC 8), for a web link: http, https or ftp, with a valid host name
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
    if !is_web_scheme(scheme) {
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

/// Is this a web link (see [`validate_link`])?
#[cfg(test)]
pub fn is_openable(url: &str) -> bool {
    validate_link(url).is_ok()
}

/// The schemes of web links.
fn is_web_scheme(scheme: &str) -> bool {
    ["http", "https", "ftp"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web))
}

/// Schemes that are never opened, whatever the user answers: they run code or carry a whole
/// document instead of pointing somewhere.
fn is_forbidden_scheme(scheme: &str) -> bool {
    ["javascript", "data", "vbscript"]
        .iter()
        .any(|bad| scheme.eq_ignore_ascii_case(bad))
}

/// What kind of link a target is (see [`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// http, https or ftp that passed [`validate_link`]: opens like a web address.
    Web,
    /// `mailto:` with plain addresses and at most a subject and a body: opens the mail program
    /// (nothing is sent).
    Mail,
    /// `file://` on this computer: asks first, and only in a local pane.
    File,
    /// Another scheme (`ssh:`, `vscode:`, …), only from a program's link: asks first.
    Other,
}

/// The one check for any link target, from the text or from a program (OSC 8). Common to all:
/// not empty, at most [`MAX_URL_CHARS`] characters, no control characters, white space or
/// invisible direction characters, a proper scheme. Then per kind: web links as
/// [`validate_link`]; `mailto:` only addresses (`name@host`, comma-separated) and the
/// parameters `subject` (without line breaks) and `body`, so no header (`cc`, `bcc`, …) can
/// be slipped in; `file://` only with an empty host, `localhost` or this computer's name and an
/// absolute path; other schemes without the characters [`for_opener`] would have to escape.
/// `javascript:`, `data:` and `vbscript:` are always refused.
pub fn classify(url: &str) -> Result<Kind, Reject> {
    if url.is_empty() {
        return Err(Reject::Empty);
    }
    if url.chars().count() > MAX_URL_CHARS {
        return Err(Reject::TooLong);
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || crate::cleantext::is_invisible_format(c))
    {
        return Err(Reject::Characters);
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return Err(Reject::Scheme);
    };
    let proper = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !proper || is_forbidden_scheme(scheme) {
        return Err(Reject::Scheme);
    }
    if is_web_scheme(scheme) {
        return validate_link(url).map(|_| Kind::Web);
    }
    if rest.is_empty() || rest.chars().any(is_shell_special) {
        return Err(Reject::Characters);
    }
    if scheme.eq_ignore_ascii_case("mailto") {
        return check_mail(rest).map(|()| Kind::Mail);
    }
    if scheme.eq_ignore_ascii_case("file") {
        return check_file(rest, crate::snippet_scope::local_hostname()).map(|()| Kind::File);
    }
    if option_like(rest) || (scheme.eq_ignore_ascii_case("ssh") && !ssh_port_ok(rest)) {
        return Err(Reject::Host);
    }
    Ok(Kind::Other)
}

/// Whether the port of an `ssh://[user@]host[:port]` link (the part after `ssh:`) is 1 to 65535
/// in plain digits, so a host handler never reads it as part of the host name or as an option.
fn ssh_port_ok(rest: &str) -> bool {
    let body = rest.strip_prefix("//").unwrap_or(rest);
    let authority = body.split(['/', '?', '#']).next().unwrap_or(body);
    crate::hosts::split_port(authority).is_some()
}

/// Does the part of another scheme's link after the colon start like a command-line option,
/// at its start, after `//` or after the user information (`ssh://-oProxyCommand=…`,
/// `x://user@-x`)? A handler that hands it on to a program could make an option of it
/// (CVE-2017-1000117). An escaped `-` (`%2D`) counts too, as handlers decode it.
fn option_like(rest: &str) -> bool {
    let dash = |s: &str| {
        s.starts_with('-')
            || s.get(..3)
                .is_some_and(|start| start.eq_ignore_ascii_case("%2d"))
    };
    let body = rest.strip_prefix("//").unwrap_or(rest);
    let authority = body.split(['/', '?', '#']).next().unwrap_or(body);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    dash(rest) || dash(body) || dash(host)
}

/// The part of a `mailto:` link after the colon: `addr[,addr…][?subject=…&body=…]`. The
/// addresses are plain: no `%` escapes, in the local part or the domain, which a mail program
/// would decode into hidden recipients (`%40`, `%2C`), line breaks or another domain; line
/// breaks are refused in the subject as well. A domain with non-ASCII characters is usable,
/// but always asks first (`hyperlinks::decide`).
fn check_mail(rest: &str) -> Result<(), Reject> {
    let (addresses, query) = rest.split_once('?').unwrap_or((rest, ""));
    let address_ok = |address: &str| {
        let Some((local, domain)) = address.rsplit_once('@') else {
            return false;
        };
        !local.is_empty()
            && local
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
            && domain.contains('.')
            && !domain.contains('%')
            && crate::urlhost::valid_host(domain)
            && !domain.starts_with('[')
    };
    if !addresses.split(',').all(address_ok) {
        return Err(Reject::Host);
    }
    let value_ok = |value: &str| {
        value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '%' | '-'
                        | '.'
                        | '_'
                        | '~'
                        | '+'
                        | '!'
                        | '*'
                        | '('
                        | ')'
                        | ','
                        | ';'
                        | ':'
                        | '@'
                        | '/'
                )
        })
    };
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let Some((key, value)) = pair.split_once('=') else {
            return Err(Reject::Characters);
        };
        let lower = value.to_ascii_lowercase();
        let fine = value_ok(value)
            && (key.eq_ignore_ascii_case("body")
                || (key.eq_ignore_ascii_case("subject")
                    && !lower.contains("%0a")
                    && !lower.contains("%0d")));
        if !fine {
            return Err(Reject::Characters);
        }
    }
    Ok(())
}

/// The local path of a `file://` link that passed [`classify`] (which refuses a raw `?` or
/// `#`, so there is no query or fragment to drop), with its `%XX` escapes decoded (`None` for
/// another link or a broken escape).
pub fn file_path(url: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    if classify(url) != Ok(Kind::File) {
        return None;
    }
    let after = &url["file://".len()..];
    let path = &after[after.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    // A decoded NUL would cut the path short for the opener.
    if out.contains(&0) {
        return None;
    }
    Some(std::ffi::OsString::from_vec(out).into())
}

/// File types whose default program runs them instead of showing them: launchers, installers,
/// scripts and programs for other systems (wine, java), which need no execute bit.
const RUNNABLE_TYPES: &[&str] = &[
    "desktop",
    "exe",
    "jar",
    "bat",
    "cmd",
    "com",
    "msi",
    "ps1",
    "sh",
    "appimage",
    "run",
    "flatpakref",
];

/// Does the name end in one of the [`RUNNABLE_TYPES`] (case-insensitive)?
fn runnable_type(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|ext| {
        RUNNABLE_TYPES
            .iter()
            .any(|runnable| ext.eq_ignore_ascii_case(runnable))
    })
}

/// May the file of a `file://` link be handed to its default program, judged by its name
/// alone? Not a type its default program runs ([`RUNNABLE_TYPES`], `.desktop` launchers among
/// them), which the opener could start instead of showing. The name is the decoded path
/// ([`file_path`]) and, for an opener that decodes twice, that path cut at a decoded `?` or
/// `#`. Touches no file system, so it may run at the click, before the question.
pub fn file_type_may_open(url: &str) -> bool {
    file_names(url).is_some_and(|names| !names.iter().any(|name| runnable_type(name)))
}

/// The names a `file://` link can stand for with the openers in use: its decoded path and that
/// path cut at a decoded `?` or `#` (the same path if it has none). `None` for another link.
fn file_names(url: &str) -> Option<[std::path::PathBuf; 2]> {
    use std::os::unix::ffi::OsStrExt;
    let path = file_path(url)?;
    let bytes = path.as_os_str().as_bytes();
    let cut = bytes
        .iter()
        .position(|&b| b == b'?' || b == b'#')
        .map_or(bytes, |at| &bytes[..at]);
    let cut = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(cut));
    Some([path, cut])
}

/// May the file of a `file://` link be handed to its default program? It passes
/// [`file_type_may_open`] and is not a program (a file with an execute bit, followed through
/// links). A file that is not there cannot run.
///
/// This looks at the file system (a `stat`), which can mount an automounted network path
/// named by the output or hang on a dead network mount. So it only runs after the user
/// answered the question with "Open anyway", and never on the thread of the interface
/// ([`open_file`] runs on a background thread).
pub fn file_may_open(url: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(names) = file_names(url) else {
        return false;
    };
    // By name first: a launcher is refused without looking at the file system.
    if names.iter().any(|name| runnable_type(name)) {
        return false;
    }
    !names.iter().any(|path| {
        std::fs::metadata(path)
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    })
}

/// How opening a `file://` link after the question ended (see [`open_file`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileOpen {
    /// Handed to the opener.
    Opened,
    /// Not opened: a program or launcher ([`file_may_open`]).
    Refused,
    /// The opener could not be started (logged).
    Failed,
}

/// Opens a `file://` link the user confirmed: checks it with [`file_may_open`], then hands it
/// to `opener` ([`open`], which checks it once more). Blocks on the file system: run it on a
/// background thread, never on the thread of the interface.
pub fn open_file(url: &str, opener: fn(&str) -> Result<(), String>) -> FileOpen {
    if classify(url) != Ok(Kind::File) || !file_may_open(url) {
        return FileOpen::Refused;
    }
    match opener(url) {
        Ok(()) => FileOpen::Opened,
        Err(err) => {
            log::warn!("could not open a file link: {err}");
            FileOpen::Failed
        }
    }
}

/// The part of a `file:` link after the colon: `//host/path` with the host empty,
/// `localhost` or `this_host`, and an absolute path. A raw `?` or `#` is refused: it means
/// nothing for a file, and openers disagree on it (KDE and plain `xdg-open` drop what
/// follows, GLib's `gio open` keeps a `?` as part of the name), so the file that is checked
/// could differ from the file that opens. Written as `%3F` or `%23` they are part of the name
/// for every opener.
fn check_file(rest: &str, this_host: &str) -> Result<(), Reject> {
    let Some(authority_and_path) = rest.strip_prefix("//") else {
        return Err(Reject::Host);
    };
    if authority_and_path.contains(['?', '#']) {
        return Err(Reject::Characters);
    }
    let Some(slash) = authority_and_path.find('/') else {
        return Err(Reject::Host);
    };
    let host = &authority_and_path[..slash];
    let local = host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || (!this_host.is_empty() && host.eq_ignore_ascii_case(this_host));
    if !local {
        return Err(Reject::Host);
    }
    if authority_and_path.len() == slash + 1 {
        return Err(Reject::Empty);
    }
    Ok(())
}

/// The command to open it. The URL is a single argument without a shell; because
/// it starts with its scheme (a letter, see [`classify`]), it cannot be read as an option.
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

/// Opens the URL with the default program (the browser for web links); the process keeps
/// running detached. Whether to ask first was decided before (`hyperlinks::decide_link`).
/// A `file://` link is checked with [`file_may_open`], which looks at the file system: open
/// those through [`open_file`] on a background thread.
pub fn open(url: &str) -> Result<(), String> {
    let kind = classify(url).map_err(|_| "URL rejected".to_owned())?;
    if kind == Kind::File && !file_may_open(url) {
        return Err("a program or launcher is not opened from a file link".to_owned());
    }
    let escaped = if kind == Kind::Web {
        let url = validate_link(url)
            .map_err(|_| "URL rejected".to_owned())?
            .as_str();
        let escaped = for_opener(url);
        validate_escaped(&escaped).map_err(|_| "URL rejected after escaping".to_owned())?;
        escaped
    } else {
        // `classify` refused every character `for_opener` would escape.
        url.to_owned()
    };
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
    fn ignores_other_schemes_and_incomplete() {
        assert!(urls("javascript:alert(1)").is_empty());
        assert!(urls("ssh://host data:text/html,x vscode://file/x").is_empty());
        assert!(urls("file:// file:/// mailto: mailto:@x").is_empty());
        assert!(urls("xmailto:a@b.de xfile:///etc").is_empty());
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
    fn finds_ftp_file_and_mailto() {
        assert_eq!(
            urls("get ftp://ftp.example.org/pub/x.tar.gz now"),
            ["ftp://ftp.example.org/pub/x.tar.gz"]
        );
        assert_eq!(urls("see file:///etc/hosts."), ["file:///etc/hosts"]);
        assert_eq!(
            urls("FILE://localhost/tmp/a%20b"),
            ["FILE://localhost/tmp/a%20b"]
        );
        assert_eq!(
            urls("Write to mailto:help@example.org, please"),
            ["mailto:help@example.org"]
        );
        assert_eq!(
            urls("(mailto:a@example.org?subject=Hi)"),
            ["mailto:a@example.org?subject=Hi"]
        );
        assert_eq!(
            urls("<ftp://example.org/a_(b)>;"),
            ["ftp://example.org/a_(b)"]
        );
    }

    #[test]
    fn classifies_every_kind_of_target() {
        use Kind::*;
        let table: &[(&str, Result<Kind, Reject>)] = &[
            ("https://example.org/a", Ok(Web)),
            ("HTTP://example.org", Ok(Web)),
            ("ftp://ftp.example.org/pub/", Ok(Web)),
            ("ftp://", Err(Reject::Host)),
            ("mailto:a@example.org", Ok(Mail)),
            ("MAILTO:a.b+c@example.org,d@example.com", Ok(Mail)),
            (
                "mailto:a@example.org?subject=Hello%20you&body=Line%0Atwo",
                Ok(Mail),
            ),
            (
                "mailto:a@example.org?subject=x%0D%0ABcc:evil@example.org",
                Err(Reject::Characters),
            ),
            (
                "mailto:a@example.org?bcc=evil@example.org",
                Err(Reject::Characters),
            ),
            (
                "mailto:a@example.org?cc=evil@example.org",
                Err(Reject::Characters),
            ),
            (
                "mailto:a@example.org&bcc=evil@example.org",
                Err(Reject::Host),
            ),
            (
                "mailto:a@example.org?to=b@example.org",
                Err(Reject::Characters),
            ),
            ("mailto:a@localhost", Err(Reject::Host)),
            ("mailto:", Err(Reject::Characters)),
            ("mailto:a@b\".example.org", Err(Reject::Characters)),
            (
                "mailto:a@example.org?subject=$(id)",
                Err(Reject::Characters),
            ),
            ("file:///etc/hosts", Ok(File)),
            ("file://localhost/home/a%20b.txt", Ok(File)),
            ("file://elsewhere.example/etc/hosts", Err(Reject::Host)),
            ("file:/etc/hosts", Err(Reject::Host)),
            ("file:///", Err(Reject::Empty)),
            ("file:///tmp/`id`", Err(Reject::Characters)),
            ("ssh://host", Ok(Other)),
            ("vscode://file/x:1", Ok(Other)),
            ("javascript:alert(1)", Err(Reject::Scheme)),
            ("JavaScript://example.org/%0aalert(1)", Err(Reject::Scheme)),
            ("data:text/html,x", Err(Reject::Scheme)),
            ("VBScript:x", Err(Reject::Scheme)),
            ("-oExample:x", Err(Reject::Scheme)),
            ("1x:y", Err(Reject::Scheme)),
            ("example.org", Err(Reject::Scheme)),
            ("x-custom:a|b", Err(Reject::Characters)),
            ("x-custom:", Err(Reject::Characters)),
            ("ssh://host/\u{202e}x", Err(Reject::Characters)),
            ("mailto:a@example.org\n", Err(Reject::Characters)),
            ("", Err(Reject::Empty)),
        ];
        for (url, expected) in table {
            assert_eq!(classify(url), *expected, "{url:?}");
        }
        let long = format!("mailto:a@example.org?body={}", "a".repeat(MAX_URL_CHARS));
        assert_eq!(classify(&long), Err(Reject::TooLong));
    }

    #[test]
    fn file_links_never_hand_on_programs_or_launchers() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let plain = dir.path().join("notes a.txt");
        let program = dir.path().join("run");
        std::fs::write(&plain, "x").unwrap();
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let url = |path: &std::path::Path| format!("file://{}", path.display()).replace(' ', "%20");
        assert_eq!(file_path(&url(&plain)), Some(plain.clone()));
        assert!(file_may_open(&url(&plain)));
        assert!(!file_may_open(&url(&program)));
        assert!(!file_may_open("file:///usr/share/applications/x.DESKTOP"));
        assert!(!file_may_open("file:///tmp/a%00b"));
        assert!(!file_may_open("file:///tmp/a%zz"));
        assert!(!file_may_open("https://example.org/a"));
        // The last gate refuses them as well, before anything is started.
        assert!(open(&url(&program)).is_err());
        assert!(open("file:///usr/share/applications/x.desktop").is_err());
    }

    #[test]
    fn a_raw_query_or_fragment_in_a_file_link_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        // GLib's `gio open` keeps a raw `?` in the name, KDE and plain xdg-open drop what
        // follows: `setup?.jar` would be checked as `setup` and opened as a jar.
        let jar = dir.path().join("setup?.jar");
        let program = dir.path().join("tool");
        let plain = dir.path().join("notes.txt");
        std::fs::write(&jar, "x").unwrap();
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&plain, "x").unwrap();
        let url = |path: &std::path::Path, tail: &str| format!("file://{}{tail}", path.display());
        assert_eq!(classify(&url(&jar, "")), Err(Reject::Characters));
        for tail in ["?", "?x", "#", "#x", "?a#b", "?.jar", "#.desktop"] {
            for link in [
                url(&program, tail),
                url(&plain, tail),
                format!("file:///home/u/Downloads/evil.desktop{tail}"),
                format!("file:///tmp/setup{tail}"),
            ] {
                assert_eq!(classify(&link), Err(Reject::Characters), "{link:?}");
                assert_eq!(file_path(&link), None, "{link:?}");
                assert!(!file_type_may_open(&link), "{link:?}");
                assert!(!file_may_open(&link), "{link:?}");
                assert!(open(&link).is_err(), "{link:?}");
            }
        }
        // Escaped, they are part of the name for every opener; a name cut at a decoded one
        // (an opener that decodes twice) is checked as well.
        assert_eq!(
            file_path(&format!(
                "file://{}",
                dir.path().join("setup%3F.jar").display()
            )),
            Some(jar.clone())
        );
        for tail in ["%3Fx", "%23x", "%3F.jar", "%23.desktop"] {
            assert!(!file_may_open(&url(&program, tail)), "{tail:?}");
            assert!(
                !file_type_may_open(&format!("file:///home/u/evil.desktop{tail}")),
                "{tail:?}"
            );
            assert!(
                !file_type_may_open(&format!("file:///tmp/setup.EXE{tail}")),
                "{tail:?}"
            );
        }
        assert!(!file_type_may_open(&format!(
            "file://{}",
            dir.path().join("setup%3F.jar").display()
        )));
        assert!(file_may_open(&url(&plain, "")));
        assert!(file_may_open(&url(&plain, "%23section")));
    }

    #[test]
    fn the_check_at_the_click_does_not_touch_the_file_system() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir::TempDir::new();
        let program = dir.path().join("tool");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = format!("file://{}", program.display());
        // By its name the program is harmless: only the check after the answer, which may
        // look at the file, finds the execute bit.
        assert!(file_type_may_open(&link));
        assert!(!file_may_open(&link));
        // A path under an automounted network folder is judged by its name alone.
        assert!(file_type_may_open("file:///net/attacker.example/x.pdf"));
        assert!(!file_type_may_open(
            "file:///net/attacker.example/x.desktop"
        ));
        assert!(!file_type_may_open("https://example.org/a.pdf"));
    }

    #[test]
    fn opening_a_confirmed_file_link_checks_it_first() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        fn counting(_: &str) -> Result<(), String> {
            CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn failing(_: &str) -> Result<(), String> {
            Err("no opener".to_owned())
        }
        let dir = crate::test_dir::TempDir::new();
        let program = dir.path().join("tool");
        let plain = dir.path().join("notes.txt");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&plain, "x").unwrap();
        let url = |path: &std::path::Path| format!("file://{}", path.display());
        assert_eq!(open_file(&url(&program), counting), FileOpen::Refused);
        assert_eq!(
            open_file("file:///tmp/none/a.desktop", counting),
            FileOpen::Refused
        );
        assert_eq!(
            open_file("https://example.org/", counting),
            FileOpen::Refused
        );
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            0,
            "nothing refused reaches the opener"
        );
        assert_eq!(open_file(&url(&plain), counting), FileOpen::Opened);
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(open_file(&url(&plain), failing), FileOpen::Failed);
    }

    #[test]
    fn file_links_refuse_types_their_program_would_run() {
        for name in [
            "a.exe",
            "a.JAR",
            "a.bat",
            "a.cmd",
            "a.com",
            "a.msi",
            "a.ps1",
            "a.sh",
            "Tool.AppImage",
            "a.run",
            "a.desktop",
            "a.flatpakref",
        ] {
            let url = format!("file:///tmp/none/{name}");
            assert!(!file_may_open(&url), "{name}");
            assert!(open(&url).is_err(), "{name}");
        }
        // A file that is not there and of a harmless type may be offered.
        assert!(file_may_open("file:///tmp/none/report.pdf"));
        assert!(file_may_open("file:///tmp/none/shell.txt"));
    }

    #[test]
    fn mail_addresses_are_plain() {
        for url in [
            "mailto:spy%40evil.example%2Chelp@example.org",
            "mailto:a%0D%0ABcc%3Aspy@example.org",
            "mailto:a@example.org,b%2Cc@example.org",
            // An escaped domain decodes into another one in the mail program.
            "mailto:help@%70aypal.com",
            "mailto:help@paypal%2Ecom",
            "mailto:help@p%D0%B0ypal.com",
        ] {
            assert_eq!(classify(url), Err(Reject::Host), "{url}");
        }
        assert_eq!(
            classify("mailto:a@example.org?subject=x%0aBcc:b@example.org"),
            Err(Reject::Characters)
        );
        assert_eq!(classify("mailto:a.b_c+d-e@example.org"), Ok(Kind::Mail));
        // A domain with non-ASCII characters is usable; it asks first (hyperlinks).
        assert_eq!(classify("mailto:help@p\u{430}ypal.com"), Ok(Kind::Mail));
    }

    #[test]
    fn other_schemes_refuse_option_like_targets() {
        for url in [
            "ssh://-oProxyCommand=x",
            "ssh://-oProxyCommand=x/path",
            "ssh://user@-oProxyCommand=x",
            "ssh://-oProxyCommand=x@host",
            "ssh://%2DoProxyCommand=x",
            "x-custom:-x",
            "x-custom:%2dx",
        ] {
            assert_eq!(classify(url), Err(Reject::Host), "{url}");
        }
        for url in [
            "ssh://user@host",
            "ssh://user@host:2222/path",
            "ssh://[::1]:2222",
            "ssh://host/-x:99999",
            "ssh://host/-x",
            "x-custom:a-b",
            "ssh://a-b",
        ] {
            assert_eq!(classify(url), Ok(Kind::Other), "{url}");
        }
    }

    #[test]
    fn ssh_links_need_a_valid_port() {
        for url in [
            "ssh://host:0",
            "ssh://host:65536",
            "ssh://user@host:99999/x",
            "ssh://host:",
            "ssh://host:22x",
            "ssh://host:-1",
            "ssh://[::1]:x",
            "ssh://[::1]x",
        ] {
            assert_eq!(classify(url), Err(Reject::Host), "{url}");
        }
    }

    #[test]
    fn trimming_many_closing_brackets_is_linear_and_right() {
        let url = format!("https://example.org/{}", ")".repeat(MAX_URL_CHARS));
        let chars: Vec<char> = url.chars().collect();
        let started = std::time::Instant::now();
        assert_eq!(
            trim_end(&chars, 0, chars.len()),
            "https://example.org/".len()
        );
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        // Mixed: balanced pairs stay, the unbalanced rest goes.
        assert_eq!(urls("x https://e.org/(a(b)))."), ["https://e.org/(a(b))"]);
        assert_eq!(urls("https://e.org/[(x)]]])"), ["https://e.org/[(x)]"]);
    }

    #[test]
    fn file_links_name_this_computer_or_none() {
        assert_eq!(check_file("///etc", "box"), Ok(()));
        assert_eq!(check_file("//box/etc", "box"), Ok(()));
        assert_eq!(check_file("//BOX/etc", "box"), Ok(()));
        assert_eq!(check_file("//other/etc", "box"), Err(Reject::Host));
        // Without a known name of this computer only the empty host and localhost count.
        assert_eq!(check_file("///etc", ""), Ok(()));
        assert_eq!(check_file("//box/etc", ""), Err(Reject::Host));
        // A raw query or fragment, also in the host part.
        assert_eq!(check_file("///etc/a?b", "box"), Err(Reject::Characters));
        assert_eq!(check_file("///etc/a#b", "box"), Err(Reject::Characters));
        assert_eq!(check_file("//box?x/etc", "box"), Err(Reject::Characters));
        assert_eq!(check_file("///etc/a%3Fb%23c", "box"), Ok(()));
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
    fn only_web_links_pass_validate_link() {
        assert!(is_openable("http://example.org"));
        assert!(is_openable("https://example.org/a?b=c"));
        assert!(is_openable("HTTPS://example.org"));
        assert!(!is_openable(""));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("JavaScript://example.org/%0aalert(1)"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(is_openable("ftp://example.org"));
        assert!(!is_openable("mailto:a@example.org"));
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
        assert!(open("file://elsewhere.example/etc/passwd").is_err());
        assert!(open("data:text/html,x").is_err());
        assert!(open("mailto:a@example.org?bcc=evil@example.org").is_err());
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
