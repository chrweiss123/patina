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
            self.bracketed()
        } else {
            self.resource()
        }
    }

    /// `name:port` with the port always there: how the rights engine and the policy write a
    /// server (`net.fetch=host:443`).
    pub fn resource(&self) -> String {
        format!("{}:{}", self.bracketed(), self.port)
    }

    /// The name as it stands in a URL: an IPv6 address in brackets.
    fn bracketed(&self) -> String {
        if self.name.contains(':') {
            format!("[{}]", self.name)
        } else {
            self.name.clone()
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

/// The most ports a `net_target` setting may allow.
pub const MAX_SCHEMA_PORTS: usize = 8;

/// What a setting of the kind `net_target` allows (plugin.toml): an address the user types.
/// Only https, like every target of a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetSchema {
    /// `example.org`, or `*.example.org` for every name below it; `None`: no DNS name at all.
    pub host: Option<String>,
    pub ports: Vec<u16>,
    /// IP address literals are accepted.
    pub ip: bool,
    /// Private, loopback, link-local and other addresses that are not public are accepted (for
    /// a literal now, for the addresses a name resolves to when Patina connects).
    pub private: bool,
}

/// `example.org` or `*.example.org`: a DNS name, and for a wildcard at least two labels behind the
/// `*.` (`*.org` would be every site of a top-level domain).
pub fn valid_host_pattern(pattern: &str) -> bool {
    match pattern.strip_prefix("*.") {
        Some(suffix) => valid_dns_name(suffix) && suffix.contains('.'),
        None => valid_dns_name(pattern),
    }
}

impl NetSchema {
    /// The schema in one stable text: what a consent record keeps of it (see
    /// `Manifest::consent_targets`), so a changed schema is a new question to the user.
    pub fn key(&self) -> String {
        let ports: Vec<String> = self.ports.iter().map(u16::to_string).collect();
        format!(
            "~{};{};{};{}",
            self.host.as_deref().unwrap_or(""),
            ports.join(","),
            u8::from(self.ip),
            u8::from(self.private)
        )
    }

    /// The inverse of [`key`](Self::key) (without the `~`).
    pub fn from_key(text: &str) -> Option<NetSchema> {
        let mut parts = text.split(';');
        let (host, ports, ip, private) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        Some(NetSchema {
            host: (!host.is_empty()).then(|| host.to_owned()),
            ports: ports
                .split(',')
                .map(|p| p.parse().ok())
                .collect::<Option<Vec<u16>>>()?,
            ip: ip == "1",
            private: private == "1",
        })
    }

    /// Whether the DNS name (lower case) is the pattern or below its wildcard.
    pub fn host_matches(&self, name: &str) -> bool {
        match self.host.as_deref() {
            None => false,
            Some(pattern) => match pattern.strip_prefix("*.") {
                Some(suffix) => name
                    .strip_suffix(suffix)
                    .is_some_and(|front| front.len() > 1 && front.ends_with('.')),
                None => name == pattern,
            },
        }
    }
}

/// Whether an address is one of the public internet (not private, loopback, link-local, shared,
/// documentation, multicast, reserved or unspecified).
pub fn is_public(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let [a0, a1, a2, _] = a.octets();
            !(a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_unspecified()
                || a.is_broadcast()
                || a.is_multicast()
                || a.is_documentation()
                || a0 == 0
                || a0 >= 240
                || (a0 == 100 && (a1 & 0xc0) == 64)
                || (a0 == 192 && a1 == 0 && a2 == 0)
                || (a0 == 198 && (a1 & 0xfe) == 18))
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            // `::/96` holds the deprecated IPv4-compatible form (`::10.0.0.1`), `100::/64` is
            // discard-only and `2001::/23` is reserved for protocol use (Teredo, ORCHID, ...).
            // `2002::/16` (6to4) and `64:ff9b:1::/48` (local NAT64) carry an IPv4 address that a
            // gateway of the network may route to a private host.
            let six_to_four = s[0] == 0x2002
                && !is_public(
                    std::net::Ipv4Addr::new(
                        (s[1] >> 8) as u8,
                        s[1] as u8,
                        (s[2] >> 8) as u8,
                        s[2] as u8,
                    )
                    .into(),
                );
            !(s[..6] == [0; 6]
                || six_to_four
                || (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 1)
                || (s[0] == 0x3fff && s[1] < 0x1000)
                || s[..4] == [0x0100, 0, 0, 0]
                || (s[0] == 0x2001 && s[1] < 0x0200)
                || a.is_loopback()
                || a.is_unspecified()
                || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] & 0xffc0) == 0xfec0
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0x0064 && s[1] == 0xff9b))
        }
    }
}

