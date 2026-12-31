// SPDX-License-Identifier: GPL-3.0-or-later
//! Right patterns (`dock.*`, `*`, `net.fetch`) and resource patterns (`*.example.com`).

use patina_ids::{valid_id, Right};
use serde::{Deserialize, Serialize};
use std::fmt;

/// A pattern for rights: an exact id (`net.fetch`), a prefix with `.*` (`dock.*`: everything
/// below `dock.`, not `dock` itself) or a bare `*` (every right).
///
/// More specific patterns have priority where priorities matter (ceilings, see
/// [`RightPattern::specificity`]): an exact id beats a prefix, a longer prefix beats a shorter
/// one, `*` is the weakest.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RightPattern(String);

/// Why a string is no right pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatternError(pub String);

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "not a right pattern: {:?} (an id, an id followed by .*, or *)",
            self.0
        )
    }
}
impl std::error::Error for PatternError {}

impl RightPattern {
    pub fn parse(s: &str) -> Result<Self, PatternError> {
        let ok = s == "*" || valid_id(s) || s.strip_suffix(".*").is_some_and(valid_id);
        if ok {
            Ok(Self(s.to_owned()))
        } else {
            Err(PatternError(s.to_owned()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `right` is covered.
    pub fn matches(&self, right: &Right) -> bool {
        let r = right.as_str();
        if self.0 == "*" {
            true
        } else if let Some(prefix) = self.0.strip_suffix(".*") {
            r.len() > prefix.len() + 1
                && r.starts_with(prefix)
                && r.as_bytes()[prefix.len()] == b'.'
        } else {
            self.0 == r
        }
    }

    /// 0 for `*`; 1 + the number of words of the prefix for `a.b.*`; 1000 for an exact id.
    pub fn specificity(&self) -> u32 {
        if self.0 == "*" {
            0
        } else if let Some(prefix) = self.0.strip_suffix(".*") {
            1 + prefix.split('.').count() as u32
        } else {
            1000
        }
    }
}

impl TryFrom<String> for RightPattern {
    type Error = PatternError;
    fn try_from(s: String) -> Result<Self, PatternError> {
        Self::parse(&s)
    }
}

impl From<RightPattern> for String {
    fn from(p: RightPattern) -> String {
        p.0
    }
}

impl fmt::Display for RightPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a resource entry of a policy list is well formed: not empty, no control characters,
/// and a `*` only as the whole entry or as `*.suffix`.
pub fn valid_resource_pattern(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 256
        && !p.chars().any(char::is_control)
        && (!p.contains('*')
            || p == "*"
            || (p.starts_with("*.") && p.len() > 2 && !p[1..].contains('*')))
}

/// Whether `resource` is covered by the list entry `pattern`: `*` covers all, `*.suffix` covers
/// every longer name that ends in `.suffix` (not `suffix` itself), anything else is an exact
/// match. ASCII case is ignored (host names). The resource is compared as the caller wrote it:
/// `host:port` stays as it is, so `*.example.com:443` covers `a.example.com:443`.
///
/// An IP literal is compared as the address it is, not as text: `::ffff:1.2.3.4`, `::1.2.3.4`,
/// `[::ffff:102:304]:443`, `1.2.3.4`, `1.2.3.4.` and the forms the system resolver reads as the same
/// IPv4 address (`0x1.2.3.4`, `001.2.3.4`, `1.131844`) all name one host, so a list that
/// names one of them names them all (see [`canonical_host`]).
pub fn resource_matches(pattern: &str, resource: &str) -> bool {
    exact_form_matches(pattern, resource)
        || without_root_dot(resource).is_some_and(|plain| exact_form_matches(pattern, &plain))
        || matches!((canonical_host(pattern), canonical_host(resource)), (Some(p), Some(r)) if p == r)
}

/// An IP literal (`host`, `host:port`, `[v6]`, `[v6]:port`, `v6`) in one canonical text: IPv4
/// as dotted decimal, IPv6 in brackets, an IPv4-mapped (`::ffff:a.b.c.d`) or IPv4-compatible
/// (`::a.b.c.d`) address as the IPv4 address it reaches, a zone (`fe80::1%eth0`) and a root
/// dot dropped, the port kept. IPv4 is read the way the C resolver reads it (`inet_aton`):
/// one to four parts, each decimal, octal (leading `0`) or hexadecimal (`0x`), the last one
/// filling the rest. `None`: not an IP literal (a name, or a wildcard).
fn canonical_host(text: &str) -> Option<String> {
    let (host, port) = if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        match after {
            "" => (host, None),
            _ => (host, Some(after.strip_prefix(':')?)),
        }
    } else if text.matches(':').count() == 1 {
        let (host, port) = text.rsplit_once(':')?;
        (host, Some(port))
    } else {
        (text, None)
    };
    if let Some(port) = port {
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    let host = host.split('%').next().unwrap_or(host);
    let ip = if host.contains(':') {
        let v6: std::net::Ipv6Addr = host.parse().ok()?;
        // `::` and `::1` stay IPv6; the rest below 2^32 is an IPv4-compatible address.
        match v6.to_ipv4_mapped() {
            Some(v4) => std::net::IpAddr::V4(v4),
            None if u128::from(v6) > 1 && u128::from(v6) <= u128::from(u32::MAX) => {
                std::net::IpAddr::V4(std::net::Ipv4Addr::from(u128::from(v6) as u32))
            }
            None => std::net::IpAddr::V6(v6),
        }
    } else {
        std::net::IpAddr::V4(parse_ipv4_like_the_resolver(
            host.strip_suffix('.').unwrap_or(host),
        )?)
    };
    let host = match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => format!("[{v6}]"),
    };
    Some(match port {
        Some(port) => format!("{host}:{}", port.parse::<u32>().ok()?),
        None => host,
    })
}

/// `inet_aton`: `a`, `a.b`, `a.b.c` or `a.b.c.d`, each number decimal, octal or `0x` hex.
fn parse_ipv4_like_the_resolver(text: &str) -> Option<std::net::Ipv4Addr> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() > 4 {
        return None;
    }
    let number = |part: &str| -> Option<u64> {
        let (digits, radix) = match part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            Some(hex) => (hex, 16),
            None if part.len() > 1 && part.starts_with('0') => (&part[1..], 8),
            None => (part, 10),
        };
        if digits.is_empty() || digits.len() > 12 {
            return None;
        }
        u64::from_str_radix(digits, radix).ok()
    };
    let numbers: Vec<u64> = parts.iter().map(|p| number(p)).collect::<Option<_>>()?;
    let (last, front) = numbers.split_last()?;
    if front.iter().any(|n| *n > 255) || *last >= 1u64 << (8 * (4 - front.len())) {
        return None;
    }
    let mut value = *last;
    for (i, n) in front.iter().enumerate() {
        value |= n << (8 * (3 - i));
    }
    Some(std::net::Ipv4Addr::from(value as u32))
}

/// The resource of a name with the root dot (`evil.example.`, `evil.example.:443`) without it:
/// the same name for the resolver, so a list that forbids it must catch it too.
fn without_root_dot(resource: &str) -> Option<String> {
    if let Some(host) = resource.strip_suffix('.') {
        return Some(host.to_owned());
    }
    let (host, port) = resource.rsplit_once(':')?;
    let host = host.strip_suffix('.')?;
    port.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| format!("{host}:{port}"))
}

