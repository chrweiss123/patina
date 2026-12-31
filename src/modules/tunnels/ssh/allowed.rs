// SPDX-License-Identifier: GPL-3.0-or-later
//! What the system policy allows for tunnels, asked of the rights engine: `tunnel.start` on the
//! kind (`local`, `socks`, `remote`) and `tunnel.listen` on the listen address.
//!
//! ```toml
//! [rights]
//! deny = ["tunnel.*"]                                # no tunnels at all
//! only = ["tunnel.start=local", "tunnel.start=socks"] # the kinds that may start
//! only = ["tunnel.listen=127.0.0.1", "tunnel.listen=::1"]  # listen on loopback only
//! ```
//!
//! Enforced where the ssh command is built ([`super::argv::command`]), not only in the UI.

use crate::i18n::{fill, tr};
use crate::policy::Policy;

use super::{parse_bind, Kind};

/// Why the policy does not let a tunnel start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyRefusal {
    /// No kind may start.
    Disabled,
    /// This kind may not.
    Kind(Kind),
    /// Only other listen addresses may be used.
    Bind,
}

impl PolicyRefusal {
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

/// The listen address as the policy lists name it: an IP literal in its short form, an IPv4
/// address in an IPv6 literal (`::ffff:0.0.0.0`) as the IPv4 address: a `never` line for
/// `0.0.0.0` must catch it too.
pub fn bind_resource(bind: &str) -> String {
    use std::net::IpAddr;
    parse_bind(bind).map_or_else(
        || bind.to_owned(),
        |address| {
            match address {
                IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
                v4 => v4,
            }
            .to_string()
        },
    )
}

/// Whether `kind` may start under `policy`.
pub fn kind_allowed(policy: &Policy, kind: Kind) -> bool {
    policy.allows("tunnel.start", Some(kind.id()))
}

/// Whether some kind may start: the tunnels are not off.
pub fn any(policy: &Policy) -> bool {
    Kind::ALL.into_iter().any(|kind| kind_allowed(policy, kind))
}

/// Whether a tunnel may listen on `bind`.
pub fn bind_allowed(policy: &Policy, bind: &str) -> bool {
    policy.allows("tunnel.listen", Some(&bind_resource(bind)))
}

/// Whether a tunnel of `kind` listening on `bind` may start.
pub fn check(policy: &Policy, kind: Kind, bind: &str) -> Result<(), PolicyRefusal> {
    if !any(policy) {
        Err(PolicyRefusal::Disabled)
    } else if !kind_allowed(policy, kind) {
        Err(PolicyRefusal::Kind(kind))
    } else if !bind_allowed(policy, bind) {
        Err(PolicyRefusal::Bind)
    } else {
        Ok(())
    }
}

/// Whether the policy limits the listen addresses at all.
#[cfg(test)]
pub fn bind_limited(policy: &Policy) -> bool {
    !policy.allows("tunnel.listen", Some("0.0.0.0")) || !policy.allows("tunnel.listen", Some("::"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::parse;

    fn policy(text: &str) -> Policy {
        let parsed = parse(&format!("version = 3\n[rights]\n{text}\n"));
        assert_eq!(parsed.broken, None);
        parsed.policy
    }

    #[test]
    fn kinds_and_listen_addresses_are_rights_on_resources() {
        let rules = policy(
            "only = [\"tunnel.start=local\", \"tunnel.start=socks\", \"tunnel.listen=127.0.0.1\", \"tunnel.listen=::1\"]",
        );
        assert_eq!(check(&rules, Kind::Local, "127.0.0.1"), Ok(()));
        assert_eq!(check(&rules, Kind::Socks, "::1"), Ok(()));
        assert_eq!(
            check(&rules, Kind::Remote, "127.0.0.1"),
            Err(PolicyRefusal::Kind(Kind::Remote))
        );
        assert_eq!(
            check(&rules, Kind::Local, "0.0.0.0"),
            Err(PolicyRefusal::Bind)
        );
        assert!(
            any(&rules) && kind_allowed(&rules, Kind::Local) && !kind_allowed(&rules, Kind::Remote)
        );
        assert!(bind_limited(&rules));
    }

    #[test]
    fn an_ipv4_address_written_as_ipv6_is_the_same_listen_address() {
        let never = policy("never = [\"tunnel.listen=0.0.0.0\"]");
        for bind in ["0.0.0.0", "::ffff:0.0.0.0", "::FFFF:0:0"] {
            assert_eq!(
                check(&never, Kind::Local, bind),
                Err(PolicyRefusal::Bind),
                "{bind}"
            );
        }
        assert_eq!(check(&never, Kind::Local, "127.0.0.1"), Ok(()));
        assert_eq!(check(&never, Kind::Local, "::"), Ok(()));
        // The list for loopback only keeps working with the mapped form of loopback.
        let only = policy("only = [\"tunnel.listen=127.0.0.1\"]");
        assert_eq!(check(&only, Kind::Local, "::ffff:127.0.0.1"), Ok(()));
    }

    #[test]
    fn no_policy_restricts_nothing_and_deny_stops_all() {
        let open = Policy::unrestricted();
        for kind in Kind::ALL {
            assert_eq!(check(&open, kind, "0.0.0.0"), Ok(()));
        }
        assert!(!bind_limited(&open));
        for strict in [
            policy("deny = [\"tunnel.*\"]"),
            Policy::strictest(),
            policy("only = [\"tunnel.start=\"]"),
        ] {
            assert!(!any(&strict));
            for kind in Kind::ALL {
                assert_eq!(
                    check(&strict, kind, "127.0.0.1"),
                    Err(PolicyRefusal::Disabled)
                );
            }
            assert!(strict.locked(crate::policy::Locked::Tunnels));
        }
        assert!(!open.locked(crate::policy::Locked::Tunnels));
        for refusal in [
            PolicyRefusal::Disabled,
            PolicyRefusal::Kind(Kind::Remote),
            PolicyRefusal::Bind,
        ] {
            assert!(!refusal.message().is_empty());
        }
    }
}
