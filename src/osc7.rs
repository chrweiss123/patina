// SPDX-License-Identifier: GPL-3.0-or-later
//! The folder a shell reports with `OSC 7` (`ESC ] 7 ; file://host/path BEL` or `… ESC \`).
//!
//! The scanner of the PTY tap (`osc133.rs`) collects the body after `7;` and hands it to
//! [`parse`]; the session keeps the last folder of each pane (see `session.rs`). The file
//! browser follows it (see `files_follow.rs`). Like everything in the terminal's output it is
//! untrusted: nothing in it is ever run, a host named in it is never connected to, and only a
//! plain `file://` URL with a host name of ordinary characters and an absolute path that
//! decodes to text without control characters is taken; anything else is ignored.

/// Longest body (after `7;`) that is looked at; longer ones are ignored.
pub const MAX_BODY: usize = 2048;

/// Longest host name taken (a DNS name has at most 253 characters).
const MAX_HOST: usize = 253;

/// A folder a shell reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cwd {
    /// The host part of the URL, in lower case; empty if the URL had none.
    pub host: String,
    /// The absolute path, percent-decoded, without a trailing `/` (except for `/` itself).
    pub path: String,
}

impl Cwd {
    /// Whether the report names this computer: no host, `localhost`, or `local_hostname`
    /// (compared without case, the short name counts for the full one and back).
    pub fn is_local(&self, local_hostname: &str) -> bool {
        self.host.is_empty() || self.host == "localhost" || same_host(&self.host, local_hostname)
    }
}

/// Whether two host names name the same host: equal without case, or equal in their first
/// label (`web1` and `web1.example.org`). Empty names never match.
pub fn same_host(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    // IP addresses are compared whole only.
    let is_ip = |name: &str| name.parse::<std::net::IpAddr>().is_ok() || name.starts_with('[');
    if is_ip(a) || is_ip(b) {
        return false;
    }
    let short = |name: &str| name.split('.').next().unwrap_or_default().to_owned();
    let (a, b) = (short(a), short(b));
    !a.is_empty() && a.eq_ignore_ascii_case(&b)
}

/// The folder in the body of an OSC 7 sequence (what follows `7;`), `None` if it is none
/// that is taken.
pub fn parse(body: &[u8]) -> Option<Cwd> {
    if body.len() > MAX_BODY {
        return None;
    }
    const SCHEME: &[u8] = b"file://";
    if body.len() < SCHEME.len() || !body[..SCHEME.len()].eq_ignore_ascii_case(SCHEME) {
        return None;
    }
    let rest = &body[SCHEME.len()..];
    let slash = rest.iter().position(|&byte| byte == b'/')?;
    let (host, path) = rest.split_at(slash);
    let host = parse_host(host)?;
    let path = decode(path)?;
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let path = match path.trim_end_matches('/') {
        "" => "/".to_owned(),
        trimmed => trimmed.to_owned(),
    };
    Some(Cwd { host, path })
}

/// The host part: letters, digits, `-`, `.` and `_`, or an IPv6 address in brackets.
fn parse_host(host: &[u8]) -> Option<String> {
    if host.len() > MAX_HOST {
        return None;
    }
    let ordinary = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_');
    let ipv6 = host.len() > 2
        && host.first() == Some(&b'[')
        && host.last() == Some(&b']')
        && host[1..host.len() - 1]
            .iter()
            .all(|byte| byte.is_ascii_hexdigit() || matches!(byte, b':' | b'.'));
    if !(host.iter().all(ordinary) || ipv6) || host.first() == Some(&b'-') {
        return None;
    }
    // Only ASCII is left, so this cannot fail.
    String::from_utf8(host.to_ascii_lowercase()).ok()
}

