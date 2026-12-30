// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for live sharing, asked of the rights engine: sharing panes at
//! all (`share.start`), with guests (`share.guest`) and of flagged hosts (`share.flagged`).
//!
//! ```toml
//! [rights]
//! deny = ["share.*"]                    # no sharing
//! deny = ["share.guest", "share.flagged"]
//! ```

use crate::policy::Policy;

/// The sharing part of a policy, as it was when this was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharePolicy {
    pub sharing: bool,
    /// Guests with a one-time code (only where sharing is allowed).
    pub guest_sharing: bool,
    /// Panes of flagged hosts and VPNs (only where sharing is allowed).
    pub share_flagged: bool,
}

impl SharePolicy {
    pub fn of(policy: &Policy) -> Self {
        let sharing = policy.allows("share.start", None);
        Self {
            sharing,
            guest_sharing: sharing && policy.allows("share.guest", None),
            share_flagged: sharing && policy.allows("share.flagged", None),
        }
    }

    /// The policy in effect.
    pub fn current() -> Self {
        Self::of(crate::policy::current())
    }

    #[cfg(test)]
    pub fn unrestricted() -> Self {
        Self::of(&Policy::unrestricted())
    }

    #[cfg(test)]
    pub fn strictest() -> Self {
        Self::of(&Policy::strictest())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(text: &str) -> SharePolicy {
        let parsed = crate::policy::parse(&format!("version = 3\n[rights]\n{text}\n"));
        assert_eq!(parsed.broken, None);
        SharePolicy::of(&parsed.policy)
    }

    #[test]
    fn three_rights_and_the_strictest_of_them_wins() {
        assert!(SharePolicy::unrestricted().guest_sharing);
        let no_guests = share("deny = [\"share.guest\"]");
        assert!(no_guests.sharing && !no_guests.guest_sharing && no_guests.share_flagged);
        // Without sharing there are no guests and no flagged panes either.
        let none = share("deny = [\"share.start\"]");
        assert!(!none.sharing && !none.guest_sharing && !none.share_flagged);
        assert_eq!(share("deny = [\"share.*\"]"), SharePolicy::strictest());
        assert!(!SharePolicy::strictest().sharing);
    }
}
