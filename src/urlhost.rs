// SPDX-License-Identifier: GPL-3.0-or-later
//! Pure helpers for showing and comparing the target of a link: the host of a URL,
//! its ASCII (punycode) form, a printable form of text and shortening in the middle.
//!
//! No network, no files, no dependencies. The punycode conversion follows RFC 3492
//! for labels that are already in lower case and in composed form; it does not do the
//! full IDNA mapping (no normalisation of look-alike or compatibility characters), so
//! it is a display and comparison aid and never a security decision on its own.

/// The pieces of a URL with an authority (`scheme://user@host:port/rest`).
#[derive(Debug, PartialEq, Eq)]
pub struct Parts<'a> {
    /// Everything up to and including `://`.
    pub prefix: &'a str,
    /// The user information including the `@` (empty if there is none).
    pub userinfo: &'a str,
    /// The host as written (IPv6 literals with their brackets).
    pub host: &'a str,
    /// The port including the `:` (empty if there is none).
    pub port: &'a str,
    /// The path, query and fragment.
    pub tail: &'a str,
}

fn is_scheme(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Splits a URL (or a bare `host/path`) into its pieces. The authority ends at the
/// first `/`, `?`, `#` or `\` (browsers read a backslash like a slash), the user
/// information at its last `@`, so `https://good.com@evil.com` has the host `evil.com`.
pub fn split(url: &str) -> Parts<'_> {
    let (prefix, rest) = match url.split_once("://") {
        Some((scheme, _)) if is_scheme(scheme) => url.split_at(scheme.len() + 3),
        _ => ("", url),
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (userinfo, hostport) = match authority.rfind('@') {
        Some(at) => authority.split_at(at + 1),
        None => ("", authority),
    };
    let (host, port) = if hostport.starts_with('[') {
        match hostport.find(']') {
            Some(close) => hostport.split_at(close + 1),
            None => (hostport, ""),
        }
    } else {
        match hostport.rfind(':') {
            Some(colon) if hostport[colon + 1..].bytes().all(|b| b.is_ascii_digit()) => {
                hostport.split_at(colon)
            }
            _ => (hostport, ""),
        }
    };
    Parts {
        prefix,
        userinfo,
        host,
        port,
        tail,
    }
}

/// The host of a URL in lower case, without user information, port and trailing dot.
pub fn host_of(url: &str) -> Option<String> {
    let host = split(url).host.trim_end_matches('.').to_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Is `host` (as [`split`] gives it) a host name a browser can reach: a bracketed IPv6
/// literal (hex digits, `:` and `.`), or a name of ASCII letters, digits, `-`, `_` and `.`
/// and non-ASCII characters (internationalised names; they ask before opening). `%XX`
/// escapes are read as a browser does, decoded once; an invalid escape, or one that decodes
/// to anything else, makes the host unusable. Characters such as `}`, `'`, `;` or `%` are
/// not part of a host name (browsers refuse them or read them differently).
pub fn valid_host(host: &str) -> bool {
    if let Some(inner) = host.strip_prefix('[') {
        return inner.strip_suffix(']').is_some_and(|inner| {
            inner.contains(':')
                && inner
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        });
    }
    let decoded = if host.contains('%') {
        match percent_decoded(host) {
            Some(decoded) => decoded,
            None => return false,
        }
    } else {
        host.to_owned()
    };
    !decoded.is_empty()
        && decoded.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '-' | '_' | '.')
                || (!c.is_ascii() && !crate::cleantext::is_hidden(c) && !c.is_whitespace())
        })
}

/// Is `port` (as [`split`] gives it) empty or `:` and digits?
pub fn valid_port(port: &str) -> bool {
    port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(crate::cleantext::is_digits)
}

/// Does the host contain a non-ASCII character, an `xn--` label (an internationalised name) or a `%`
/// (a browser decodes `%D0%B0pple.com` to the Cyrillic name)?
pub fn is_idn(host: &str) -> bool {
    !host.is_ascii()
        || host.contains('%')
        || host
            .split('.')
            .any(|label| label.to_ascii_lowercase().starts_with("xn--"))
}

