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
pub fn resource_matches(pattern: &str, resource: &str) -> bool {
    exact_form_matches(pattern, resource)
        || without_root_dot(resource).is_some_and(|plain| exact_form_matches(pattern, &plain))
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
        || resource
            .rsplit_once(':')
            .filter(|(host, port)| {
                !host.is_empty()
                    && (1..=5).contains(&port.len())
                    && port.bytes().all(|b| b.is_ascii_digit())
            })
            .is_some_and(|(host, _)| resource_matches(pattern, host))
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
