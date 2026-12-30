// SPDX-License-Identifier: GPL-3.0-or-later
//! The network right of plugins: the servers a manifest names, and the plan of every request a
//! plugin asks for.
//!
//! A plugin never opens a connection itself. It calls `net.fetch`; the API builds a [`Plan`] from
//! the request (only to a server the user approved, see `plugin_app/api.rs`), Patina makes it on
//! the plugin's behalf (`plugin_net.rs`) and hands the response back. Only HTTPS, only to an
//! approved DNS name and port, no user information, no fragment, a short list of request
//! headers; Patina builds the URL itself from the checked parts, so no other parser reads it
//! differently. Redirects are never followed: a 3xx goes back to the plugin, and a follow-up is
//! a new request that passes the same check again.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::time::Duration;

/// The most servers one manifest may name.
pub const MAX_HOSTS: usize = 8;
/// Name lookup and connection setup including TLS, each.
pub const CONNECT: Duration = Duration::from_secs(5);
/// Waiting for the response headers, and every single read.
pub const READ: Duration = Duration::from_secs(10);
/// One request with its response body.
pub const REQUEST_TOTAL: Duration = Duration::from_secs(15);
/// Path and query of a request, in bytes.
pub const MAX_URL: usize = 2048;
/// The longest value of a request header a plugin may set.
pub const MAX_HEADER_VALUE: usize = 256;
/// The longest header name (a plugin's own headers and a token's).
pub const MAX_HEADER_NAME: usize = 40;
/// The status line and headers of a response.
pub const MAX_RESPONSE_HEADER: usize = 16 << 10;

const MAX_NAME: usize = 253;
const MAX_LABEL: usize = 63;
/// What stands in a response where the plugin's token was (no ASCII: a token is visible ASCII,
/// so the replacement can never be part of one).
pub const SCRUBBED: &str = "\u{2022}\u{2022}\u{2022}";

/// A server of the manifest: a DNS name and a port.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostEntry {
    /// Lower case, without a trailing dot.
    pub name: String,
    pub port: u16,
}

impl HostEntry {
    /// `name`, or `name:port` for a port other than 443: how the manifest, `grants.toml` and
    /// the action log write it.
    pub fn id(&self) -> String {
        if self.port == 443 {
            self.name.clone()
        } else {
            format!("{}:{}", self.name, self.port)
        }
    }
}

/// Reads `name` or `name:port` (a manifest entry, a grant, the authority of a URL). `name:443`
/// is the same entry as `name`.
pub fn parse_host_entry(text: &str) -> Option<HostEntry> {
    let (name, port) = match text.rsplit_once(':') {
        Some((name, port)) => (name, parse_port(port)?),
        None => (text, 443),
    };
    valid_dns_name(name).then(|| HostEntry {
        name: name.to_owned(),
        port,
    })
}

/// A port of 1 to 65535 without leading zeros.
fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty()
        || text.len() > 5
        || text.starts_with('0')
        || !text.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    text.parse::<u16>().ok().filter(|port| *port > 0)
}

/// A label that a resolver could read as part of an IPv4 address (`127`, `0x7f`).
fn numeric_label(label: &str) -> bool {
    label.bytes().all(|b| b.is_ascii_digit())
        || label
            .strip_prefix("0x")
            .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A DNS name in lower case: labels of 1 to 63 letters, digits and `-` (not first, not last),
/// at most 253 characters, no trailing dot. Internationalised names are written in punycode
/// (`xn--…`). IP addresses are refused (a last label of digits only, or nothing but numbers),
/// and so is anything else: no wildcards, user information, paths or white space.
pub fn valid_dns_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME {
        return false;
    }
    let labels: Vec<&str> = name.split('.').collect();
    let labels_ok = labels.iter().all(|label| {
        let bytes = label.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= MAX_LABEL
            && bytes[0] != b'-'
            && bytes[bytes.len() - 1] != b'-'
            && bytes
                .iter()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    });
    labels_ok
        && !labels
            .last()
            .is_some_and(|last| last.bytes().all(|b| b.is_ascii_digit()))
        && !labels.iter().all(|label| numeric_label(label))
}

/// The request methods a plugin may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Delete,
}

