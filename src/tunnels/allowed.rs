// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for tunnels: the table `[tunnels]` of `policy.toml`.
//!
//! ```toml
//! [tunnels]
//! enabled = true                                # false: no tunnels at all
//! allowed_kinds = ["local", "socks", "remote"]  # the kinds that may start
//! loopback_only = false                         # true: listen on 127.0.0.1 or ::1 only
//! ```
//!
//! Enforced where the ssh command is built ([`super::argv::command`]), not only in the UI.

use std::collections::BTreeSet;

use crate::config::Value;
use crate::i18n::{fill, tr};

use super::{is_loopback, Kind};

/// The tunnel part of the policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelRules {
    pub enabled: bool,
    pub kinds: BTreeSet<Kind>,
    /// Ask only for loopback listen addresses. For a remote tunnel the ssh server decides in the
    /// end (with `GatewayPorts yes` it listens on all its addresses anyway).
    pub loopback_only: bool,
}

/// Why the policy does not let a tunnel start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyRefusal {
    Disabled,
    Kind(Kind),
    Bind,
}

impl PolicyRefusal {
    /// For the user (translated).
    pub fn message(&self) -> String {
        match self {
            PolicyRefusal::Disabled => {
                tr("The system policy does not allow SSH tunnels.").to_owned()
            }
            PolicyRefusal::Kind(kind) => fill(
                tr("The system policy does not allow {kind} tunnels."),
                &[("kind", kind.label())],
            ),
            PolicyRefusal::Bind => {
                tr("The system policy allows tunnels only on 127.0.0.1 or ::1.").to_owned()
            }
        }
    }
}

impl TunnelRules {
    /// No policy: every kind, any listen address.
    pub fn unrestricted() -> Self {
        Self {
            enabled: true,
            kinds: Kind::ALL.into_iter().collect(),
            loopback_only: false,
        }
    }

    /// The strictest settings: no tunnels.
    pub fn strictest() -> Self {
        Self {
            enabled: false,
            kinds: BTreeSet::new(),
            loopback_only: true,
        }
    }

    /// Whether any tunnel may start at all.
    pub fn any(&self) -> bool {
        self.enabled && !self.kinds.is_empty()
    }

    /// Whether tunnels of `kind` may start.
    pub fn kind_allowed(&self, kind: Kind) -> bool {
        self.enabled && self.kinds.contains(&kind)
    }

    /// Whether a tunnel of `kind` listening on `bind` may start.
    pub fn check(&self, kind: Kind, bind: &str) -> Result<(), PolicyRefusal> {
        if !self.any() {
            Err(PolicyRefusal::Disabled)
        } else if !self.kinds.contains(&kind) {
            Err(PolicyRefusal::Kind(kind))
        } else if self.loopback_only && !is_loopback(bind) {
            Err(PolicyRefusal::Bind)
        } else {
            Ok(())
        }
    }

    /// Takes the value of `key` from the file; false if it is not understood (the caller then
    /// makes the setting strictest or reports an unknown key).
    pub(crate) fn apply(&mut self, key: &str, value: Value) -> bool {
        match (key, value) {
            ("enabled", Value::Bool(on)) => self.enabled = on,
            ("allowed_kinds", Value::Array(ids)) => {
                let kinds: Option<BTreeSet<Kind>> =
                    ids.iter().map(|id| Kind::from_id(id)).collect();
                match kinds {
                    Some(kinds) => self.kinds = kinds,
                    None => return false,
                }
            }
            ("loopback_only", Value::Bool(on)) => self.loopback_only = on,
            _ => return false,
        }
        true
    }

    /// Makes the setting `key` as strict as possible; false for a key Patina does not know.
    pub(crate) fn make_strictest(&mut self, key: &str) -> bool {
        match key {
            "enabled" => self.enabled = false,
            "allowed_kinds" => self.kinds.clear(),
            "loopback_only" => self.loopback_only = true,
            _ => return false,
        }
        true
    }

