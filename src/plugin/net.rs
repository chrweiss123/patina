// SPDX-License-Identifier: GPL-3.0-or-later
//! The network right of plugins: the servers a manifest names, and the check of every request a
//! plugin asks for against the servers the user approved.
//!
//! A plugin never opens a connection itself (the sandbox has no imports). It answers with the
//! requests it wants (`api::parse_fetch`), each one is checked here, Patina makes it on the
//! plugin's behalf (`plugin_net.rs`) and hands the responses to the plugin in a follow-up call
//! (`exchange.rs`). Only HTTPS, only to an approved DNS name and port, no user information, no
//! fragment, a short list of request headers; Patina builds the URL itself from the checked
//! parts, so no other parser reads it differently. Redirects are never followed: a 3xx goes back
//! to the plugin, and a follow-up is a new request that passes this check again.
//!
//! API 3 makes the transfer generous ([`Transfer`]): answers of 16 MiB by default and up to
//! 64 MiB when the manifest asks for it (`[network] max_response_mib`, part of the network right
//! the user confirms at install), gzip, and timeouts the manifest and each request may set. The
//! servers stay the manifest's approved ones; API 1 and 2 plugins keep the limits above.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::ops::RangeInclusive;
use std::time::Duration;

/// The most servers one manifest may name.
pub const MAX_HOSTS: usize = 8;
/// Plugin calls of one exchange: the original call and its `fetched` calls. The answer to the
/// last one may not ask for requests (so at most two rounds of requests).
pub const MAX_ROUNDS: usize = 3;
/// Requests per answer.
pub const MAX_FETCHES: usize = 2;
/// Requests per plugin: at most [`RATE_MAX`] in [`RATE_WINDOW`] (refused ones count too).
pub const RATE_MAX: usize = 10;
/// The same for an API 3 plugin, whose timers may poll often: only a guard against a plugin that
/// asks again and again in a loop (a burst of all of them at once is fine).
pub const RATE_MAX_V3: usize = 120;
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// One whole exchange: the plugin's calls and every request.
pub const EXCHANGE_BUDGET: Duration = Duration::from_secs(30);
/// Name lookup and connection setup including TLS, each.
pub const CONNECT: Duration = Duration::from_secs(5);
/// Waiting for the response headers, and every single read.
pub const READ: Duration = Duration::from_secs(10);
/// One request with its response body.
pub const REQUEST_TOTAL: Duration = Duration::from_secs(15);
/// Path and query of a request, in bytes.
pub const MAX_URL: usize = 2048;
/// The whole URL as the plugin writes it.
pub const MAX_RAW_URL: usize = 2100;
/// The body of a POST request (UTF-8 text).
pub const MAX_REQUEST_BODY: usize = 16 << 10;
/// Request headers a plugin may set, and the longest value.
pub const MAX_HEADERS: usize = 8;
pub const MAX_HEADER_VALUE: usize = 256;
/// The longest header name (a plugin's own headers and a token's).
pub const MAX_HEADER_NAME: usize = 40;
/// The most of a response body that is read (API 2; API 3: [`Transfer::max_body`]).
pub const MAX_BODY: usize = 64 << 10;
/// API 3: the answer limit in MiB a manifest may ask for (`[network] max_response_mib`), and
/// the one it gets without asking.
pub const RESPONSE_MIB: RangeInclusive<u32> = 1..=64;
pub const DEFAULT_RESPONSE_MIB: u32 = 16;
/// API 3: the timeouts in seconds a manifest (`[network] timeout`, `connect_timeout`) or a
/// request (`timeout`, `connect_timeout`) may set, and the defaults.
pub const TIMEOUT_SECS: RangeInclusive<u64> = 1..=300;
pub const CONNECT_V3: Duration = Duration::from_secs(10);
pub const REQUEST_TOTAL_V3: Duration = Duration::from_secs(60);
/// API 3: one whole exchange (two rounds of two requests may each take a while).
pub const EXCHANGE_BUDGET_V3: Duration = Duration::from_secs(600);
/// The body of one response as a JSON string in the `fetched` request.
pub const MAX_BODY_ESCAPED: usize = 96 << 10;
/// The status line and headers of a response.
pub const MAX_RESPONSE_HEADER: usize = 16 << 10;
/// What a plugin keeps between the rounds of one exchange (`state`).
pub const MAX_STATE: usize = 8 << 10;
/// The content type handed to the plugin, in bytes.
pub const MAX_TYPE: usize = 100;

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
}