/// How a request is made and how much of its response is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// The most of a response body the plugin gets (after gzip is undone; the compressed
    /// transfer may not be larger either).
    pub max_body: usize,
    /// Ask for gzip (`accept-encoding: gzip`) and undo it.
    pub gzip: bool,
    /// Name lookup and connection setup including TLS.
    pub connect: Duration,
    /// The whole request with its response (bounded by the exchange's time left).
    pub total: Duration,
}

/// A checked request: what Patina sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub id: String,
    pub method: Method,
    pub host: HostEntry,
    /// Path and query, starting with `/`.
    pub path: String,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    /// POST and PUT only.
    pub body: Option<Vec<u8>>,
    /// Limits and timeouts.
    pub transfer: Transfer,
}

impl Plan {
    /// The URL Patina requests, built from the checked parts.
    pub fn url(&self) -> String {
        format!("https://{}{}", self.host.id(), self.path)
    }
}

/// A character that may stand in a URL as a plugin writes it: visible ASCII without the ones
/// that parsers read differently (`\`, quotes, angle brackets, braces, `|`, `^`, `` ` ``).
pub fn url_char(b: u8) -> bool {
    (0x21..=0x7e).contains(&b)
        && !matches!(
            b,
            b'\\' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}'
        )
}

/// A header the plugin may set: a few content-negotiation headers and `x-…`.
pub fn header_allowed(name: &str) -> bool {
    matches!(
        name,
        "accept" | "accept-language" | "content-type" | "if-none-match" | "if-modified-since"
    ) || name.strip_prefix("x-").is_some_and(|rest| !rest.is_empty())
}

/// A header name: 1 to `MAX_HEADER_NAME` letters, digits and `-` (also the rule for a token's
/// header).
pub fn header_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_HEADER_NAME
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn header_value_ok(value: &str) -> bool {
    value.len() <= MAX_HEADER_VALUE && header_text_ok(value)
}

/// Visible ASCII and the space only (header values, a token's prefix).
pub fn header_text_ok(text: &str) -> bool {
    text.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// Why a request got no response, as the plugin reads it (`error` of a response).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// Not allowed: server, method, header, URL or body, or no server approved at all.
    Refused,
    /// No complete response in time.
    Timeout,
    /// The server's certificate was not accepted (or TLS failed otherwise).
    Tls,
    /// The name did not resolve or no connection came about.
    Connect,
    /// The response body is larger than the plugin may get.
    TooLarge,
    /// Anything else.
    Failed,
}

impl FetchError {
    pub fn id(self) -> &'static str {
        match self {
            FetchError::Refused => "refused",
                    FetchError::Timeout => "timeout",
            FetchError::Tls => "tls",
            FetchError::Connect => "connect",
            FetchError::TooLarge => "too-large",
                                            FetchError::Failed => "failed",
        }
    }
}

/// A response as it came from the server (any status; redirects are not followed).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    pub status: u16,
    /// The raw values of `content-type` and `location` (empty when missing).
    pub content_type: Vec<u8>,
    pub location: Vec<u8>,
    /// At most the plan's [`Transfer::max_body`] bytes, gzip undone (more is
    /// [`FetchError::TooLarge`]).
    pub body: Vec<u8>,
}

/// Makes checked requests (`plugin_net.rs`; tests use fakes). Blocking: never called on the UI
/// thread.
pub trait Fetcher: Send + Sync {
    /// Sends `plan`, with the `auth` headers (name and value) added, and waits at most
    /// `limit` for the whole response.
    fn fetch(
        &self,
        plan: &Plan,
        auth: &[(&str, &str)],
        limit: Duration,
    ) -> Result<Fetched, FetchError>;
}

/// `text` with every occurrence of `token` replaced by [`SCRUBBED`] (also inside longer words).
/// The result never holds the token: what is left between two replacements held no whole
/// occurrence, and the replacement shares no character with a token.
pub fn scrub(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_owned();
    }
    text.replace(token, SCRUBBED)
}