    /// What applies, as label and value (the Policy page, `patina --check-policy`).
    pub fn summary(&self) -> Vec<(String, String)> {
        let tunnels = if !self.any() {
            if self.enabled {
                tr("None").to_owned()
            } else {
                tr("Not allowed").to_owned()
            }
        } else if self.kinds.len() == Kind::ALL.len() {
            tr("Allowed").to_owned()
        } else {
            let labels: Vec<&str> = self.kinds.iter().map(|kind| kind.label()).collect();
            fill(
                tr("Only these kinds: {list}"),
                &[("list", &labels.join(", "))],
            )
        };
        let listen = if self.loopback_only {
            tr("Only 127.0.0.1 and ::1")
        } else {
            tr("Any address")
        };
        vec![
            (tr("SSH tunnels").to_owned(), tunnels),
            (tr("Tunnel listen addresses").to_owned(), listen.to_owned()),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{parse, Problem};

    #[test]
    fn the_table_is_read_from_the_policy() {
        let parsed = parse(
            "[tunnels]\nenabled = true\nallowed_kinds = [\"local\", \"socks\"]\nloopback_only = true\n",
        );
        assert_eq!(parsed.problems, []);
        let rules = parsed.policy.tunnels;
        assert_eq!(
            rules,
            TunnelRules {
                enabled: true,
                kinds: [Kind::Local, Kind::Socks].into_iter().collect(),
                loopback_only: true,
            }
        );
        assert_eq!(rules.check(Kind::Local, "127.0.0.1"), Ok(()));
        assert_eq!(rules.check(Kind::Socks, "::1"), Ok(()));
        assert_eq!(
            rules.check(Kind::Remote, "127.0.0.1"),
            Err(PolicyRefusal::Kind(Kind::Remote))
        );
        assert_eq!(
            rules.check(Kind::Local, "0.0.0.0"),
            Err(PolicyRefusal::Bind)
        );
        assert!(
            rules.any() && rules.kind_allowed(Kind::Local) && !rules.kind_allowed(Kind::Remote)
        );
        assert_eq!(
            rules.summary()[0].1,
            "Only these kinds: Local (-L), SOCKS (-D)"
        );
        assert_eq!(rules.summary()[1].1, "Only 127.0.0.1 and ::1");
    }

    #[test]
    fn no_file_and_an_example_without_values_restrict_nothing() {
        assert_eq!(parse("").policy.tunnels, TunnelRules::unrestricted());
        let open = TunnelRules::unrestricted();
        for kind in Kind::ALL {
            assert_eq!(open.check(kind, "0.0.0.0"), Ok(()));
        }
        assert_eq!(
            open.summary(),
            [
                ("SSH tunnels".to_owned(), "Allowed".to_owned()),
                (
                    "Tunnel listen addresses".to_owned(),
                    "Any address".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn bad_values_twice_and_unknown_keys() {
        // An unknown kind makes the list strictest (no kind).
        let parsed = parse("[tunnels]\nallowed_kinds = [\"local\", \"tcp\"]\n");
        assert!(
            matches!(&parsed.problems[..], [Problem::Invalid { key, .. }] if key == "allowed_kinds")
        );
        assert!(parsed.policy.tunnels.kinds.is_empty());
        assert!(!parsed.policy.tunnels.any());
        assert_eq!(parsed.policy.tunnels.summary()[0].1, "None");
        let parsed = parse("[tunnels]\nenabled = \"yes\"\n");
        assert!(!parsed.policy.tunnels.enabled);
        assert_eq!(
            parsed.policy.tunnels.check(Kind::Local, "127.0.0.1"),
            Err(PolicyRefusal::Disabled)
        );
        let parsed = parse("[tunnels]\nloopback_only = false\nloopback_only = false\n");
        assert!(matches!(&parsed.problems[..], [Problem::Twice { .. }]));
        assert!(parsed.policy.tunnels.loopback_only);
        let parsed = parse("[tunnels]\nshare = true\n");
        assert!(matches!(&parsed.problems[..], [Problem::Unknown { key, .. }] if key == "share"));
        assert_eq!(parsed.policy.tunnels, TunnelRules::unrestricted());
    }

    #[test]
    fn strictest_allows_no_tunnel() {
        let strict = crate::policy::Policy::strictest().tunnels;
        assert_eq!(strict, TunnelRules::strictest());
        assert!(!strict.any());
        for kind in Kind::ALL {
            assert!(!strict.kind_allowed(kind));
            assert_eq!(
                strict.check(kind, "127.0.0.1"),
                Err(PolicyRefusal::Disabled)
            );
        }
        assert_eq!(strict.summary()[0].1, "Not allowed");
        assert!(crate::policy::Policy::strictest().locked(crate::policy::Locked::Tunnels));
        assert!(!crate::policy::Policy::unrestricted().locked(crate::policy::Locked::Tunnels));
        let broken = parse("[tunnels\n");
        assert_eq!(broken.policy.tunnels, TunnelRules::strictest());
        for refusal in [
            PolicyRefusal::Disabled,
            PolicyRefusal::Kind(Kind::Remote),
            PolicyRefusal::Bind,
        ] {
            assert!(!refusal.message().is_empty());
        }
    }
}
