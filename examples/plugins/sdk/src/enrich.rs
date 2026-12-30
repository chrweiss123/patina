// SPDX-License-Identifier: MIT OR Apache-2.0
//! IOC enrichment (API 6, right `ioc.enrich`): the user ticks indicators of compromise in
//! Patina's IOC card and asks the plugin about them. The plugin gets an `enrich` call with only
//! those values ([`crate::Call::Enrich`]) and answers with a verdict, a short text and a link per
//! value ([`crate::Response::enrich`]). Like a command it may first fetch from its approved
//! servers; the `fetched` call then has `for` = `"enrich"` (keep what you need in `state`).
//!
//! ```
//! use patina_plugin_sdk::enrich::{Enrichment, Verdict};
//! use patina_plugin_sdk::{Call, Request, Response};
//!
//! fn handle(request: &Request) -> Response {
//!     match request.call() {
//!         Call::Enrich(iocs) => Response::enrich(
//!             iocs.iter()
//!                 .map(|ioc| Enrichment::new(&ioc.value).verdict(Verdict::Unknown).text("not in the local list"))
//!                 .collect(),
//!         ),
//!         _ => Response::empty(),
//!     }
//! }
//! # fn main() {}
//! ```
//!
//! Patina checks the answer: only values it sent, each once; a verdict of [`Verdict`]; one line
//! of plain text (shown cut to [`crate::MAX_ENRICH_TEXT`] characters); an `https` link it would
//! open from the terminal too. Anything else refuses the whole answer.

use serde::{Deserialize, Serialize};

/// One value of an `enrich` call.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Ioc {
    /// `ipv4`, `ipv6`, `domain`, `url`, `email`, `md5`, `sha1`, `sha256` or `sha512`.
    #[serde(rename = "type")]
    pub kind: String,
    /// As Patina found it, refanged (`hxxp://a[.]b` arrives as `http://a.b`).
    pub value: String,
}

/// What the plugin says about a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Malicious,
    Suspicious,
    Harmless,
    Unknown,
}

/// The answer for one value.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Enrichment {
    /// Exactly as it came in the call.
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// An `https` link with more about the value; Patina opens it only on the user's click.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

impl Enrichment {
    pub fn new(value: &str) -> Self {
        Self {
            value: value.to_owned(),
            ..Self::default()
        }
    }

    pub fn verdict(mut self, verdict: Verdict) -> Self {
        self.verdict = Some(verdict);
        self
    }

    /// One line of plain text (line breaks become spaces on Patina's side).
    pub fn text(mut self, text: &str) -> Self {
        self.text = Some(text.to_owned());
        self
    }

    pub fn link(mut self, link: &str) -> Self {
        self.link = Some(link.to_owned());
        self
    }
}