/// One request as a plugin asked for it (read by `api::parse_fetch`, not checked yet).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawRequest {
    pub id: String,
    pub method: Option<String>,
    pub url: String,
    /// In the order of the answer.
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// The token Patina is to add, if any.
    pub secret: SecretRef,
    /// API 3: the request's own timeouts in seconds (read for every API, used from API 3 on;
    /// a value that is no whole number reads as 0, out of range).
    pub timeout: Option<u64>,
    pub connect_timeout: Option<u64>,
}

/// How a request is made and how much of its response is read: [`Transfer::V2`] for API 1 and
/// 2 (the default), [`Transfer::v3`] from API 3 on.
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

impl Transfer {
    pub const V2: Transfer = Transfer {
        max_body: MAX_BODY,
        gzip: false,
        connect: CONNECT,
        total: REQUEST_TOTAL,
    };

    /// API 3 with the manifest's `[network]` values (checked by the manifest).
    pub fn v3(response_mib: u32, connect_secs: Option<u64>, total_secs: Option<u64>) -> Transfer {
        Transfer {
            max_body: (response_mib as usize) << 20,
            gzip: true,
            connect: connect_secs.map_or(CONNECT_V3, Duration::from_secs),
            total: total_secs.map_or(REQUEST_TOTAL_V3, Duration::from_secs),
        }
    }

    /// The transfer of one API 3 `request`: its own timeouts in place of these, or `None` when
    /// one is out of [`TIMEOUT_SECS`] (the request is refused).
    pub fn with_request(self, request: &RawRequest) -> Option<Transfer> {
        let secs = |value: Option<u64>, default: Duration| match value {
            None => Some(default),
            Some(secs) => TIMEOUT_SECS
                .contains(&secs)
                .then(|| Duration::from_secs(secs)),
        };
        Some(Transfer {
            connect: secs(request.connect_timeout, self.connect)?,
            total: secs(request.timeout, self.total)?,
            ..self
        })
    }
}

impl Default for Transfer {
    fn default() -> Self {
        Transfer::V2
    }
}

/// The time all requests of one exchange share.
pub fn exchange_budget(api: u32) -> Duration {
    if api >= 3 {
        EXCHANGE_BUDGET_V3
    } else {
        EXCHANGE_BUDGET
    }
}

/// Which of a plugin's tokens a request carries: none, the `[secret]` one, or the one of a
/// secret settings field (by its key).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SecretRef {
    #[default]
    None,
    Main,
    Setting(String),
}

impl SecretRef {
    pub fn is_some(&self) -> bool {
        *self != SecretRef::None
    }

    /// The settings field it names, if any.
    pub fn setting(&self) -> Option<&str> {
        match self {
            SecretRef::Setting(key) => Some(key),
            _ => None,
        }
    }
}

/// Where one of the plugin's tokens may go, and in which header (the manifest's `[secret]` or a
/// secret settings field).
#[derive(Clone, Copy, Debug)]
pub struct TokenRule<'a> {
    pub header: &'a str,
    pub hosts: &'a [HostEntry],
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
    /// POST only.
    pub body: Option<String>,
    /// The token whose header Patina adds, if any.
    pub secret: SecretRef,
    /// Limits and timeouts ([`Transfer::V2`] from [`plan`]; the exchange sets API 3's).
    pub transfer: Transfer,
}