/// A response header value for the plugin (content type, redirect target): visible ASCII and
/// spaces only, cut to `max` bytes.
pub fn header_text(value: &[u8], max: usize) -> String {
    value
        .iter()
        .filter(|b| (0x20..=0x7e).contains(*b))
        .take(max)
        .map(|b| char::from(*b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_entries_are_dns_names_with_an_optional_port() {
        for (text, name, port) in [
            ("alarms.example.com", "alarms.example.com", 443),
            ("alarms.example.com:443", "alarms.example.com", 443),
            ("x.test:8443", "x.test", 8443),
            ("localhost:1", "localhost", 1),
            ("xn--bcher-kva.example", "xn--bcher-kva.example", 443),
            ("a-b.c0", "a-b.c0", 443),
            ("0x7f.example", "0x7f.example", 443),
        ] {
            let entry = parse_host_entry(text).unwrap_or_else(|| panic!("{text}"));
            assert_eq!((entry.name.as_str(), entry.port), (name, port), "{text}");
        }
        assert_eq!(parse_host_entry("a.b:443").unwrap().id(), "a.b");
        assert_eq!(parse_host_entry("a.b:444").unwrap().id(), "a.b:444");
        for bad in [
            "",
            "https://a.b",
            "a.b/x",
            "*.example.com",
            "user@a.b",
            "a.b?x",
            "a.b#x",
            "a b",
            "A.example.com",
            "a.example.com.",
            ".a.example.com",
            "a..b",
            "-a.b",
            "a-.b",
            "a_b.c",
            "a.b:0",
            "a.b:65536",
            "a.b:01",
            "a.b:",
            "a.b:x",
            "a.b:443:1",
            "127.0.0.1",
            "10.1.2.3:8443",
            "2130706433",
            "0x7f000001",
            "0x7f.0.0.1",
            "[::1]",
            "::1",
            "bücher.example",
            "a.b%2f",
            "a\\b",
            &format!("{}.b", "a".repeat(64)),
            &format!("{0}.{0}.{0}.{0}.b", "a".repeat(63)),
        ] {
            assert_eq!(parse_host_entry(bad), None, "{bad}");
        }
    }

    #[test]
    fn headers_and_url_characters_are_checked() {
        for name in ["accept", "accept-language", "content-type", "x-request-id"] {
            assert!(header_name_ok(name) && header_allowed(name), "{name}");
        }
        for name in ["authorization", "cookie", "host", "user-agent", "x-"] {
            assert!(!header_allowed(name), "{name}");
        }
        for name in ["", "x a", "x-a:b", "ä"] {
            assert!(!header_name_ok(name), "{name:?}");
        }
        assert!(!header_name_ok(&"x".repeat(MAX_HEADER_NAME + 1)));
        assert!(header_value_ok("application/json"));
        for value in ["a\r\nInjected: yes", "a\nb", "ä"] {
            assert!(!header_value_ok(value), "{value:?}");
        }
        assert!(!header_value_ok(&"v".repeat(MAX_HEADER_VALUE + 1)));
        for byte in *b"/?=&%-._~:@!$'()*+,;[]" {
            assert!(url_char(byte), "{}", byte as char);
        }
        for byte in *b" \\\"<>^`{|}" {
            assert!(!url_char(byte), "{}", byte as char);
        }
        assert!(!url_char(0x7f) && !url_char(0x80) && !url_char(b'\n'));
    }

    #[test]
    fn scrubbing_removes_every_copy_of_the_token() {
        assert_eq!(
            scrub("a tok3n b tok3ntok3n", "tok3n"),
            format!("a {SCRUBBED} b {SCRUBBED}{SCRUBBED}")
        );
        assert_eq!(scrub("nothing", "tok3n"), "nothing");
        assert_eq!(scrub("x", ""), "x");
        // Overlapping copies and tokens made of the replacement's look-alikes.
        for (text, token) in [
            ("*a*a*", "*a*"),
            ("*****", "***"),
            ("aaaa", "aa"),
            ("abab ab", "bab"),
        ] {
            let scrubbed = scrub(text, token);
            assert!(
                !scrubbed.contains(token),
                "{text:?} {token:?} -> {scrubbed:?}"
            );
        }
    }

    #[test]
    fn header_texts_are_visible_ascii_and_cut() {
        const MAX_SHOWN: usize = 100;
        assert_eq!(
            header_text(b"text/plain; charset=utf-8", MAX_SHOWN),
            "text/plain; charset=utf-8"
        );
        assert_eq!(header_text(b"a\r\nb\x00\xffc", 10), "abc");
        assert_eq!(header_text(&[b'x'; 300], MAX_SHOWN).len(), MAX_SHOWN);
    }
}