/// The host with its `%XX` escapes decoded, as a browser reads it. `None` if there is none or the
/// result is not valid UTF-8.
fn percent_decoded(host: &str) -> Option<String> {
    if !host.contains('%') {
        return None;
    }
    let bytes = host.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = host.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Full stops that browsers read like `.` in a host name (IDNA maps them): the ideographic,
/// fullwidth and halfwidth ones (U+3002, U+FF0E, U+FF61), the one dot leader (U+2024) and
/// the small full stop (U+FE52).
pub fn is_browser_dot(c: char) -> bool {
    matches!(
        c,
        '\u{3002}' | '\u{ff0e}' | '\u{ff61}' | '\u{2024}' | '\u{fe52}'
    )
}

/// The host with the [`is_browser_dot`] full stops as `.`.
fn dots_to_ascii(host: &str) -> String {
    host.chars()
        .map(|c| if is_browser_dot(c) { '.' } else { c })
        .collect()
}

/// The host in ASCII: every label with non-ASCII characters becomes `xn--…` (punycode).
/// `None` if a label cannot be converted (absurdly large values).
pub fn ascii_host(host: &str) -> Option<String> {
    let host = dots_to_ascii(&percent_decoded(host).unwrap_or_else(|| host.to_owned()));
    if host.is_ascii() {
        return Some(host.to_ascii_lowercase());
    }
    let mut out = String::new();
    for (index, label) in host.split('.').enumerate() {
        if index > 0 {
            out.push('.');
        }
        if label.is_ascii() {
            out.push_str(&label.to_ascii_lowercase());
        } else {
            out.push_str("xn--");
            out.push_str(&punycode_encode(&label.to_lowercase())?);
        }
    }
    Some(out)
}

/// The host as it is compared: ASCII form, lower case, without a leading `www.`.
pub fn comparable_host(host: &str) -> Option<String> {
    let ascii = ascii_host(host.trim_end_matches('.'))?;
    let host = ascii
        .strip_prefix("www.")
        .filter(|rest| !rest.is_empty())
        .unwrap_or(&ascii);
    (!host.is_empty()).then(|| host.to_owned())
}

const BASE: u32 = 36;
const T_MIN: u32 = 1;
const T_MAX: u32 = 26;
const SKEW: u32 = 38;
const DAMP: u32 = 700;
const INITIAL_BIAS: u32 = 72;
const INITIAL_N: u32 = 128;

fn adapt(mut delta: u32, points: u32, first: bool) -> u32 {
    delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) / 2 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + (BASE - T_MIN + 1) * delta / (delta + SKEW)
}

fn digit(value: u32) -> char {
    if value < 26 {
        (b'a' + value as u8) as char
    } else {
        (b'0' + (value - 26) as u8) as char
    }
}

