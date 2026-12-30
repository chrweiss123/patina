// SPDX-License-Identifier: GPL-3.0-or-later
//! API 6: enrichment of indicators of compromise (right `ioc.enrich`). Patina does no lookups of
//! its own: in the IOC card (`iocs_card.rs`) the user ticks values and picks a plugin with this
//! right; only then, and only those values, go to that plugin in an `enrich` call:
//!
//! ```json
//! {"api":6,"call":"enrich","iocs":[{"type":"ipv4","value":"192.0.2.1"}],"lang":"en"}
//! ```
//!
//! The plugin answers with a verdict, a short text and a link per value (each optional), and may
//! first make requests to its approved servers like a command (`fetch`, then `fetched` with
//! `"for":"enrich"`):
//!
//! ```json
//! {"enrich":[{"value":"192.0.2.1","verdict":"malicious","text":"Seen in 12 reports",
//!   "link":"https://intel.example.com/ip/192.0.2.1"}]}
//! ```
//!
//! The answer is untrusted: it may only name values that were sent, each once; a verdict is one
//! of [`Verdict`]; a text is one line of plain text, kept up to [`MAX_TEXT`] times
//! [`super::display::RAW_FACTOR`] characters and cut where it is shown (after the masking of
//! presentation mode); a link must be an `https` web link that passes `links::validate_link`
//! (it is opened only when the user clicks it). Anything else refuses the whole answer. An
//! enrich answer cannot type, publish, open a sidebar or show notices.
//!
//! Plain Rust without the interface (the fuzz crate compiles it).

use serde::Deserialize;

use super::api::OutputError;
use super::display::RAW_FACTOR;
use crate::i18n::tr;

/// Most values one `enrich` call carries.
pub const MAX_VALUES: usize = 50;
/// Longest value sent, in characters.
pub const MAX_VALUE: usize = 2048;
/// Longest text shown per value, in characters.
pub const MAX_TEXT: usize = 120;

/// What a plugin says about a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Verdict {
    Malicious,
    Suspicious,
    Harmless,
    Unknown,
}

impl Verdict {
    pub const ALL: [Verdict; 4] = [
        Verdict::Malicious,
        Verdict::Suspicious,
        Verdict::Harmless,
        Verdict::Unknown,
    ];

    /// The value of `verdict` in the answer.
    pub fn id(self) -> &'static str {
        match self {
            Verdict::Malicious => "malicious",
            Verdict::Suspicious => "suspicious",
            Verdict::Harmless => "harmless",
            Verdict::Unknown => "unknown",
        }
    }

    /// The English label (a `tr()` key).
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Malicious => "Malicious",
            Verdict::Suspicious => "Suspicious",
            Verdict::Harmless => "Harmless",
            Verdict::Unknown => "Unknown",
        }
    }

    fn from_id(id: &str) -> Option<Verdict> {
        Verdict::ALL.into_iter().find(|verdict| verdict.id() == id)
    }
}

/// What a plugin said about one value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Enrichment {
    pub value: String,
    pub verdict: Verdict,
    /// One line of plain text (cut where it is shown).
    pub text: Option<String>,
    /// An `https` link that passed `links::validate_link`.
    pub link: Option<String>,
}