/// Percent-decodes `raw` (`%XX`); `None` for a broken escape or bytes that are no UTF-8.
fn decode(raw: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let byte = raw[i];
        if byte == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            let high = char::from(hex[0]).to_digit(16)?;
            let low = char::from(hex[1]).to_digit(16)?;
            // Two hex digits always fit a byte.
            out.push(u8::try_from(high * 16 + low).ok()?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cwd(host: &str, path: &str) -> Option<Cwd> {
        Some(Cwd {
            host: host.to_owned(),
            path: path.to_owned(),
        })
    }

    #[test]
    fn takes_plain_file_urls() {
        assert_eq!(parse(b"file://box/home/ann"), cwd("box", "/home/ann"));
        assert_eq!(parse(b"file:///tmp"), cwd("", "/tmp"));
        assert_eq!(
            parse(b"FILE://Box.Example.ORG/srv/"),
            cwd("box.example.org", "/srv")
        );
        assert_eq!(parse(b"file://box/"), cwd("box", "/"));
        assert_eq!(parse(b"file://box//"), cwd("box", "/"));
        assert_eq!(parse(b"file://[::1]/x"), cwd("[::1]", "/x"));
        assert_eq!(parse(b"file://10.0.0.1/x"), cwd("10.0.0.1", "/x"));
    }

    #[test]
    fn decodes_percent_escapes_and_raw_utf8() {
        assert_eq!(
            parse(b"file://box/home/ann/My%20Files/%C3%A4"),
            cwd("box", "/home/ann/My Files/ä")
        );
        assert_eq!(
            parse("file://box/tmp/ä ö".as_bytes()),
            cwd("box", "/tmp/ä ö")
        );
        assert_eq!(parse(b"file://box/a%2fb"), cwd("box", "/a/b"));
        assert_eq!(parse(b"file://box/100%25"), cwd("box", "/100%"));
    }

    #[test]
    fn rejects_other_urls_and_broken_ones() {
        for bad in [
            &b""[..],
            b"file:/tmp",
            b"file://box",
            b"http://box/tmp",
            b"kitty-shell-cwd://box/tmp",
            b"/tmp",
            b"file://box/a%",
            b"file://box/a%2",
            b"file://box/a%zz",
            b"file://box/a%FF",
            b"file://bo x/tmp",
            b"file://box%2f/tmp",
            b"file://-box/tmp",
            b"file://user@box/tmp",
            b"file://box:22/tmp",
            b"file://[zz]/tmp",
            b"file://[]/tmp",
        ] {
            assert_eq!(parse(bad), None, "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn rejects_control_characters_even_when_escaped() {
        for bad in [
            &b"file://box/a%00b"[..],
            b"file://box/a%0Ab",
            b"file://box/a%1B]0;x%07",
            b"file://box/a%7F",
            b"file://box/a%C2%9B",
            b"file://box/a\x1bb",
            b"file://box/a\nb",
        ] {
            assert_eq!(parse(bad), None, "{:?}", String::from_utf8_lossy(bad));
        }
    }

    #[test]
    fn caps_the_length() {
        let mut long = b"file://box/".to_vec();
        long.resize(MAX_BODY, b'a');
        assert!(parse(&long).is_some());
        long.push(b'a');
        assert_eq!(parse(&long), None);
        let host = "h".repeat(MAX_HOST + 1);
        assert_eq!(parse(format!("file://{host}/x").as_bytes()), None);
        let host = "h".repeat(MAX_HOST);
        assert!(parse(format!("file://{host}/x").as_bytes()).is_some());
    }

    #[test]
    fn never_panics_on_arbitrary_bytes() {
        // A cheap deterministic sweep: every byte at every place of a few templates.
        let templates: [&[u8]; 3] = [b"file://h/%41b", b"file://[::1]/x", b"file:///%"];
        for template in templates {
            for at in 0..template.len() {
                for byte in 0..=255u8 {
                    let mut input = template.to_vec();
                    input[at] = byte;
                    if let Some(found) = parse(&input) {
                        assert!(found.path.starts_with('/'));
                        assert!(!found.path.chars().any(char::is_control));
                    }
                    input.truncate(at);
                    let _ = parse(&input);
                }
            }
        }
    }

    #[test]
    fn local_hosts() {
        let at = |host: &str| Cwd {
            host: host.to_owned(),
            path: "/".to_owned(),
        };
        assert!(at("").is_local("box"));
        assert!(at("localhost").is_local("box"));
        assert!(at("box").is_local("box"));
        assert!(at("box.example.org").is_local("box"));
        assert!(at("box").is_local("Box.example.org"));
        assert!(!at("other").is_local("box"));
        assert!(!at("other").is_local(""));
        assert!(!at("box2").is_local("box"));
    }

    #[test]
    fn host_names_match_by_short_name_but_addresses_only_whole() {
        assert!(same_host("web1", "WEB1"));
        assert!(same_host("web1", "web1.example.org"));
        assert!(!same_host("web1", "web2.example.org"));
        assert!(!same_host("", ""));
        assert!(!same_host("10.0.0.1", "10.0.0.2"));
        assert!(!same_host("10.0.0.1", "10"));
        assert!(same_host("10.0.0.1", "10.0.0.1"));
        assert!(!same_host(".x", ".y"));
    }
}