fn exact_form_matches(pattern: &str, resource: &str) -> bool {
    if pattern == "*" {
        true
    } else if let Some(rest) = pattern.strip_prefix('*').filter(|r| r.starts_with('.')) {
        resource.len() > rest.len()
            && resource.is_char_boundary(resource.len() - rest.len())
            && resource[resource.len() - rest.len()..].eq_ignore_ascii_case(rest)
    } else {
        pattern.eq_ignore_ascii_case(resource)
    }
}

/// [`resource_matches`] for a `never` list: an entry without a port also covers the same name
/// with any port, so `evil.example` blocks `evil.example:8443` as well (a list that forbids
/// must not be passed by adding a port).
pub fn forbidden_matches(pattern: &str, resource: &str) -> bool {
    resource_matches(pattern, resource)
        || host_of(resource).is_some_and(|host| resource_matches(pattern, host))
}

/// The host of `host:port` or `[v6]:port`; `None` for a resource without a port (a bare IPv6
/// address has colons and no port).
fn host_of(resource: &str) -> Option<&str> {
    let (host, port) = if resource.starts_with('[') {
        let end = resource.find("]:")?;
        (&resource[..=end], &resource[end + 2..])
    } else if resource.matches(':').count() == 1 {
        resource.split_once(':')?
    } else {
        return None;
    };
    (!host.is_empty() && (1..=5).contains(&port.len()) && port.bytes().all(|b| b.is_ascii_digit()))
        .then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RightPattern {
        RightPattern::parse(s).unwrap()
    }
    fn r(s: &str) -> Right {
        Right(s.to_owned())
    }

    #[test]
    fn parse_accepts_ids_prefixes_and_star_only() {
        for ok in ["*", "net.fetch", "dock.*", "a.b.c.*", "x"] {
            assert!(RightPattern::parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "", "**", ".*", "a.*.b", "a.**", "A.b", "a b", "a..b", "*.a", "a*", "a.b.", "é.*",
        ] {
            assert!(RightPattern::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_name_with_the_root_dot_is_the_same_resource() {
        assert!(resource_matches("evil.example", "evil.example."));
        assert!(resource_matches("evil.example:443", "Evil.Example.:443"));
        assert!(resource_matches("*.example.com", "a.example.com."));
        assert!(forbidden_matches("evil.example", "evil.example."));
        assert!(forbidden_matches("evil.example", "evil.example.:8443"));
        assert!(!resource_matches("evil.example", "evil.example.org."));
        assert!(!resource_matches("evil.example", "other.example."));
        assert!(!resource_matches("*.example.com", "example.com."));
    }

    #[test]
    fn prefix_matches_below_not_itself_and_not_a_longer_word() {
        assert!(p("dock.*").matches(&r("dock.sidebar")));
        assert!(p("dock.*").matches(&r("dock.pane.header")));
        assert!(!p("dock.*").matches(&r("dock")));
        assert!(!p("dock.*").matches(&r("docker.x")));
        assert!(!p("dock.*").matches(&r("dock.")));
        assert!(p("*").matches(&r("anything.at.all")));
        assert!(p("net.fetch").matches(&r("net.fetch")));
        assert!(!p("net.fetch").matches(&r("net.fetch.x")));
    }

    #[test]
    fn specificity_orders_exact_over_long_over_short_over_star() {
        assert!(p("dock.pane.header").specificity() > p("dock.pane.*").specificity());
        assert!(p("dock.pane.*").specificity() > p("dock.*").specificity());
        assert!(p("dock.*").specificity() > p("*").specificity());
    }

    #[test]
    fn serde_goes_through_the_parser() {
        use serde::de::value::{Error, StrDeserializer};
        use serde::de::IntoDeserializer;
        let d: StrDeserializer<'_, Error> = "dock.*".into_deserializer();
        assert_eq!(RightPattern::deserialize(d).unwrap(), p("dock.*"));
        let d: StrDeserializer<'_, Error> = "dock.*.x".into_deserializer();
        assert!(RightPattern::deserialize(d).is_err());
    }

    #[test]
    fn a_forbidden_name_stays_forbidden_with_a_port() {
        assert!(forbidden_matches("evil.example", "evil.example:8443"));
        assert!(forbidden_matches("EVIL.example", "evil.example:443"));
        assert!(forbidden_matches("*.evil.example", "a.evil.example:443"));
        assert!(forbidden_matches("evil.example:443", "evil.example:443"));
        assert!(!forbidden_matches("evil.example:443", "evil.example:8443"));
        assert!(!forbidden_matches("*.evil.example", "evil.example:443"));
        assert!(!forbidden_matches("evil.example", "notevil.example:443"));
        assert!(!forbidden_matches("evil.example", "evil.example.org:443"));
        assert!(forbidden_matches("[::1]", "[::1]:443"));
    }

    #[test]
    fn ip_literals_are_compared_as_addresses() {
        // One host, many spellings: the list names it once.
        for resource in [
            "1.2.3.4",
            "1.2.3.4:443",
            "1.2.3.4.",
            "::ffff:1.2.3.4",
            "::ffff:102:304",
            "[::ffff:1.2.3.4]:443",
            "::1.2.3.4",
            "[::102:304]",
            "0x1.2.3.4",
            "001.2.3.4",
            "1.2.0x304",
            "1.131844",
            "16909060",
            "0x01020304",
            "::FFFF:1.2.3.4",
        ] {
            assert!(forbidden_matches("1.2.3.4", resource), "{resource}");
            assert!(forbidden_matches("::ffff:1.2.3.4", resource), "{resource}");
        }
        assert!(forbidden_matches("[::ffff:102:304]", "1.2.3.4:8443"));
        assert!(resource_matches("1.2.3.4:443", "[::ffff:1.2.3.4]:443"));
        assert!(!resource_matches("1.2.3.4:443", "[::ffff:1.2.3.4]:444"));
        assert!(!forbidden_matches("1.2.3.4", "1.2.3.5"));
        assert!(!forbidden_matches("1.2.3.4", "::ffff:1.2.3.5"));
        assert!(!forbidden_matches("1.2.3.4", "::1.2.3.4.5"));
        // IPv6 is not IPv4: `::1` is the loopback, not 0.0.0.1; `::` is not 0.0.0.0.
        assert!(!resource_matches("0.0.0.1", "::1"));
        assert!(!resource_matches("0.0.0.0", "::"));
        assert!(resource_matches("[::1]", "::1"));
        assert!(forbidden_matches("::1", "[::1]:443"));
        assert!(forbidden_matches("fe80::1", "[fe80::1%eth0]:22"));
        // A part too big, an invalid octal and a name stay what they are.
        assert!(!forbidden_matches("1.2.3.4", "1.2.3.260"));
        assert!(!forbidden_matches("1.2.3.4", "01.2.3.08"));
        assert!(!forbidden_matches("1.2.3.4", "example.com"));
        assert!(!forbidden_matches("*.example.com", "1.2.3.4"));
        // The port-less pattern of a bare IPv6 address does not eat a made-up port.
        assert!(!forbidden_matches("0.0.1.2", "::ffff:102:304"));
    }

    #[test]
    fn resource_patterns() {
        assert!(resource_matches("api.example.com", "API.example.com"));
        assert!(!resource_matches("api.example.com", "x.api.example.com"));
        assert!(resource_matches("*.example.com", "a.example.com"));
        assert!(resource_matches("*.example.com", "a.b.example.com"));
        assert!(!resource_matches("*.example.com", "example.com"));
        assert!(!resource_matches("*.example.com", "badexample.com"));
        assert!(resource_matches("*.example.com:443", "a.example.com:443"));
        assert!(!resource_matches("*.example.com", "a.example.com:443"));
        assert!(resource_matches("*", ""));
        // multi-byte text never panics
        assert!(!resource_matches("*.example.com", "ää"));
        assert!(!resource_matches("*.é", "ééé"));
        assert!(
            valid_resource_pattern("*.a.b")
                && valid_resource_pattern("*")
                && valid_resource_pattern("x")
        );
        assert!(
            !valid_resource_pattern("a*")
                && !valid_resource_pattern("*.")
                && !valid_resource_pattern("")
                && !valid_resource_pattern("*.*")
        );
    }
}
