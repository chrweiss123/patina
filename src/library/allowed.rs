// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for team libraries, asked of the rights engine: `library.use`
//! on the library's address.
//!
//! ```toml
//! [rights]
//! deny = ["library.*"]                                   # no team libraries
//! only = ["library.use=https://git.corp.example/team.git"]  # only these addresses
//! ```

use crate::i18n::tr;
use crate::policy::Policy;

/// Team libraries are not switched off.
pub fn enabled(policy: &Policy) -> bool {
    policy.may_ever("library.use")
}

/// Why the policy refuses the library at `url`, if it does.
pub fn refusal(policy: &Policy, url: &str) -> Option<&'static str> {
    if !enabled(policy) {
        Some(tr("The system policy does not allow team libraries."))
    } else if !policy.allows("library.use", Some(url)) {
        Some(tr("The system policy does not allow this library."))
    } else {
        None
    }
}

/// [`refusal`] at the moment the library is used (fetch, add): the engine decides and logs.
pub fn refusal_logged(url: &str) -> Option<&'static str> {
    if crate::rights_app::allowed("library.use", Some(url)) {
        None
    } else {
        refusal(crate::policy::current(), url)
            .or(Some(tr("The system policy does not allow this library.")))
    }
}

/// The addresses the policy lists (the settings page offers them), if it lists any.
pub fn urls(policy: &Policy) -> Option<Vec<String>> {
    policy.only_list("library.use")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_is_the_resource() {
        let parsed = crate::policy::parse(
            "version = 3\n[rights]\nonly = [\"library.use=https://git.corp.example/team.git\"]\n",
        );
        assert_eq!(parsed.broken, None);
        let rules = parsed.policy;
        assert_eq!(refusal(&rules, "https://git.corp.example/team.git"), None);
        assert!(refusal(&rules, "https://elsewhere.example/x.git").is_some());
        assert_eq!(
            urls(&rules),
            Some(vec!["https://git.corp.example/team.git".to_owned()])
        );
        assert_eq!(
            refusal(&Policy::unrestricted(), "https://any.example/x.git"),
            None
        );
        assert_eq!(urls(&Policy::unrestricted()), None);
        for strict in [Policy::strictest()] {
            assert!(!enabled(&strict));
            assert!(refusal(&strict, "https://git.corp.example/team.git").is_some());
        }
    }
}