#[derive(Deserialize)]
struct RawAnswer {
    #[serde(default)]
    enrich: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEnrichment {
    value: String,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    link: Option<String>,
}

fn invalid(what: &'static str) -> OutputError {
    OutputError::Invalid(tr(what).to_owned())
}

/// Whether `link` may be shown and opened: an `https` web link that `links::validate_link`
/// takes, without user information (`https://intel.example.com@evil.example/` would hide where
/// it leads; the card names the host it opens).
pub fn link_ok(link: &str) -> bool {
    link.get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
        && crate::links::validate_link(link).is_ok()
        && crate::urlhost::split(link).userinfo.is_empty()
}

/// Reads a plugin's answer to an `enrich` call that carried `sent` (the values). An answer
/// without `enrich` says nothing about any value.
pub fn parse_answer(bytes: &[u8], sent: &[String]) -> Result<Vec<Enrichment>, OutputError> {
    let raw: RawAnswer = serde_json::from_slice(bytes)
        .map_err(|_| invalid("the answer is not valid JSON of the plugin API"))?;
    if let Some(error) = raw.error {
        let text = error.as_str().map(|text| super::shown(text, 200));
        return Err(match text {
            Some(text) if !text.is_empty() => OutputError::Reported(text),
            _ => invalid("the answer is not valid JSON of the plugin API"),
        });
    }
    let Some(value) = raw.enrich.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let list: Vec<RawEnrichment> = serde_json::from_value(value)
        .map_err(|_| invalid("the enrichment is not in the format of the plugin API"))?;
    if list.len() > sent.len().min(MAX_VALUES) {
        return Err(invalid("the enrichment names more values than were sent"));
    }
    let mut out: Vec<Enrichment> = Vec::with_capacity(list.len());
    for item in list {
        if !sent.contains(&item.value) || out.iter().any(|known| known.value == item.value) {
            return Err(invalid("the enrichment names a value that was not sent"));
        }
        let verdict = match item.verdict.as_deref() {
            None => Verdict::Unknown,
            Some(id) => Verdict::from_id(id)
                .ok_or_else(|| invalid("the enrichment has an unknown verdict"))?,
        };
        let text = item
            .text
            .map(|text| super::shown(&text, MAX_TEXT * RAW_FACTOR))
            .filter(|text| !text.is_empty());
        let link = match item.link {
            None => None,
            Some(link) if link_ok(&link) => Some(link),
            Some(_) => return Err(invalid("the enrichment has a link that is not allowed")),
        };
        out.push(Enrichment {
            value: item.value,
            verdict,
            text,
            link,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent() -> Vec<String> {
        vec!["192.0.2.1".into(), "evil.example.com".into()]
    }

    #[test]
    fn answers_give_verdicts_texts_and_links_for_sent_values() {
        let answer = br#"{"enrich":[
            {"value":"192.0.2.1","verdict":"malicious","text":"Seen in\n12 reports\u202e","link":"https://intel.example.com/ip/192.0.2.1"},
            {"value":"evil.example.com"}]}"#;
        let got = parse_answer(answer, &sent()).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].verdict, Verdict::Malicious);
        assert_eq!(
            got[0].text.as_deref(),
            Some("Seen in 12 reports"),
            "one plain line"
        );
        assert_eq!(
            got[0].link.as_deref(),
            Some("https://intel.example.com/ip/192.0.2.1")
        );
        assert_eq!(got[1].verdict, Verdict::Unknown);
        assert_eq!((got[1].text.as_ref(), got[1].link.as_ref()), (None, None));
        assert_eq!(parse_answer(b"{}", &sent()), Ok(Vec::new()));
        assert_eq!(parse_answer(br#"{"enrich":null}"#, &sent()), Ok(Vec::new()));
        let long = format!(
            r#"{{"enrich":[{{"value":"192.0.2.1","text":"{}"}}]}}"#,
            "x".repeat(5000)
        );
        let got = parse_answer(long.as_bytes(), &sent()).unwrap();
        assert_eq!(
            got[0].text.as_ref().unwrap().chars().count(),
            MAX_TEXT * RAW_FACTOR
        );
    }

    #[test]
    fn broken_or_overreaching_answers_are_refused() {
        for broken in [
            r#"not json"#,
            r#"{"enrich":"x"}"#,
            r#"{"enrich":[{"value":"198.51.100.9"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1"},{"value":"192.0.2.1"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","verdict":"evil"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","color":"red"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"http://intel.example.com/"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"javascript:alert(1)"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"https://intel.example.com/a b"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"https://intel.example.com/\u202e"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"file:///etc/passwd"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1","link":"https://intel.example.com@evil.example.net/"}]}"#,
            r#"{"enrich":[{"value":"192.0.2.1"},{"value":"evil.example.com"},{"value":"x"}]}"#,
            r#"{"error":7}"#,
        ] {
            assert!(
                matches!(
                    parse_answer(broken.as_bytes(), &sent()),
                    Err(OutputError::Invalid(_))
                ),
                "{broken}"
            );
        }
        assert_eq!(
            parse_answer(br#"{"error":"quota used up"}"#, &sent()),
            Err(OutputError::Reported("quota used up".into()))
        );
        assert!(link_ok("HTTPS://intel.example.com/x?y=1"));
        assert!(!link_ok("https://"));
    }

    // ---- Attack tests (security review C5) ----

    #[test]
    fn answer_texts_are_one_plain_line_whatever_they_hold() {
        let sent = sent();
        let hostile = [
            "a\u{1b}[31m red\u{1b}]52;c;AAAA\u{7}",
            "bidi \u{202e}evil\u{2066}x\u{2069}",
            "zero\u{200b}width\u{feff}\u{2060}\u{180e}",
            "c1 \u{85}\u{9b}31m",
            "lines \u{2028}\u{2029}\r\n\t\u{b}\u{c}x",
            "nul \u{0}",
        ];
        for text in hostile {
            let answer = format!(
                r#"{{"enrich":[{{"value":"192.0.2.1","text":{}}}]}}"#,
                serde_json::to_string(text).unwrap()
            );
            let got = parse_answer(answer.as_bytes(), &sent).unwrap();
            let shown = got[0].text.clone().unwrap_or_default();
            assert!(
                shown
                    .chars()
                    .all(|c| !crate::cleantext::is_hidden(c) && !c.is_whitespace() || c == ' '),
                "{text:?} -> {shown:?}"
            );
        }
        // A verdict is one of four words, in lower case only.
        for verdict in ["Malicious", "MALICIOUS", " malicious", "malicious\n", ""] {
            let answer = format!(
                r#"{{"enrich":[{{"value":"192.0.2.1","verdict":{}}}]}}"#,
                serde_json::to_string(verdict).unwrap()
            );
            assert!(
                parse_answer(answer.as_bytes(), &sent).is_err(),
                "{verdict:?}"
            );
        }
        // A value that only looks like a sent one is another value.
        for value in [
            "192.0.2.1 ",
            "192.0.2.01",
            "\u{ff11}92.0.2.1",
            "192.0.2.1\u{200b}",
        ] {
            let answer = format!(
                r#"{{"enrich":[{{"value":{}}}]}}"#,
                serde_json::to_string(value).unwrap()
            );
            assert!(parse_answer(answer.as_bytes(), &sent).is_err(), "{value:?}");
        }
    }

    #[test]
    fn links_name_the_host_a_browser_will_open() {
        // (link, the host the card names, `None`: refused)
        let table: [(&str, Option<&str>); 14] = [
            ("https://intel.example.com/x", Some("intel.example.com")),
            (
                "https://intel.example.com:8443/x",
                Some("intel.example.com"),
            ),
            ("https://intel.example.com@evil.example/", None),
            ("https://intel.example.com:443@evil.example/", None),
            ("https://u:p@intel.example.com/", None),
            // A backslash ends the host, as in a browser (and `links::for_opener` writes it
            // as `/`): the card names the host that is opened.
            (
                "https://evil.example\\@intel.example.com/",
                Some("evil.example"),
            ),
            (
                "https://intel.example.com\\.evil.example/",
                Some("intel.example.com"),
            ),
            (
                "https://intel.example.com#@evil.example/",
                Some("intel.example.com"),
            ),
            (
                "https://intel.example.com?@evil.example/",
                Some("intel.example.com"),
            ),
            (
                "https://intel.example.com/@evil.example/",
                Some("intel.example.com"),
            ),
            ("https://[::1]/", Some("[::1]")),
            ("https://intel.example.com%00.evil.example/", None),
            ("https://intel.example.com%2f@evil.example/", None),
            ("https:///evil.example/", None),
        ];
        for (link, host) in table {
            let ok = link_ok(link);
            match host {
                None => assert!(!ok, "{link}"),
                Some(host) => {
                    assert!(ok, "{link}");
                    assert_eq!(
                        crate::urlhost::host_of(link).as_deref(),
                        Some(host),
                        "{link}"
                    );
                }
            }
        }
        // Names with look-alike characters pass the link check; the app asks before it opens
        // them (see `iocs_app`), as for every link of the terminal.
        assert!(link_ok("https://\u{430}pple.example.com/"));
        assert!(crate::urlhost::is_idn("\u{430}pple.example.com"));
    }

    #[test]
    fn a_huge_answer_is_refused_or_parsed_in_bounds() {
        let many = format!(
            r#"{{"enrich":[{}]}}"#,
            vec![r#"{"value":"192.0.2.1"}"#; 100_000].join(",")
        );
        assert!(parse_answer(many.as_bytes(), &sent()).is_err());
        let deep = format!(
            "{}1{}",
            r#"{"enrich":"#.to_owned() + &"[".repeat(100_000),
            "]".repeat(100_000)
        );
        assert!(parse_answer(deep.as_bytes(), &sent()).is_err());
    }
}
