// SPDX-License-Identifier: GPL-3.0-or-later
//! The `[library]` table of the system policy: whether team libraries may be used, and which.
//!
//! ```toml
//! [library]
//! enabled = true                                    # false: no team library at all
//! urls = ["https://git.corp.example/ops/library.git"]  # only these (offered on the page)
//! ```
//!
//! The URLs are compared exactly as written. They are offered on the settings page with one
//! click, so the list is also how an administrator presets the libraries of a team. A value
//! Patina does not understand makes that setting as strict as possible.
//!
//! Plain Rust (the fuzz crate compiles it with the policy).

use crate::config::Value;
use crate::i18n::{fill, tr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryRules {
    pub enabled: bool,
    /// `None`: any URL; `Some(list)`: only these (an empty list: none).
    pub urls: Option<Vec<String>>,
}

impl LibraryRules {
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            urls: None,
        }
    }

    pub fn strictest() -> Self {
        Self {
            enabled: false,
            urls: Some(Vec::new()),
        }
    }

    /// Why the policy refuses a library at `url`, if it does.
    pub fn refusal(&self, url: &str) -> Option<&'static str> {
        if !self.enabled {
            return Some(tr("The system policy does not allow team libraries."));
        }
        match &self.urls {
            Some(urls) if !urls.iter().any(|allowed| allowed == url) => {
                Some(tr("The system policy does not allow this library."))
            }
            _ => None,
        }
    }

    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        match (key, value) {
            ("enabled", Value::Bool(on)) => self.enabled = on,
            ("urls", Value::Array(urls))
                if urls.iter().all(|url| super::layout::check_url(url).is_ok()) =>
            {
                self.urls = Some(urls);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        match key {
            "enabled" => self.enabled = false,
            "urls" => self.urls = Some(Vec::new()),
            _ => return false,
        }
        true
    }

    /// The rows of the Policy page.
    pub fn summary(&self) -> Vec<(String, String)> {
        let mut rows = vec![(
            tr("Team libraries").to_owned(),
            if self.enabled {
                tr("Allowed")
            } else {
                tr("Not allowed")
            }
            .to_owned(),
        )];
        if self.enabled {
            let urls = match &self.urls {
                None => tr("Any library").to_owned(),
                Some(urls) if urls.is_empty() => tr("None").to_owned(),
                Some(urls) => fill(tr("Only these: {list}"), &[("list", &urls.join(", "))]),
            };
            rows.push((tr("Library URLs").to_owned(), urls));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::parse;

    #[test]
    fn the_table_is_read_from_the_policy() {
        let parsed = parse("[library]\nenabled = true\nurls = [\"https://git.corp/ops.git\"]\n");
        assert_eq!(parsed.problems, []);
        let rules = parsed.policy.library;
        assert_eq!(rules.refusal("https://git.corp/ops.git"), None);
        assert!(rules.refusal("https://elsewhere/x.git").is_some());
        assert_eq!(rules.summary().len(), 2);
        let off = parse("[library]\nenabled = false\n").policy.library;
        assert!(off.refusal("https://git.corp/ops.git").is_some());
        assert_eq!(off.summary().len(), 1);
        // A URL Patina would refuse anyway: no library at all.
        let odd = parse("[library]\nurls = [\"ext::sh\"]\n").policy.library;
        assert_eq!(odd.urls, Some(Vec::new()));
        assert_eq!(LibraryRules::unrestricted().refusal("/srv/x.git"), None);
    }
}