/// The address a user typed for a `net_target` setting, as a target: `https://` may be written
/// and nothing else of a URL (no user information, path, query or fragment; one `/` at the end
/// is fine); a port from the schema (443 without one); a DNS name that matches the schema's host
/// pattern, or an IP address literal when the schema allows it, and a non-public one only when it
/// allows that too. The name comes out in lower case. The error is a short English sentence.
pub fn parse_target(text: &str, schema: &NetSchema) -> Result<HostEntry, String> {
    let text = text.trim();
    let rest = match text.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return Err("only https addresses are allowed".to_owned()),
        None => text,
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty()
        || rest.len() > MAX_NAME + 8
        || rest.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#' | '@' | '\\')
        })
    {
        return Err("write the address as host or host:port, with nothing else".to_owned());
    }
    let (host, port) = if let Some(inner) = rest.strip_prefix('[') {
        let (host, after) = inner
            .split_once(']')
            .ok_or_else(|| "the bracket of the address is not closed".to_owned())?;
        let port = match after.strip_prefix(':') {
            Some(port) => parse_port(port),
            None if after.is_empty() => Some(443),
            None => None,
        };
        (host, port)
    } else {
        match rest.rsplit_once(':') {
            Some((host, port)) if !host.contains(':') => (host, parse_port(port)),
            Some(_) => return Err("an IPv6 address is written in brackets".to_owned()),
            None => (rest, Some(443)),
        }
    };
    let port = port.ok_or_else(|| "the port is not a number from 1 to 65535".to_owned())?;
    if !schema.ports.contains(&port) {
        return Err(format!("port {port} is not one this setting allows"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if !schema.ip {
            return Err("an IP address is not allowed here; use a name".to_owned());
        }
        if !schema.private && !is_public(ip) {
            return Err("a private or local address is not allowed here".to_owned());
        }
        return Ok(HostEntry {
            name: ip.to_string(),
            port,
        });
    }
    let name = host.to_ascii_lowercase();
    if !valid_dns_name(&name) {
        return Err("this is not a valid host name".to_owned());
    }
    if !schema.private && (name == "localhost" || name.ends_with(".localhost")) {
        return Err("a local address is not allowed here".to_owned());
    }
    if !schema.host_matches(&name) {
        return Err(match &schema.host {
            Some(pattern) => format!("the host name must be {pattern}"),
            None => "a host name is not allowed here; use an IP address".to_owned(),
        });
    }
    Ok(HostEntry { name, port })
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
    /// Connect to public addresses only (an address the user typed, when its schema does not
    /// allow private ones).
    pub public_only: bool,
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

    fn schema(host: Option<&str>, ports: &[u16], ip: bool, private: bool) -> NetSchema {
        NetSchema {
            host: host.map(str::to_owned),
            ports: ports.to_vec(),
            ip,
            private,
        }
    }

    #[test]
    fn a_typed_address_must_fit_the_schema() {
        let s = schema(Some("*.example.org"), &[443, 8443], false, false);
        for (text, id) in [
            ("a.example.org", "a.example.org"),
            ("https://A.Example.org/", "a.example.org"),
            ("a.b.example.org:8443", "a.b.example.org:8443"),
            ("  a.example.org:443  ", "a.example.org"),
        ] {
            assert_eq!(parse_target(text, &s).unwrap().id(), id, "{text}");
        }
        for bad in [
            "example.org",
            "evil.com",
            "a.example.org.evil.com",
            "aexample.org",
            "a.example.org:80",
            "a.example.org:0",
            "http://a.example.org",
            "ftp://a.example.org",
            "https://u:p@a.example.org",
            "a.example.org/x",
            "a.example.org?x=1",
            "a.example.org#x",
            "a.example.org:",
            "a b.example.org",
            "",
            "10.0.0.1",
            "127.0.0.1",
            "[::1]",
            "localhost",
            "a.localhost",
            "a_b.example.org",
            "a.example.org.",
            "a..example.org",
            ".a.example.org",
            "\u{430}.example.org",
            "a.example.org\u{200b}",
            "a.example.org\u{202e}",
            "a.example.org:+443",
            "a.example.org:443:443",
            "a.example.org%00",
            "https://https://a.example.org",
            "a.example.org\u{0}",
        ] {
            assert!(parse_target(bad, &s).is_err(), "{bad:?}");
        }
        // An exact pattern is that name only.
        let exact = schema(Some("api.example.org"), &[443], false, false);
        assert!(parse_target("api.example.org", &exact).is_ok());
        assert!(parse_target("x.api.example.org", &exact).is_err());
    }

    #[test]
    fn ip_literals_and_private_addresses_only_when_declared() {
        let names = schema(Some("*.example.org"), &[443], false, false);
        assert!(parse_target("203.0.113.9", &names).is_err());
        let public = schema(None, &[443], true, false);
        assert_eq!(parse_target("8.8.8.8", &public).unwrap().id(), "8.8.8.8");
        assert_eq!(
            parse_target("[2606:4700::1111]:443", &public).unwrap().id(),
            "[2606:4700::1111]"
        );
        assert_eq!(
            parse_target("[2606:4700::1111]", &public)
                .unwrap()
                .resource(),
            "[2606:4700::1111]:443"
        );
        for private in [
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "224.0.0.1",
            "255.255.255.255",
            "198.51.100.7",
            "[::1]",
            "[fe80::1]",
            "[fd00::1]",
            "[::ffff:10.0.0.1]",
            "[::ffff:127.0.0.1]",
            "[::10.0.0.1]",
            "[::7f00:1]",
            "[100::1]",
            "[2001::1]",
            "[2001:1::1]",
            "[2002:a00:1::1]",
            "[2002:7f00:1::]",
            "[2002:a9fe:a9fe::1]",
            "[64:ff9b:1::a00:1]",
            "[3fff::1]",
        ] {
            assert!(parse_target(private, &public).is_err(), "{private}");
        }
        // 6to4 of a public address stays public.
        assert!(parse_target("[2002:808:808::1]", &public).is_ok());
        // Spellings a resolver might read as an address are no address and no name.
        for odd in [
            "0x7f.1",
            "127.1",
            "2130706433",
            "0177.0.0.1",
            "[::1%eth0]",
            "::1",
        ] {
            assert!(parse_target(odd, &public).is_err(), "{odd}");
        }
        let any = schema(Some("*.example.org"), &[8443], true, true);
        assert_eq!(
            parse_target("10.1.2.3:8443", &any).unwrap().id(),
            "10.1.2.3:8443"
        );
        assert!(parse_target("[::1]:8443", &any).is_ok());
        assert!(
            parse_target("x.localhost:8443", &any).is_err(),
            "no pattern match"
        );
        // A name with no pattern is refused where only IP addresses are meant.
        assert!(parse_target("a.example.org", &public).is_err());
        assert!(valid_host_pattern("*.example.org") && valid_host_pattern("a.example.org"));
        for bad in [
            "*.org",
            "*",
            "*example.org",
            "a.*.org",
            "*.",
            "",
            "A.example.org",
        ] {
            assert!(!valid_host_pattern(bad), "{bad}");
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