impl Plan {
    /// The URL Patina requests, built from the checked parts.
    pub fn url(&self) -> String {
        format!("https://{}{}", self.host.id(), self.path)
    }
}

/// A request that is not made. `host`: the approved server it was meant for, if it named one
/// (the log names only approved servers; any other name is the plugin's content).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub host: Option<HostEntry>,
}

/// A character that may stand in a URL as a plugin writes it: visible ASCII without the ones
/// that parsers read differently (`\`, quotes, angle brackets, braces, `|`, `^`, `` ` ``).
fn url_char(b: u8) -> bool {
    (0x21..=0x7e).contains(&b)
        && !matches!(
            b,
            b'\\' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}'
        )
}

/// A header the plugin may set: a few content-negotiation headers and `x-…`.
fn header_allowed(name: &str) -> bool {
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

fn header_value_ok(value: &str) -> bool {
    value.len() <= MAX_HEADER_VALUE && header_text_ok(value)
}

/// Visible ASCII and the space only (header values, a token's prefix).
pub fn header_text_ok(text: &str) -> bool {
    text.bytes().all(|b| (0x20..=0x7e).contains(&b))
}

/// Checks `request` against the `approved` servers (and the rules of the plugin's `tokens`): the
/// URL, the method, the headers and the body. Anything not allowed refuses the whole request; so
/// does a token the plugin does not have, or one that is not bound to the server.
pub fn plan(
    approved: &[HostEntry],
    request: &RawRequest,
    tokens: &[(SecretRef, TokenRule<'_>)],
) -> Result<Plan, Refused> {
    let url = request.url.as_str();
    if url.len() > MAX_RAW_URL || !url.bytes().all(url_char) || url.contains('#') {
        return Err(Refused { host: None });
    }
    let rest = url.strip_prefix("https://").ok_or(Refused { host: None })?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Err(Refused { host: None });
    }
    let host = parse_host_entry(&authority.to_ascii_lowercase())
        .filter(|host| approved.contains(host))
        .ok_or(Refused { host: None })?;
    let refused = || Refused {
        host: Some(host.clone()),
    };
    let path = match tail.as_bytes().first() {
        None => "/".to_owned(),
        Some(b'?') => format!("/{tail}"),
        Some(_) => tail.to_owned(),
    };
    if path.len() > MAX_URL {
        return Err(refused());
    }
    let method = match request
        .method
        .as_deref()
        .map(str::to_ascii_uppercase)
        .as_deref()
    {
        None | Some("GET") => Method::Get,
        Some("POST") => Method::Post,
        Some(_) => return Err(refused()),
    };
    let body = match (method, &request.body) {
        (Method::Get, Some(_)) => return Err(refused()),
        (Method::Get, None) => None,
        (Method::Post, Some(body)) if body.len() > MAX_REQUEST_BODY => return Err(refused()),
        (Method::Post, body) => Some(body.clone().unwrap_or_default()),
    };
    if request.headers.len() > MAX_HEADERS {
        return Err(refused());
    }
    let token_headers: Vec<String> = tokens
        .iter()
        .map(|(_, rule)| rule.header.to_ascii_lowercase())
        .collect();
    let mut headers: Vec<(String, String)> = Vec::with_capacity(request.headers.len());
    for (name, value) in &request.headers {
        let name = name.to_ascii_lowercase();
        if !header_name_ok(&name)
            || !header_allowed(&name)
            || token_headers.contains(&name)
            || !header_value_ok(value)
            || headers.iter().any(|(known, _)| *known == name)
        {
            return Err(refused());
        }
        headers.push((name, value.clone()));
    }
    if request.secret.is_some()
        && !tokens
            .iter()
            .any(|(which, rule)| *which == request.secret && rule.hosts.contains(&host))
    {
        return Err(refused());
    }
    Ok(Plan {
        id: request.id.clone(),
        method,
        host,
        path,
        headers,
        body,
        secret: request.secret.clone(),
        transfer: Transfer::V2,
    })
}

/// Why a request got no response, as the plugin reads it (`error` of a response).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// Not allowed: server, method, header, URL or body, or no server approved at all.
    Refused,
    /// Over the plugin's limit of requests a minute.
    RateLimited,
    /// No complete response in time (or the exchange's time was used up).
    Timeout,
    /// The server's certificate was not accepted (or TLS failed otherwise).
    Tls,
    /// The name did not resolve or no connection came about.
    Connect,
    /// The response body is larger than the plugin may get.
    TooLarge,
    /// The response body is not UTF-8 text.
    NotText,
    /// The request is to carry the token, and the user has not saved one.
    SecretMissing,
    /// The request is to carry the token, and the keyring is locked.
    SecretLocked,
    /// The request is to carry the token, and there is no keyring (or it failed).
    SecretUnavailable,
    /// Anything else.
    Failed,
}

impl FetchError {
    pub fn id(self) -> &'static str {
        match self {
            FetchError::Refused => "refused",
            FetchError::RateLimited => "rate-limited",
            FetchError::Timeout => "timeout",
            FetchError::Tls => "tls",
            FetchError::Connect => "connect",
            FetchError::TooLarge => "too-large",
            FetchError::NotText => "not-text",
            FetchError::SecretMissing => "secret-missing",
            FetchError::SecretLocked => "secret-locked",
            FetchError::SecretUnavailable => "secret-unavailable",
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
    /// Sends `plan`, with `auth` (header name and value) added if given, and waits at most
    /// `limit` for the whole response.
    fn fetch(
        &self,
        plan: &Plan,
        auth: Option<(&str, &str)>,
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

    fn hosts(ids: &[&str]) -> Vec<HostEntry> {
        ids.iter().map(|id| parse_host_entry(id).unwrap()).collect()
    }

    fn get(url: &str) -> RawRequest {
        RawRequest {
            id: "a".into(),
            url: url.into(),
            ..RawRequest::default()
        }
    }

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
    fn a_request_goes_only_to_an_approved_server() {
        let approved = hosts(&["alarms.example.com", "x.test:8443"]);
        let plan = plan(
            &approved,
            &get("https://alarms.example.com/api/v1/alarms?state=open"),
            &[],
        )
        .unwrap();
        assert_eq!(plan.method, Method::Get);
        assert_eq!(plan.path, "/api/v1/alarms?state=open");
        assert_eq!(
            plan.url(),
            "https://alarms.example.com/api/v1/alarms?state=open"
        );
        for (url, path) in [
            ("https://alarms.example.com", "/"),
            ("https://alarms.example.com?x=1", "/?x=1"),
            ("https://alarms.example.com:443/x", "/x"),
            ("https://ALARMS.example.com/x", "/x"),
            (
                "https://alarms.example.com//other.example/x",
                "//other.example/x",
            ),
            ("https://alarms.example.com/a@b", "/a@b"),
            ("https://x.test:8443/y", "/y"),
        ] {
            let planned =
                super::plan(&approved, &get(url), &[]).unwrap_or_else(|_| panic!("{url}"));
            assert_eq!(planned.path, path, "{url}");
            assert!(planned.url().starts_with("https://"));
        }
        assert_eq!(
            super::plan(&approved, &get("https://x.test:8443/y"), &[])
                .unwrap()
                .url(),
            "https://x.test:8443/y"
        );
        for url in [
            "https://alarms.example.com.evil.com/x",
            "https://alarms.example.com@evil.com/x",
            "https://evil.com#@alarms.example.com",
            "https://evil.com\\@alarms.example.com",
            "https://evil.com/?alarms.example.com",
            "http://alarms.example.com/x",
            "HTTPS://alarms.example.com/x",
            "https:/alarms.example.com/x",
            "//alarms.example.com/x",
            "https://alarms.example.com:8443/x",
            "https://x.test/y",
            "https://x.test:443/y",
            "https://alarms.example.com./x",
            "https://bücher.example/x",
            "https://alarms.example.com/a b",
            "https://alarms.example.com/a\tb",
            "https://alarms.example.com/a\u{7f}",
            "https://alarms.example.com/x#frag",
            "https://alarms.example.com/x{y}",
            "https://127.0.0.1/x",
            "https://[::1]/x",
            "",
        ] {
            assert!(super::plan(&approved, &get(url), &[]).is_err(), "{url}");
        }
        let long = format!("https://alarms.example.com/{}", "a".repeat(MAX_URL));
        assert_eq!(
            super::plan(&approved, &get(&long), &[]),
            Err(Refused {
                host: Some(approved[0].clone())
            }),
            "too long: refused, but the server was an approved one"
        );
        let unapproved = super::plan(&approved, &get("https://evil.com/x"), &[]);
        assert_eq!(unapproved, Err(Refused { host: None }));
        assert!(super::plan(&[], &get("https://alarms.example.com/"), &[]).is_err());
    }

    #[test]
    fn methods_bodies_and_headers_are_checked() {
        let approved = hosts(&["alarms.example.com"]);
        let base = get("https://alarms.example.com/x");
        let with = |change: &dyn Fn(&mut RawRequest)| {
            let mut request = base.clone();
            change(&mut request);
            plan(&approved, &request, &[])
        };
        let post = with(&|r| {
            r.method = Some("post".into());
            r.body = Some("{}".into());
        })
        .unwrap();
        assert_eq!(
            (post.method, post.body.as_deref()),
            (Method::Post, Some("{}"))
        );
        let empty = with(&|r| r.method = Some("POST".into())).unwrap();
        assert_eq!(empty.body.as_deref(), Some(""));
        assert!(
            with(&|r| r.body = Some("x".into())).is_err(),
            "GET with a body"
        );
        assert!(with(&|r| r.method = Some("DELETE".into())).is_err());
        assert!(with(&|r| r.method = Some("GET ".into())).is_err());
        assert!(with(&|r| {
            r.method = Some("POST".into());
            r.body = Some("x".repeat(MAX_REQUEST_BODY + 1));
        })
        .is_err());
        let headers = with(&|r| {
            r.headers = vec![
                ("Accept".into(), "application/json".into()),
                ("X-Request-Id".into(), "42".into()),
            ];
        })
        .unwrap();
        assert_eq!(
            headers.headers,
            vec![
                ("accept".to_owned(), "application/json".to_owned()),
                ("x-request-id".to_owned(), "42".to_owned())
            ]
        );
        for (name, value) in [
            ("authorization", "Bearer x"),
            ("Authorization", "Bearer x"),
            ("cookie", "a=b"),
            ("host", "evil.com"),
            ("user-agent", "x"),
            ("x-", "x"),
            ("x-a", "a\r\nInjected: yes"),
            ("x-a", "a\nb"),
            ("x-a", "ä"),
            ("x a", "b"),
            ("x-a:b", "c"),
            ("", "x"),
        ] {
            assert!(
                with(&|r| r.headers = vec![(name.into(), value.into())]).is_err(),
                "{name:?}: {value:?}"
            );
        }
        assert!(
            with(&|r| r.headers = vec![("x-a".into(), "v".repeat(MAX_HEADER_VALUE + 1))]).is_err()
        );
        assert!(with(&|r| {
            r.headers = vec![("accept".into(), "a".into()), ("Accept".into(), "b".into())];
        })
        .is_err());
        assert!(with(&|r| {
            r.headers = (0..=MAX_HEADERS)
                .map(|i| (format!("x-h{i}"), "v".into()))
                .collect();
        })
        .is_err());
    }

    #[test]
    fn the_token_goes_only_to_its_servers_and_its_header_stays_patinas() {
        let approved = hosts(&["alarms.example.com", "other.example"]);
        let bound = hosts(&["alarms.example.com"]);
        let rule = TokenRule {
            header: "X-Api-Key",
            hosts: &bound,
        };
        let main = [(SecretRef::Main, rule)];
        let mut request = get("https://alarms.example.com/x");
        request.secret = SecretRef::Main;
        assert_eq!(
            plan(&approved, &request, &main).unwrap().secret,
            SecretRef::Main
        );
        assert!(plan(&approved, &request, &[]).is_err(), "no [secret]");
        request.url = "https://other.example/x".into();
        assert!(plan(&approved, &request, &main).is_err(), "not bound to it");
        request.secret = SecretRef::None;
        assert!(plan(&approved, &request, &main).is_ok());
        request.headers = vec![("x-api-key".into(), "forged".into())];
        assert!(
            plan(&approved, &request, &main).is_err(),
            "the token's header"
        );
        // A secret settings field: its own servers, its own header, and only a field it has.
        let other_hosts = hosts(&["other.example"]);
        let both = [
            (SecretRef::Main, rule),
            (
                SecretRef::Setting("ticket".into()),
                TokenRule {
                    header: "X-Ticket",
                    hosts: &other_hosts,
                },
            ),
        ];
        let mut request = get("https://other.example/x");
        request.secret = SecretRef::Setting("ticket".into());
        assert_eq!(
            plan(&approved, &request, &both).unwrap().secret,
            SecretRef::Setting("ticket".into())
        );
        request.secret = SecretRef::Setting("other".into());
        assert!(plan(&approved, &request, &both).is_err(), "no such field");
        request.secret = SecretRef::Main;
        assert!(plan(&approved, &request, &both).is_err(), "not bound to it");
        request.secret = SecretRef::None;
        for header in ["x-ticket", "X-Api-Key"] {
            request.headers = vec![(header.into(), "forged".into())];
            assert!(plan(&approved, &request, &both).is_err(), "{header}");
        }
        assert_eq!(SecretRef::Setting("k".into()).setting(), Some("k"));
        assert!(!SecretRef::None.is_some() && SecretRef::Main.setting().is_none());
    }

    #[test]
    fn an_api_3_request_may_set_its_timeouts_within_bounds() {
        let base = Transfer::v3(DEFAULT_RESPONSE_MIB, None, None);
        assert_eq!((base.connect, base.total), (CONNECT_V3, REQUEST_TOTAL_V3));
        let mut request = get("https://a.example/");
        assert_eq!(base.with_request(&request), Some(base));
        request.timeout = Some(300);
        request.connect_timeout = Some(1);
        let own = base.with_request(&request).unwrap();
        assert_eq!(
            (own.connect, own.total, own.max_body, own.gzip),
            (
                Duration::from_secs(1),
                Duration::from_secs(300),
                16 << 20,
                true
            )
        );
        for (timeout, connect) in [(Some(0), None), (Some(301), None), (None, Some(0))] {
            request.timeout = timeout;
            request.connect_timeout = connect;
            assert_eq!(base.with_request(&request), None, "{timeout:?} {connect:?}");
        }
        assert_eq!(Transfer::default(), Transfer::V2);
        assert_eq!(
            (Transfer::V2.max_body, Transfer::V2.gzip),
            (MAX_BODY, false)
        );
        assert_eq!(exchange_budget(2), EXCHANGE_BUDGET);
        assert_eq!(exchange_budget(3), EXCHANGE_BUDGET_V3);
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
        assert_eq!(
            header_text(b"text/plain; charset=utf-8", MAX_TYPE),
            "text/plain; charset=utf-8"
        );
        assert_eq!(header_text(b"a\r\nb\x00\xffc", 10), "abc");
        assert_eq!(header_text(&[b'x'; 300], MAX_TYPE).len(), MAX_TYPE);
    }
}
