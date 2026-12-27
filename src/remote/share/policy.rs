// SPDX-License-Identifier: GPL-3.0-or-later
//! The sharing keys of the system policy's `[remote]` table (the table itself and its relay
//! and trust-level keys belong to the paths and devices parts of remote access).
//!
//! ```toml
//! [remote]
//! sharing = false        # no pane may be shared and no share watched
//! guest_sharing = false  # no one-time codes for guests
//! share_flagged = false  # panes the hint flags (host patterns, VPN) cannot be shared
//! outer_pq_only = true   # connections whose outer layer is not post-quantum end at once
//! ```

use crate::config::Value;
use crate::i18n::tr;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharePolicy {
    pub sharing: bool,
    pub guest_sharing: bool,
    pub share_flagged: bool,
    /// The user's "outer layer post-quantum only" is on and cannot be turned off.
    pub outer_pq_only: bool,
}

impl SharePolicy {
    pub fn unrestricted() -> Self {
        Self {
            sharing: true,
            guest_sharing: true,
            share_flagged: true,
            outer_pq_only: false,
        }
    }

    pub fn strictest() -> Self {
        Self {
            sharing: false,
            guest_sharing: false,
            share_flagged: false,
            outer_pq_only: true,
        }
    }

    /// A key of `[remote]`; false if it is none of the sharing keys or its value is not
    /// understood (the policy reader then makes it as strict as possible).
    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        let Value::Bool(on) = value else {
            return false;
        };
        match key {
            "sharing" => self.sharing = on,
            "guest_sharing" => self.guest_sharing = on,
            "share_flagged" => self.share_flagged = on,
            "outer_pq_only" => self.outer_pq_only = on,
            _ => return false,
        }
        true
    }

    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        let strict = Self::strictest();
        match key {
            "sharing" => self.sharing = strict.sharing,
            "guest_sharing" => self.guest_sharing = strict.guest_sharing,
            "share_flagged" => self.share_flagged = strict.share_flagged,
            "outer_pq_only" => self.outer_pq_only = strict.outer_pq_only,
            _ => return false,
        }
        true
    }

    /// The rows of the Policy page.
    pub fn summary(&self) -> Vec<(String, String)> {
        let allowed = |on: bool| if on { tr("Allowed") } else { tr("Not allowed") }.to_owned();
        let mut rows = vec![(tr("Sharing panes").to_owned(), allowed(self.sharing))];
        if self.sharing {
            rows.push((
                tr("Guests with a one-time code").to_owned(),
                allowed(self.guest_sharing),
            ));
            rows.push((
                tr("Sharing panes of flagged hosts and VPNs").to_owned(),
                allowed(self.share_flagged),
            ));
        }
        if self.outer_pq_only {
            rows.push((
                tr("Outer layer").to_owned(),
                tr("Post-quantum only").to_owned(),
            ));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use crate::policy::parse;

    #[test]
    fn the_sharing_keys_are_read_from_the_remote_table() {
        let parsed =
            parse("[remote]\nsharing = true\nguest_sharing = false\nouter_pq_only = true\n");
        assert_eq!(parsed.problems, []);
        let rules = parsed.policy.sharing;
        assert!(
            rules.sharing && !rules.guest_sharing && rules.share_flagged && rules.outer_pq_only
        );
        assert_eq!(rules.summary().len(), 4);
        let off = parse("[remote]\nsharing = false\n").policy.sharing;
        assert!(!off.sharing);
        assert_eq!(off.summary().len(), 1);
        // A value that is not understood: that setting as strict as possible.
        let odd = parse("[remote]\nshare_flagged = \"maybe\"\n")
            .policy
            .sharing;
        assert!(!odd.share_flagged && odd.sharing);
    }
}