/// Punycode (RFC 3492) of one label, without the `xn--` prefix.
pub fn punycode_encode(label: &str) -> Option<String> {
    let input: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    let mut handled = basic;
    if basic > 0 {
        out.push('-');
    }
    let (mut n, mut delta, mut bias) = (INITIAL_N, 0u32, INITIAL_BIAS);
    while (handled as usize) < input.len() {
        let next = input.iter().copied().filter(|&c| c >= n).min()?;
        delta = delta.checked_add((next - n).checked_mul(handled + 1)?)?;
        n = next;
        for &c in &input {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        T_MIN
                    } else if k >= bias + T_MAX {
                        T_MAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n += 1;
    }
    Some(out)
}

/// Text made safe to show: control, invisible and direction characters become
/// visible `\u{…}` escapes, line breaks and tabs a space.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\n' | '\r' | '\t') {
            out.push(' ');
        } else if crate::cleantext::is_hidden(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// `text` shortened to at most `max` characters (at least 3) by cutting out the middle (`…`),
/// keeping more of the start (where the host is) than of the end.
pub fn truncate_middle(text: &str, max: usize) -> String {
    let max = max.max(3);
    // Presentation mode masks the whole text first: a cut find would no longer be found.
    let text = crate::present_view::shown(text);
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.into_owned();
    }
    let tail = (max - 1) / 3;
    let head = max - 1 - tail;
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// A URL for display: printable, with an internationalised host name shown in its
/// punycode form so look-alike characters are visible. The flag tells whether the
/// host is an internationalised one.
#[cfg(test)]
pub fn display_url(url: &str) -> (String, bool) {
    let parts = split(url);
    let idn = is_idn(parts.host);
    let host = if idn {
        ascii_host(parts.host).unwrap_or_else(|| printable_escaped(parts.host))
    } else {
        parts.host.to_owned()
    };
    let shown = format!(
        "{}{}{}{}{}",
        parts.prefix, parts.userinfo, host, parts.port, parts.tail
    );
    (printable(&shown), idn)
}

/// `url` for display in at most about `max` characters, for the pill under the pointer: the scheme, the
/// host (internationalised names in punycode) and the port are never cut in the middle, user information is
/// replaced by `…@`, and what has to go is taken from the path. A host that is longer than `max` loses its
/// start, not its end (the name that counts is at the end).
pub fn display_url_short(url: &str, max: usize) -> String {
    let parts = split(url);
    let host = if is_idn(parts.host) {
        ascii_host(parts.host).unwrap_or_else(|| printable_escaped(parts.host))
    } else {
        parts.host.to_owned()
    };
    let marker = if parts.userinfo.is_empty() {
        ""
    } else {
        "…@"
    };
    let prefix = printable(parts.prefix);
    let head = printable(&format!("{}{marker}{host}{}", parts.prefix, parts.port));
    let max = max.max(prefix.chars().count() + 4);
    let head_len = head.chars().count();
    if head_len >= max {
        let keep = prefix.chars().count();
        let end = max - keep - 1;
        let chars: Vec<char> = head.chars().collect();
        let mut out: String = chars[..keep].iter().collect();
        out.push('…');
        out.extend(&chars[head_len - end..]);
        return out;
    }
    let tail = printable(parts.tail);
    let room = max - head_len;
    if tail.chars().count() <= room {
        format!("{head}{tail}")
    } else if room >= 4 {
        format!("{head}{}", truncate_middle(&tail, room))
    } else {
        format!("{head}…")
    }
}

/// Every non-ASCII character as `\u{…}` (when punycode is not possible).
pub fn printable_escaped(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_string()
            } else {
                format!("\\u{{{:x}}}", c as u32)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_urls_like_a_browser() {
        let parts = split("https://user:pw@Example.COM:8443/a?b#c");
        assert_eq!(
            parts,
            Parts {
                prefix: "https://",
                userinfo: "user:pw@",
                host: "Example.COM",
                port: ":8443",
                tail: "/a?b#c"
            }
        );
        assert_eq!(split("http://[::1]:80/x").host, "[::1]");
        assert_eq!(split("http://[::1]:80/x").port, ":80");
        assert_eq!(split("www.example.com/path").host, "www.example.com");
        assert_eq!(split("https://a.com?x@evil.com").host, "a.com");
        assert_eq!(split("https://good.com\\@evil.com").host, "good.com");
        assert_eq!(split("https://good.com@evil.com").host, "evil.com");
        assert_eq!(split("https://good.com:80@evil.com:81/").host, "evil.com");
        assert_eq!(split("https://a.b:notaport").host, "a.b:notaport");
    }

    #[test]
    fn percent_encoded_hosts_are_decoded_like_a_browser_does() {
        assert!(is_idn("a%D0%B0pple.com") && is_idn("ex%61mple.com") && is_idn("a%zz.com"));
        assert_eq!(ascii_host("ex%61mple.com").as_deref(), Some("example.com"));
        assert_eq!(
            ascii_host("a%D0%B0pple.com").as_deref(),
            Some("xn--apple-4ve.com")
        );
        assert_eq!(
            comparable_host("WWW.ex%61mple.com").as_deref(),
            Some("example.com")
        );
        // Not valid UTF-8 or not hex: left as it is.
        assert_eq!(ascii_host("a%FFb.com").as_deref(), Some("a%ffb.com"));
        assert_eq!(ascii_host("a%zz.com").as_deref(), Some("a%zz.com"));
        assert_eq!(ascii_host("a%4").as_deref(), Some("a%4"));
    }

    #[test]
    fn the_short_form_keeps_scheme_host_and_port_whole() {
        assert_eq!(
            display_url_short("https://example.com/a/b", 80),
            "https://example.com/a/b"
        );
        assert_eq!(
            display_url_short("https://u:p@example.com:81/a", 80),
            "https://…@example.com:81/a"
        );
        assert_eq!(
            display_url_short("https://example.com/abcdefghijklmnop", 25),
            "https://example.com/abc…p"
        );
        let shown = display_url_short(&format!("https://example.com/{}", "x".repeat(50)), 21);
        assert!(
            shown.starts_with("https://example.com") && shown.chars().count() <= 22,
            "{shown}"
        );
        // Controls and direction characters in the path are made visible.
        assert!(display_url_short("https://example.com/\u{202e}x", 80).contains("\\u{202e}"));
    }

    #[test]
    fn host_of_is_lower_case_without_dot() {
        assert_eq!(
            host_of("HTTPS://Example.COM./x").as_deref(),
            Some("example.com")
        );
        assert_eq!(host_of("https://").as_deref(), None);
        assert_eq!(host_of("https://:80/").as_deref(), None);
        assert_eq!(host_of("http://[::1]/").as_deref(), Some("[::1]"));
    }

    #[test]
    fn punycode_matches_the_known_vectors() {
        assert_eq!(punycode_encode("bücher").as_deref(), Some("bcher-kva"));
        assert_eq!(punycode_encode("münchen").as_deref(), Some("mnchen-3ya"));
        assert_eq!(
            punycode_encode("ドメイン名例").as_deref(),
            Some("eckwd4c7cu47r2wf")
        );
        assert_eq!(punycode_encode("аррӏе").as_deref(), Some("80ak6aa92e"));
        assert_eq!(punycode_encode("ü").as_deref(), Some("tda"));
        assert_eq!(punycode_encode("日本語").as_deref(), Some("wgv71a119e"));
    }

    #[test]
    fn ascii_host_converts_only_the_labels_that_need_it() {
        assert_eq!(
            ascii_host("bücher.example.de").as_deref(),
            Some("xn--bcher-kva.example.de")
        );
        assert_eq!(
            ascii_host("аррӏе.com").as_deref(),
            Some("xn--80ak6aa92e.com")
        );
        assert_eq!(ascii_host("Example.COM").as_deref(), Some("example.com"));
        assert_eq!(ascii_host("BÜCHER.de").as_deref(), Some("xn--bcher-kva.de"));
        assert_eq!(
            ascii_host("bücher\u{3002}de").as_deref(),
            Some("xn--bcher-kva.de")
        );
        assert_eq!(ascii_host("[::1]").as_deref(), Some("[::1]"));
    }

    #[test]
    fn comparable_hosts_ignore_case_www_and_the_dot() {
        assert_eq!(
            comparable_host("WWW.Example.com.").as_deref(),
            Some("example.com")
        );
        assert_eq!(comparable_host("www.").as_deref(), Some("www"));
        assert_eq!(
            comparable_host("sub.www.example.com").as_deref(),
            Some("sub.www.example.com")
        );
        assert_eq!(
            comparable_host("bücher.de"),
            comparable_host("xn--bcher-kva.de")
        );
    }

    #[test]
    fn detects_internationalised_hosts() {
        assert!(is_idn("bücher.de"));
        assert!(is_idn("xn--bcher-kva.de"));
        assert!(is_idn("XN--bcher-kva.de"));
        assert!(!is_idn("example.com"));
        assert!(!is_idn("a-xn--b.com"));
    }

    #[test]
    fn printable_makes_hidden_characters_visible() {
        assert_eq!(printable("a\u{202e}b"), "a\\u{202e}b");
        assert_eq!(printable("a\x1b[31mb"), "a\\u{1b}[31mb");
        assert_eq!(printable("a\nb\tc"), "a b c");
        assert_eq!(printable("a\u{200b}b"), "a\\u{200b}b");
        assert_eq!(printable("grüße"), "grüße");
    }

    #[test]
    fn truncation_cuts_the_middle_and_keeps_the_limit() {
        assert_eq!(truncate_middle("short", 10), "short");
        assert_eq!(truncate_middle("exactly-ten", 11), "exactly-ten");
        let long = "https://example.org/".to_owned() + &"a".repeat(100) + "/end.html";
        let cut = truncate_middle(&long, 40);
        assert_eq!(cut.chars().count(), 40);
        assert!(cut.starts_with("https://example.org/"));
        assert!(cut.ends_with("/end.html") || cut.ends_with("end.html"));
        assert!(cut.contains('…'));
        assert_eq!(truncate_middle("日本語日本語日本語", 5).chars().count(), 5);
        assert_eq!(truncate_middle("abcdefgh", 0).chars().count(), 3);
        // Found by fuzzing (the link checks): a text shorter than 3 with a smaller limit.
        assert_eq!(truncate_middle("a", 0), "a");
        assert_eq!(truncate_middle("ab", 1), "ab");
    }

    #[test]
    fn display_shows_the_punycode_host() {
        assert_eq!(
            display_url("https://аррӏе.com/login"),
            ("https://xn--80ak6aa92e.com/login".to_owned(), true)
        );
        assert_eq!(
            display_url("https://example.com:8080/a"),
            ("https://example.com:8080/a".to_owned(), false)
        );
        assert_eq!(
            display_url("https://xn--bcher-kva.de/"),
            ("https://xn--bcher-kva.de/".to_owned(), true)
        );
        assert_eq!(
            display_url("https://good.com@evil.com/"),
            ("https://good.com@evil.com/".to_owned(), false)
        );
    }
}
